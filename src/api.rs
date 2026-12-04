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
            .route(
                "/api/project-file",
                get(save_project_file)
                    .post(open_project_file)
                    .layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
            )
            .route("/api/variants", post(select_variant))
            .route("/api/portrait-track", post(portrait_track))
            .route("/api/transcript", post(transcript))
            .route("/api/transcribe", post(transcribe))
            .route("/api/transcript-edit", post(transcript_edit))
            .route("/api/quote-preview", post(quote_preview))
            .route("/api/camera-switch", post(camera_switch))
            .route(
                "/seetaface-license",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/plain")],
                        include_str!("../assets/SeetaFace-LICENSE.txt"),
                    )
                }),
            )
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
            .route("/api/batch-export", post(batch_export))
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
    let starts = render::timeline_starts(&project.clips, project.style());
    for (index, (json, clip)) in value["clips"]
        .as_array_mut()
        .expect("clip list")
        .iter_mut()
        .zip(&project.clips)
        .enumerate()
    {
        json["timelineStart"] = json!(starts[index]);
        json["speed"] = json!(render::speed(clip, index, project.style()));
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
    value["variants"] = json!(project.variants.iter().map(|variant| {
        let clips = if project.active_variant == Some(variant.target) { &project.clips } else { &variant.clips };
        json!({"target":variant.target,"duration":render::duration(clips,project.style()),"clipCount":clips.len()})
    }).collect::<Vec<_>>());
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
    let presets = project::presets().iter().map(|p|
        json!({"id":p.id,"name":p.name,"nameEn":p.name,"description":p.description,"emoji":p.emoji})).collect::<Vec<_>>();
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

fn source_text<'a>(update: &'a Value, field: &str) -> Result<&'a str, (StatusCode, Json<Value>)> {
    update[field]
        .as_str()
        .ok_or_else(|| error("Select a media source or a clip first."))
}

async fn portrait_track(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let id = source_text(&update, "clipId")?.to_owned();
    let (clip, source) = {
        let project = app.0.project.lock().expect("project lock");
        let clip = project
            .clips
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| error("Clip missing."))?;
        let source = project
            .files
            .iter()
            .find(|f| f.id == clip.file_id)
            .ok_or_else(|| error("Media missing."))?;
        (clip.clone(), source.clone())
    };
    let tools = app.0.tools.clone();
    let original = clip.clone();
    let crop = tokio::task::spawn_blocking(move || {
        crate::editing::face_crop(&tools, &source.path, &clip, &source.meta)
    })
    .await
    .map_err(|e| error(e.to_string()))?
    .map_err(error)?;
    let mut project = app.0.project.lock().expect("project lock");
    let clip = project
        .clips
        .iter_mut()
        .find(|c| {
            c.id == id
                && c.file_id == original.file_id
                && c.start == original.start
                && c.end == original.end
        })
        .ok_or_else(|| error("The clip changed. Track it again."))?;
    clip.crop = Some(crop);
    project.store_active_variant();
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

