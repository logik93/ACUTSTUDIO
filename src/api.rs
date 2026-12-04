use crate::{
    media::Tools,
    project::{self, Clip, Encoding, Export, Project, Region, Source},
    render,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path as RoutePath, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

#[derive(Clone)]
pub struct App(Arc<Inner>);
struct Inner {
    data: PathBuf,
    token: String,
    tools: Tools,
    project: Mutex<Project>,
    jobs: Mutex<HashMap<String, Job>>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    status: &'static str,
    percent: u8,
    output: String,
    error: String,
    encoder: String,
    decoder: String,
    diagnostics: Vec<String>,
    width: u32,
    height: u32,
    size: u64,
    duration: f64,
    file_name: String,
}
impl Default for Job {
    fn default() -> Self {
        Self {
            status: "running",
            percent: 0,
            output: String::new(),
            error: String::new(),
            encoder: String::new(),
            decoder: String::new(),
            diagnostics: vec![],
            width: 0,
            height: 0,
            size: 0,
            duration: 0.0,
            file_name: String::new(),
        }
    }
}

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;
fn error(message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"ok":false,"error":message.into()})),
    )
}

impl App {
    pub fn new(data: PathBuf, tools: Tools) -> Result<Self, String> {
        for name in ["uploads", "previews", "exports"] {
            std::fs::create_dir_all(data.join(name)).map_err(|e| e.to_string())?;
        }
        let mut project = match std::fs::read(data.join("project-rust.json")) {
            Ok(bytes) => serde_json::from_slice::<Project>(&bytes)
                .map_err(|e| format!("Could not restore project: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::read(data.join("state/project.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default()
            }
            Err(e) => return Err(e.to_string()),
        };
        for region in &mut project.privacy {
            if region.id.is_empty() {
                region.id = Uuid::new_v4().to_string();
            }
        }
        Ok(Self(Arc::new(Inner {
            data,
            token: Uuid::new_v4().to_string(),
            tools,
            project: Mutex::new(project),
            jobs: Mutex::new(HashMap::new()),
        })))
    }
    pub fn launch_url(&self, address: SocketAddr) -> String {
        format!("http://{address}/?session={}", self.0.token)
    }
    fn save(&self, project: &Project) -> Result<(), String> {
        let temp = self
            .0
            .data
            .join(format!("project-rust-{}.tmp", std::process::id()));
        std::fs::write(
            &temp,
            serde_json::to_vec(project).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(&temp, self.0.data.join("project-rust.json")).map_err(|e| e.to_string())
    }
    pub fn router(&self) -> Router {
        Router::new()
            .route("/", get(index))
            .route(
                "/styles.css",
                get(|| async {
                    (
                        [("content-type", "text/css")],
                        include_str!("../public/styles.css"),
                    )
                }),
            )
            .route(
                "/app.js",
                get(|| async {
                    (
                        [("content-type", "text/javascript")],
                        include_str!("../public/app.js"),
                    )
                }),
            )
            .route(
                "/license",
                get(|| async { ([("content-type", "text/plain")], include_str!("../LICENSE")) }),
            )
            .route("/api/health", get(health))
            .route("/api/project", post(settings))
            .route("/api/files", get(files))
            .route("/api/files/{id}", axum::routing::delete(remove_file))
            .route(
                "/api/upload",
                post(upload).layer(DefaultBodyLimit::max(2 * 1024 * 1024 * 1024)),
            )
            .route("/api/auto-edit", post(auto_edit))
            .route("/api/timeline", post(timeline))
            .route("/api/privacy", post(privacy))
            .route("/api/preview", post(preview))
            .route("/api/export", post(export))
            .route("/api/preview/{id}", get(job))
            .route("/api/export/{id}", get(job))
            .route("/api/exports", get(exports))
            .route("/media/{kind}/{file}", get(serve_media))
            .route("/exports/{file}", get(serve_export))
            .layer(middleware::from_fn_with_state(self.clone(), authorize))
            .with_state(self.clone())
    }
}

async fn authorize(State(app): State<App>, request: Request, next: Next) -> Response {
    if request.uri().path() == "/"
        && request
            .uri()
            .query()
            .is_some_and(|query| query == format!("session={}", app.0.token))
    {
        return next.run(request).await;
    }
    let cookie = format!("autocut_{}={}", &app.0.token[..8], app.0.token);
    if !request
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| value.split(';').any(|kv| kv.trim() == cookie))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn index(State(app): State<App>, Query(query): Query<HashMap<String, String>>) -> Response {
    if query.contains_key("session") {
        let cookie = format!(
            "autocut_{}={}; HttpOnly; SameSite=Strict; Path=/",
            &app.0.token[..8],
            app.0.token
        );
        return ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response();
    }
    axum::response::Html(include_str!("../public/index.html")).into_response()
}

fn project_json(project: &Project) -> Value {
    let mut value = serde_json::to_value(project).expect("serializable project");
    for (json, clip) in value["clips"]
        .as_array_mut()
        .expect("clip list")
        .iter_mut()
        .zip(&project.clips)
    {
        json["duration"] = json!(clip.end - clip.start);
        json["fileName"] = json!(
            project
                .files
                .iter()
                .find(|f| f.id == clip.file_id)
                .map_or("", |f| &f.name)
        );
    }
    for (json, file) in value["files"]
        .as_array_mut()
        .expect("file list")
        .iter_mut()
        .zip(&project.files)
    {
        json["size"] = json!(std::fs::metadata(&file.path).map_or(0, |m| m.len()));
        // The native paths are internal. The UI only needs ids and metadata.
        json.as_object_mut().expect("file object").remove("path");
    }
    value["exports"] = export_list(project);
    value
}

fn export_list(project: &Project) -> Value {
    json!(
        project
            .exports
            .iter()
            .filter(|export| safe_name(&export.file_name))
            .collect::<Vec<_>>()
    )
}

async fn health(State(app): State<App>) -> Json<Value> {
    let project = app.0.project.lock().expect("project lock");
    let presets = project::presets().iter().zip(["🔥","🎞","⚡","✈","😂","✨"]).map(|(p,emoji)|
        json!({"id":p.id,"name":p.name,"nameEn":p.name,"description":p.description,"emoji":emoji})).collect::<Vec<_>>();
    Json(
        json!({"ok":true,"ffmpeg":true,"ffprobe":true,"ffmpegVersion":app.0.tools.version,"project":project_json(&project),"presets":presets}),
    )
}

async fn files(State(app): State<App>) -> Json<Value> {
    Json(
        json!({"ok":true,"files":project_json(&app.0.project.lock().expect("project lock"))["files"]}),
    )
}

async fn exports(State(app): State<App>) -> Json<Value> {
    Json(json!({"ok":true,"exports":export_list(&app.0.project.lock().expect("project lock"))}))
}

fn apply_settings(project: &mut Project, update: &Value) {
    if let Some(preset) = update["preset"]
        .as_str()
        .filter(|id| project::presets().iter().any(|p| p.id == *id))
    {
        project.preset = preset.into();
    }
    if let Some(aspect) = update["aspect"]
        .as_str()
        .filter(|a| ["9:16", "16:9", "1:1"].contains(a))
    {
        project.aspect = aspect.into();
    }
    if let Some(resolution) = update["resolution"]
        .as_str()
        .filter(|r| ["1080", "720", "480"].contains(r))
    {
        project.resolution = resolution.into();
    }
    if let Some(order) = update["order"]
        .as_str()
        .filter(|o| ["chronological", "shortest", "longest", "score"].contains(o))
    {
        project.order = order.into();
    }
    if let Some(max) = update["maxClips"].as_u64() {
        project.max_clips = max.clamp(1, 50) as usize;
    }
    if let Ok(encoding) = serde_json::from_value::<Encoding>(update["encoding"].clone()) {
        project.encoding = encoding;
    }
}

async fn settings(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock");
    apply_settings(&mut project, &update);
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

async fn remove_file(State(app): State<App>, RoutePath(id): RoutePath<String>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock");
    project.files.retain(|f| f.id != id);
    project.clips.retain(|c| c.file_id != id);
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true})))
}