async fn transcript(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let id = source_text(&update, "fileId")?;
    let contents = source_text(&update, "srt")?;
    let mut project = app.0.project.lock().expect("project lock");
    let file = project
        .files
        .iter_mut()
        .find(|f| f.id == id)
        .ok_or_else(|| error("Media missing."))?;
    file.transcript = crate::editing::parse_srt(contents, file.meta.duration).map_err(error)?;
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

async fn transcribe(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let id = source_text(&update, "fileId")?;
    let file = app
        .0
        .project
        .lock()
        .expect("project lock")
        .files
        .iter()
        .find(|f| f.id == id)
        .cloned()
        .ok_or_else(|| error("Media missing."))?;
    let original_path = file.path.clone();
    let tools = app.0.tools.clone();
    let directory = app.0.data.join(format!(".speech-{}", Uuid::new_v4()));
    let cues = tokio::task::spawn_blocking(move || {
        crate::editing::transcribe(&tools, &file.path, &directory, file.meta.duration)
    })
    .await
    .map_err(|e| error(e.to_string()))?
    .map_err(error)?;
    let mut project = app.0.project.lock().expect("project lock");
    let file = project
        .files
        .iter_mut()
        .find(|f| f.id == id && f.path == original_path)
        .ok_or_else(|| error("The source changed during transcription."))?;
    file.transcript = cues;
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

fn transcript_cue(
    project: &Project,
    body: &Value,
) -> Result<(String, crate::project::Cue), (StatusCode, Json<Value>)> {
    let id = source_text(body, "fileId")?;
    let index = body["index"]
        .as_u64()
        .and_then(|i| usize::try_from(i).ok())
        .ok_or_else(|| error("Select a transcript cue."))?;
    project
        .files
        .iter()
        .find(|f| f.id == id)
        .and_then(|f| f.transcript.get(index))
        .map(|cue| (id.to_owned(), cue.clone()))
        .ok_or_else(|| error("The transcript cue is missing."))
}

async fn transcript_edit(State(app): State<App>, Json(body): Json<Value>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock");
    let (file_id, cue) = transcript_cue(&project, &body)?;
    let keep = match body["action"].as_str() {
        Some("keep") => true,
        Some("cut") => false,
        _ => return Err(error("Choose Keep or Cut.")),
    };
    if cue.end - cue.start < 0.05 {
        return Err(error("The cue is shorter than one editable segment."));
    }
    let mut updated = Vec::new();
    let mut extra_regions = Vec::new();
    let mut matched = false;
    for clip in &project.clips {
        let start = clip.start.max(cue.start);
        let end = clip.end.min(cue.end);
        if clip.file_id != file_id || end - start < 0.05 {
            updated.push(clip.clone());
            continue;
        }
        matched = true;
        if clip.locked {
            if !keep {
                return Err(error(
                    "Unlock the overlapping clip before cutting this passage.",
                ));
            }
            updated.push(clip.clone());
            continue;
        }
        let fragments = [
            (clip.start, start, false),
            (start, end, keep),
            (end, clip.end, false),
        ];
        let mut first = true;
        for (index, (start, end, locked)) in fragments.into_iter().enumerate() {
            if (index == 1 && !keep) || end - start < 0.05 {
                continue;
            }
            let mut segment = clip.clone();
            segment.start = start;
            segment.end = end;
            segment.locked = locked;
            if !first {
                segment.id = Uuid::new_v4().to_string();
                segment.transition = None;
                extra_regions.extend(
                    project
                        .privacy
                        .iter()
                        .filter(|r| r.clip_id.as_deref() == Some(&clip.id))
                        .map(|r| crate::project::Region {
                            id: Uuid::new_v4().to_string(),
                            clip_id: Some(segment.id.clone()),
                            ..r.clone()
                        }),
                );
            }
            first = false;
            updated.push(segment);
        }
    }
    if !matched && !keep {
        return Err(error("This passage is not on the active timeline."));
    }
    if !matched {
        updated.push(Clip {
            id: Uuid::new_v4().to_string(),
            file_id,
            start: cue.start,
            end: cue.end,
            transition: None,
            locked: true,
            crop: None,
            audio_reference: None,
            speed_override: None,
        });
    }
    if !validate_timeline(&project, &updated) || project.privacy.len() + extra_regions.len() > 50 {
        return Err(error("This edit exceeds the timeline or redaction limits."));
    }
    project.clips = updated;
    project.privacy.extend(extra_regions);
    let ids = project
        .clips
        .iter()
        .map(|c| c.id.clone())
        .collect::<std::collections::HashSet<_>>();
    project
        .privacy
        .retain(|r| r.clip_id.as_ref().is_none_or(|id| ids.contains(id)));
    project.store_active_variant();
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

async fn quote_preview(State(app): State<App>, Json(body): Json<Value>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock").clone();
    let (file_id, cue) = transcript_cue(&project, &body)?;
    project.clips = vec![Clip {
        id: Uuid::new_v4().to_string(),
        file_id,
        start: cue.start,
        end: cue.end.min(cue.start + 30.0),
        transition: None,
        locked: false,
        crop: None,
        audio_reference: None,
        speed_override: None,
    }];
    project.privacy.clear();
    enqueue_render(app, project, true, true)
}

async fn camera_switch(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let id = source_text(&update, "clipId")?;
    let camera_id = source_text(&update, "cameraId")?;
    let (original, reference, camera) = {
        let project = app.0.project.lock().expect("project lock");
        let clip = project
            .clips
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| error("Clip missing."))?;
        let master_id = clip
            .audio_reference
            .as_ref()
            .map_or(clip.file_id.as_str(), |audio| &audio.file_id);
        let reference = project
            .files
            .iter()
            .find(|f| f.id == master_id)
            .ok_or_else(|| error("Master audio missing."))?;
        let camera = project
            .files
            .iter()
            .find(|f| f.id == camera_id)
            .ok_or_else(|| error("Camera missing."))?;
        if !reference.meta.has_audio || !camera.meta.has_audio {
            return Err(error("Both cameras need a shared audio track."));
        }
        (clip.clone(), reference.clone(), camera.clone())
    };
    let tools = app.0.tools.clone();
    let reference_path = reference.path.clone();
    let camera_path = camera.path.clone();
    let offset = if reference.id == camera.id {
        0.0
    } else {
        tokio::task::spawn_blocking(move || {
            crate::editing::camera_offset(&tools, &reference_path, &camera_path)
        })
        .await
        .map_err(|e| error(e.to_string()))?
        .map_err(error)?
    };
    let master_offset = original
        .audio_reference
        .as_ref()
        .map_or(0.0, |audio| audio.offset);
    let split = update["sourceTime"].as_f64();
    let source_start = split.unwrap_or(original.start);
    if split.is_some()
        && (original.locked
            || source_start <= original.start + 0.1
            || source_start >= original.end - 0.1)
    {
        return Err(error("Choose an unlocked clip and a playhead inside it."));
    }
    let start = source_start + master_offset + offset;
    let end = original.end + master_offset + offset;
    if start < -0.001 || end > camera.meta.duration + 0.001 {
        return Err(error("That camera does not cover the whole clip."));
    }
    let mut project = app.0.project.lock().expect("project lock");
    if !project.files.iter().any(|f| f.id == camera.id)
        || !project.files.iter().any(|f| f.id == reference.id)
    {
        return Err(error("A camera was removed while synchronizing."));
    }
    let index = project
        .clips
        .iter()
        .position(|c| {
            c.id == id
                && c.file_id == original.file_id
                && c.start == original.start
                && c.end == original.end
                && c.locked == original.locked
        })
        .ok_or_else(|| error("The clip changed. Synchronize it again."))?;
    let mut switched_index = index;
    if split.is_some() {
        if project.clips.len() >= 50 {
            return Err(error("The timeline already has 50 clips."));
        }
        let style = project.style();
        for (i, clip) in project.clips.iter_mut().enumerate() {
            clip.speed_override = Some(render::speed(clip, i, style));
        }
        let mut tail = project.clips[index].clone();
        tail.id = Uuid::new_v4().to_string();
        tail.transition = None;
        project.clips[index].end = source_start;
        switched_index += 1;
        project.clips.insert(switched_index, tail);
    }
    let clip = &mut project.clips[switched_index];
    clip.file_id = camera.id.clone();
    clip.start = start.max(0.0);
    clip.end = end.min(camera.meta.duration);
    clip.crop = None;
    clip.audio_reference = (camera.id != reference.id).then_some(crate::project::AudioReference {
        file_id: reference.id,
        offset: -offset,
    });
    let switched_id = clip.id.clone();
    if split.is_some() {
        let mut regions: Vec<_> = project
            .privacy
            .iter()
            .filter(|r| r.clip_id.as_deref() == Some(id))
            .map(|r| Region {
                id: Uuid::new_v4().to_string(),
                clip_id: Some(switched_id.clone()),
                ..r.clone()
            })
            .collect();
        project.privacy.append(&mut regions);
    }
    project.store_active_variant();
    app.save(&project).map_err(error)?;
    Ok(Json(
        json!({"ok":true,"project":project_json(&project),"offset":offset,"clipId":switched_id}),
    ))
}

async fn settings(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock");
    apply_settings(&mut project, &update);
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

async fn save_project_file(State(app): State<App>) -> Response {
    let mut project = app.0.project.lock().expect("project lock").clone();
    project.store_active_variant();
    (
        [(
            header::CONTENT_DISPOSITION,
            "attachment; filename=AutoCut-Project.autocut",
        )],
        Json(json!({"format":"autocut-project","version":1,"project":project})),
    )
        .into_response()
}

fn validate_timeline(project: &Project, clips: &[Clip]) -> bool {
    let mut ids = std::collections::HashSet::new();
    clips.len() <= 50
        && clips.iter().all(|clip| {
            ids.insert(&clip.id)
                && !clip.id.is_empty()
                && clip
                    .id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                && clip.start >= 0.0
                && clip.end > clip.start
                && project
                    .files
                    .iter()
                    .any(|file| file.id == clip.file_id && clip.end <= file.meta.duration + 0.001)
        })
}

async fn open_project_file(State(app): State<App>, Json(document): Json<Value>) -> ApiResult {
    if document["format"] != "autocut-project" || document["version"] != 1 {
        return Err(error("This is not a supported AutoCut project."));
    }
    let mut incoming: Project = serde_json::from_value(document["project"].clone())
        .map_err(|e| error(format!("Could not read the project: {e}")))?;
    let mut current = app.0.project.lock().expect("project lock");
    let uploads = app
        .0
        .data
        .join("uploads")
        .canonicalize()
        .map_err(|e| error(e.to_string()))?;
    let mut ids = std::collections::HashSet::new();
    for file in &mut incoming.files {
        if !ids.insert(file.id.clone())
            || file.id.is_empty()
            || !file
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(error("The project contains an invalid source id."));
        }
        let path = file
            .path
            .canonicalize()
            .map_err(|_| error(format!("Media missing: {}", file.name)))?;
        if !path.is_file()
            || (!path.starts_with(&uploads)
                && !current.files.iter().any(|known| {
                    known
                        .path
                        .canonicalize()
                        .is_ok_and(|known_path| known_path == path)
                }))
        {
            return Err(error(format!(
                "Media is outside the AutoCut library: {}",
                file.name
            )));
        }
        if !file.meta.duration.is_finite() || file.meta.duration <= 0.0 {
            return Err(error("The project contains invalid media metadata."));
        }
        file.path = path;
    }
    if !validate_timeline(&incoming, &incoming.clips)
        || incoming.privacy.len() > 50
        || incoming.variants.len() > 3
        || incoming.variants.iter().any(|variant| {
            ![30, 60, 120].contains(&variant.target)
                || variant.privacy.len() > 50
                || !validate_timeline(&incoming, &variant.clips)
        })
    {
        return Err(error("The project contains an invalid timeline."));
    }
    for region in incoming.privacy.iter_mut().chain(
        incoming
            .variants
            .iter_mut()
            .flat_map(|variant| &mut variant.privacy),
    ) {
        region.id = Uuid::new_v4().to_string();
    }
    app.save(&incoming).map_err(error)?;
    *current = incoming;
    Ok(Json(json!({"ok":true,"project":project_json(&current)})))
}

async fn select_variant(State(app): State<App>, Json(body): Json<Value>) -> ApiResult {
    let target = body["target"]
        .as_u64()
        .and_then(|seconds| u32::try_from(seconds).ok())
        .ok_or_else(|| error("Choose a timeline variant."))?;
    let mut project = app.0.project.lock().expect("project lock");
    if !project.select_variant(target) {
        return Err(error("Generate timeline variants first."));
    }
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true,"project":project_json(&project)})))
}