async fn upload(State(app): State<App>, mut multipart: Multipart) -> ApiResult {
    let mut results = Vec::new();
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| error(e.to_string()))?
    {
        if results.len() == 30 {
            return Err(error("Import at most 30 videos at a time."));
        }
        let name = field
            .file_name()
            .unwrap_or("")
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_owned();
        let extension = Path::new(&name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if field.name() != Some("videos") || !project::EXTENSIONS.contains(&extension.as_str()) {
            results.push(json!({"ok":false,"name":name,"error":"Unsupported video format."}));
            continue;
        }
        let id = Uuid::new_v4().to_string();
        let path = app.0.data.join("uploads").join(format!("{id}.{extension}"));
        let mut disk = tokio::fs::File::create(&path)
            .await
            .map_err(|e| error(e.to_string()))?;
        let write_result = async {
            while let Some(chunk) = field.chunk().await.map_err(|e| error(e.to_string()))? {
                disk.write_all(&chunk)
                    .await
                    .map_err(|e| error(e.to_string()))?;
            }
            disk.flush().await.map_err(|e| error(e.to_string()))
        }
        .await;
        drop(disk);
        if let Err(failure) = write_result {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(failure);
        }

        let tools = app.0.tools.clone();
        let probe_path = path.clone();
        let (style, mode) = {
            let project = app.0.project.lock().expect("project lock");
            (project.style(), project.encoding)
        };
        let meta = tokio::task::spawn_blocking(move || {
            let meta = tools.probe(&probe_path)?;
            let analysis = tools.analyze(&probe_path, &meta, style, mode);
            Ok::<_, String>((meta, analysis))
        })
        .await
        .map_err(|e| error(e.to_string()))?;
        match meta {
            Ok((meta, outcome)) => {
                let (analysis, analysis_error) = match outcome {
                    Ok(analysis) => (Some(analysis), String::new()),
                    Err(error) => (None, error),
                };
                let mut project = app.0.project.lock().expect("project lock");
                project.files.push(Source {
                    id: id.clone(),
                    name: name.clone(),
                    path,
                    meta,
                    analysis,
                    analysis_error,
                });
                app.save(&project).map_err(error)?;
                results.push(json!({"ok":true,"id":id,"name":name}));
            }
            Err(failure) => {
                let _ = tokio::fs::remove_file(path).await;
                results.push(json!({"ok":false,"name":name,"error":failure}));
            }
        }
    }
    Ok(Json(json!({"ok":true,"results":results})))
}

async fn auto_edit(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let mut draft = app.0.project.lock().expect("project lock").clone();
    apply_settings(&mut draft, &update);
    if draft.files.is_empty() {
        return Err(error("Import footage first."));
    }
    let tools = app.0.tools.clone();
    let analyzed = tokio::task::spawn_blocking(move || -> Result<Project, String> {
        let style = draft.style();
        for file in &mut draft.files {
            if file.analysis.as_ref().is_some_and(|analysis| {
                analysis.preset == style.id && analysis.encoding == Some(draft.encoding)
            }) {
                continue;
            }
            file.analysis = Some(
                tools
                    .analyze(&file.path, &file.meta, style, draft.encoding)
                    .map_err(|e| format!("{}: {e}", file.name))?,
            );
            file.analysis_error.clear();
        }
        draft.auto_edit();
        Ok(draft)
    })
    .await
    .map_err(|e| error(e.to_string()))?
    .map_err(error)?;

    let mut project = app.0.project.lock().expect("project lock");
    if !project
        .files
        .iter()
        .map(|f| &f.id)
        .eq(analyzed.files.iter().map(|f| &f.id))
    {
        return Err(error(
            "Footage changed during analysis. Run Auto Edit again.",
        ));
    }
    *project = analyzed;
    app.save(&project).map_err(error)?;
    let value = project_json(&project);
    let seconds: f64 = project.clips.iter().map(|c| c.end - c.start).sum();
    Ok(Json(
        json!({"ok":true,"project":value,"timeline":{"clips":value["clips"],"totalDuration":seconds}}),
    ))
}

async fn timeline(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let clips: Vec<Clip> =
        serde_json::from_value(update["clips"].clone()).map_err(|e| error(e.to_string()))?;
    let mut project = app.0.project.lock().expect("project lock");
    if clips.len() > 50
        || clips.iter().any(|clip| {
            clip.start < 0.0
                || clip.end <= clip.start
                || !project
                    .files
                    .iter()
                    .any(|f| f.id == clip.file_id && clip.end <= f.meta.duration + 0.001)
        })
    {
        return Err(error("The timeline contains an invalid source or trim."));
    }
    project.clips = clips;
    app.save(&project).map_err(error)?;
    Ok(Json(
        json!({"ok":true,"timeline":{"clips":project_json(&project)["clips"]}}),
    ))
}