async fn remove_file(State(app): State<App>, RoutePath(id): RoutePath<String>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock");
    project.files.retain(|f| f.id != id);
    project.clips.retain(|c| {
        c.file_id != id
            && c.audio_reference
                .as_ref()
                .is_none_or(|audio| audio.file_id != id)
    });
    for variant in &mut project.variants {
        variant.clips.retain(|c| {
            c.file_id != id
                && c.audio_reference
                    .as_ref()
                    .is_none_or(|audio| audio.file_id != id)
        });
    }
    project.store_active_variant();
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
                    transcript: vec![],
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
    let baseline = serde_json::to_value(&draft).map_err(|e| error(e.to_string()))?;
    apply_settings(&mut draft, &update);
    let variants =
        update["variants"].as_bool().unwrap_or(false) || draft.clips.iter().any(|clip| clip.locked);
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
        if variants {
            let selected = draft.active_variant.unwrap_or(30);
            draft.build_variants();
            draft.active_variant = None;
            draft.select_variant(selected);
        } else {
            draft.auto_edit();
        }
        Ok(draft)
    })
    .await
    .map_err(|e| error(e.to_string()))?
    .map_err(error)?;

    let mut project = app.0.project.lock().expect("project lock");
    if serde_json::to_value(&*project).map_err(|e| error(e.to_string()))? != baseline {
        return Err(error(
            "The project changed during analysis. Run Auto Edit again.",
        ));
    }
    app.save(&analyzed).map_err(error)?;
    *project = analyzed;
    let value = project_json(&project);
    let seconds = render::duration(&project.clips, project.style());
    Ok(Json(
        json!({"ok":true,"project":value,"timeline":{"clips":value["clips"],"totalDuration":seconds}}),
    ))
}

async fn timeline(State(app): State<App>, Json(update): Json<Value>) -> ApiResult {
    let clips: Vec<Clip> =
        serde_json::from_value(update["clips"].clone()).map_err(|e| error(e.to_string()))?;
    let mut project = app.0.project.lock().expect("project lock");
    if !validate_timeline(&project, &clips) {
        return Err(error("The timeline contains an invalid source or trim."));
    }
    project.clips = clips;
    project.store_active_variant();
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
    project.store_active_variant();
    app.save(&project).map_err(error)?;
    Ok(Json(json!({"ok":true})))
}

async fn preview(State(app): State<App>) -> ApiResult {
    start_render(app, true, true, None)
}
async fn export(State(app): State<App>, Json(body): Json<Value>) -> ApiResult {
    let aspect = body["aspect"]
        .as_str()
        .filter(|aspect| ["16:9", "9:16", "1:1"].contains(aspect));
    start_render(app, false, body["draft"].as_bool().unwrap_or(false), aspect)
}

fn start_render(app: App, preview: bool, draft: bool, aspect: Option<&str>) -> ApiResult {
    let mut project = app.0.project.lock().expect("project lock").clone();
    if let Some(aspect) = aspect {
        project.aspect = aspect.into();
    }
    enqueue_render(app, project, preview, draft)
}