async fn privacy(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let regions: Vec<Region> =
        serde_json::from_value(update["regions"].clone()).map_err(|e| error(e.to_string()))?;
    if regions.len() > 50 {
        return Err(error("Up to 50 redaction regions are supported."));
    }
    let mut project = app.0.project.lock().expect("project lock");
    project.privacy = regions;
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true})))
}

async fn preview(State(app): State<App>) -> ApiResult {
    start_render(app, true, true)
}
async fn export(State(app): State<App>, Json(body): Json<Value>) -> ApiResult {
    start_render(app, false, body["draft"].as_bool().unwrap_or(false))
}

fn start_render(app: App, preview: bool, draft: bool) -> ApiResult {
    let project = app.0.project.lock().expect("project lock").clone();
    if project.clips.is_empty() {
        return Err(error("Create a timeline first."));
    }
    let id = Uuid::new_v4().to_string();
    {
        let mut jobs = app.0.jobs.lock().expect("job lock");
        if jobs.values().any(|job| job.status == "running") {
            return Err(error("A render is already running."));
        }
        if jobs.len() >= 128 {
            jobs.retain(|_, job| job.status == "running");
        }
        jobs.insert(id.clone(), Job::default());
    }
    let job_id = id.clone();
    tokio::task::spawn_blocking(move || {
        let name = format!("autocut-{}.mp4", &job_id[..8]);
        let dir = if preview { "previews" } else { "exports" };
        let target = app.0.data.join(dir).join(&name);
        let result = render::render(&app.0.tools, &project, &target, draft, |ratio, encoder| {
            if let Some(job) = app.0.jobs.lock().expect("job lock").get_mut(&job_id) {
                job.percent = (ratio * 100.0) as u8;
                job.encoder = encoder.into();
            }
        })
        .and_then(|encoded| Ok((encoded, app.0.tools.probe(&target)?)));
        let mut jobs = app.0.jobs.lock().expect("job lock");
        let job = jobs.get_mut(&job_id).expect("running job");
        match result {
            Ok((encoded, meta)) => {
                job.status = "done";
                job.percent = 100;
                job.output = if preview {
                    format!("/media/previews/{name}")
                } else {
                    format!("/exports/{name}")
                };
                job.file_name = name.clone();
                job.encoder = encoded.encoder.into();
                job.decoder = encoded.decoder.into();
                job.diagnostics = encoded.diagnostics;
                job.width = meta.width;
                job.height = meta.height;
                job.duration = meta.duration;
                job.size = std::fs::metadata(&target).map_or(0, |m| m.len());
                if !preview {
                    let mut current = app.0.project.lock().expect("project lock");
                    current.exports.insert(
                        0,
                        Export {
                            file_name: name,
                            encoder: job.encoder.clone(),
                            duration: job.duration,
                            size: job.size,
                            preset: project.preset,
                            aspect: project.aspect,
                            draft,
                        },
                    );
                    current.exports.truncate(25);
                    if let Err(e) = app.save(&current) {
                        job.diagnostics
                            .push(format!("Could not save export history: {e}"));
                    }
                }
            }
            Err(e) => {
                job.status = "failed";
                job.error = e;
            }
        }
    });
    Ok(Json(json!({"ok":true,"jobId":id})))
}

async fn job(State(app): State<App>, RoutePath(id): RoutePath<String>) -> ApiResult {
    let jobs = app.0.jobs.lock().expect("job lock");
    let job = jobs.get(&id).ok_or_else(|| error("Unknown render."))?;
    Ok(Json(json!({"ok":true,"job":job})))
}

fn safe_name(name: &str) -> bool {
    name.ends_with(".mp4")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

async fn serve_export(
    State(app): State<App>,
    RoutePath(file): RoutePath<String>,
    request: Request,
) -> Response {
    serve(&app, "exports", &file, request).await
}

async fn serve_media(
    State(app): State<App>,
    RoutePath((kind, file)): RoutePath<(String, String)>,
    request: Request,
) -> Response {
    if kind != "previews" {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve(&app, &kind, &file, request).await
}

async fn serve(app: &App, kind: &str, file: &str, request: Request<Body>) -> Response {
    if !safe_name(file) {
        return StatusCode::NOT_FOUND.into_response();
    }
    ServeFile::new(app.0.data.join(kind).join(file))
        .oneshot(request)
        .await
        .expect("infallible file service")
        .into_response()
}