async fn batch_export(State(app): State<App>, Json(body): Json<Value>) -> ApiResult {
    let source = app.0.project.lock().expect("project lock").clone();
    let formats = body["formats"]
        .as_array()
        .filter(|items| (1..=3).contains(&items.len()))
        .ok_or_else(|| error("Choose one to three output formats."))?;
    let mut aspects = std::collections::HashSet::new();
    let mut renders = Vec::new();
    for format in formats {
        let aspect = format["aspect"]
            .as_str()
            .filter(|aspect| ["16:9", "9:16", "1:1"].contains(aspect))
            .ok_or_else(|| error("Invalid output aspect ratio."))?;
        if !aspects.insert(aspect) {
            return Err(error("Each aspect ratio can be queued once."));
        }
        let mut project = source.clone();
        project.aspect = aspect.into();
        project.export_subtitles = format["subtitles"].as_bool().unwrap_or(false);
        project.export_center_crop = format["centerCrop"].as_bool().unwrap_or(false);
        if project.export_center_crop {
            for clip in &mut project.clips {
                clip.crop = None;
            }
        }
        renders.push((project, false, false));
    }
    let ids = queue(app, renders)?;
    Ok(Json(json!({"ok":true,"jobIds":ids})))
}

fn enqueue_render(app: App, project: Project, preview: bool, draft: bool) -> ApiResult {
    let ids = queue(app, vec![(project, preview, draft)])?;
    Ok(Json(json!({"ok":true,"jobId":ids[0]})))
}

fn queue(
    app: App,
    renders: Vec<(Project, bool, bool)>,
) -> Result<Vec<String>, (StatusCode, Json<Value>)> {
    if renders
        .iter()
        .any(|(project, _, _)| project.clips.is_empty())
    {
        return Err(error("Create a timeline first."));
    }
    let ids: Vec<_> = renders.iter().map(|_| Uuid::new_v4().to_string()).collect();
    {
        let mut jobs = app.0.jobs.lock().expect("job lock");
        if jobs
            .values()
            .any(|job| matches!(job.status, "running" | "queued"))
        {
            return Err(error("A render is already running."));
        }
        if jobs.len() >= 128 {
            jobs.clear();
        }
        for id in &ids {
            jobs.insert(
                id.clone(),
                Job {
                    status: "queued",
                    ..Default::default()
                },
            );
        }
    }
    let queued = ids.clone();
    tokio::task::spawn_blocking(move || {
        for (job_id, (project, preview, draft)) in queued.into_iter().zip(renders) {
            run_render(&app, job_id, project, preview, draft);
        }
    });
    Ok(ids)
}

fn run_render(app: &App, job_id: String, project: Project, preview: bool, draft: bool) {
    if let Some(job) = app.0.jobs.lock().expect("job lock").get_mut(&job_id) {
        job.status = "running";
    }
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
