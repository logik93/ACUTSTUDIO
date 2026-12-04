#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod editing;
mod media;
mod project;
mod render;

use media::Tools;
use project::{Project, Region, Source};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn data_directory() -> PathBuf {
    std::env::var_os("AUTOCUT_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("APPDATA")
                .or_else(|| std::env::var_os("XDG_DATA_HOME"))
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
                })
                .unwrap_or_else(std::env::temp_dir);
            home.join("AutoCut Studio")
        })
}

fn smoke_test(data: &Path) -> Result<(), String> {
    let tools = Tools::load(data)?;
    let dir = data.join(format!("smoke-{}", render::timestamp()));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let result = (|| {
        let input = dir.join("sample.MTS");
        let output = dir.join("output.mp4");
        let status = media::command(&tools.ffmpeg)
            .args([
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x240:r=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000",
                "-c:a",
                "ac3",
                "-t",
                "3",
                "-c:v",
                "libx264",
                "-flags",
                "+ilme+ildct",
                "-x264-params",
                "tff=1",
                "-f",
                "mpegts",
                "-mpegts_m2ts_mode",
                "1",
            ])
            .arg(&input)
            .status()
            .map_err(|err| err.to_string())?;
        if !status.success() {
            return Err("Could not create MTS fixture".into());
        }
        let mut project = Project {
            resolution: "480".into(),
            ..Project::default()
        };
        let meta = tools.probe(&input)?;
        if meta.field_order.as_deref() != Some("tt") {
            return Err("The MTS fixture was not identified as interlaced".into());
        }
        let analysis = tools.analyze(&input, &meta, project.style(), project.encoding)?;
        project.files.push(Source {
            id: "sample".into(),
            name: "sample.MTS".into(),
            path: input,
            meta,
            analysis: Some(analysis),
            ..Source::default()
        });
        project.auto_edit();
        let second = project
            .clips
            .first()
            .cloned()
            .ok_or("Auto Edit produced no clips")?;
        project.clips.push(project::Clip {
            id: "second".into(),
            transition: Some(project.style().transition.clone()),
            ..second
        });
        project.privacy.push(Region {
            x: 0.1,
            y: 0.1,
            w: 0.3,
            h: 0.2,
            mode: "blur".into(),
            ..Region::default()
        });
        let preview = dir.join("preview.mp4");
        let draft = render::render(&tools, &project, &preview, true, |_, _| {})?;
        let _ = tools.thumbnail(&preview, 0.0)?;
        eprintln!("Preview: {} / {}", draft.encoder, draft.decoder);
        project.files[0].transcript = editing::parse_srt(
            "1\n00:00:00,200 --> 00:00:01,100\nSmoke test caption.",
            project.files[0].meta.duration,
        )?;
        project.export_subtitles = true;
        let result = render::render(&tools, &project, &output, false, |_, _| {})?;
        let subtitle = media::command(&tools.ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "s:0",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(&output)
            .output()
            .map_err(|e| e.to_string())?;
        if !subtitle.status.success()
            || !String::from_utf8_lossy(&subtitle.stdout).contains("mov_text")
        {
            return Err("The rendered MP4 has no embedded subtitle stream".into());
        }
        let movie = tools.probe(&output)?;
        if !movie.has_audio || movie.width != 480 || movie.height != 854 {
            return Err("The rendered MP4 has unexpected dimensions or no audio track".into());
        }
        let _ = tools.thumbnail(&output, 0.0)?;
        eprintln!("MTS -> timeline -> redacted MP4 ({})", result.encoder);
        if !result.diagnostics.is_empty() {
            eprintln!("{}", result.diagnostics.join("\n"));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(dir);
    result
}

fn run() -> Result<(), String> {
    let data = data_directory();
    let args: Vec<_> = std::env::args_os().collect();
    if args.iter().any(|arg| arg == "--smoke-test") {
        return smoke_test(&data);
    }
    let serve = args.iter().any(|arg| arg == "--serve");
    let tools = Tools::load(&data)?;
    let app = api::App::new(data.clone(), tools)?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let url = app.launch_url(address);
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let server = async move {
        let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
        axum::serve(listener, app.router())
            .await
            .map_err(|e| e.to_string())
    };
    if serve || !cfg!(windows) {
        println!("{url}");
        return runtime.block_on(server);
    }
    let _server = runtime.spawn(server);
    #[cfg(windows)]
    open_window(&url, &data, args.iter().any(|arg| arg == "--smoke-ui"))?;
    Ok(())
}

#[cfg(windows)]
fn open_window(url: &str, data: &Path, smoke: bool) -> Result<(), String> {
    use tao::{
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        window::WindowBuilder,
    };
    use wry::{WebContext, WebViewBuilder};
    let events = EventLoopBuilder::<bool>::with_user_event().build();
    let proxy = events.create_proxy();
    let window = WindowBuilder::new()
        .with_title("AutoCut Studio")
        .with_inner_size(tao::dpi::LogicalSize::new(1440.0, 920.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(850.0, 600.0))
        .build(&events)
        .map_err(|e| e.to_string())?;
    let origin = url
        .split_once("/?")
        .ok_or("Invalid editor origin")?
        .0
        .to_owned()
        + "/";
    let mut context = WebContext::new(Some(data.join("webview")));
    let mut builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_navigation_handler(move |uri| uri.starts_with(&origin))
        .with_download_started_handler(|_, destination| {
            let name = destination
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let (label, extension) = match destination.extension().and_then(|ext| ext.to_str()) {
                Some("autocut") => ("AutoCut project", "autocut"),
                Some("srt") => ("SubRip subtitles", "srt"),
                _ => ("MP4 video", "mp4"),
            };
            let Some(chosen) = rfd::FileDialog::new()
                .add_filter(label, &[extension])
                .set_file_name(name.as_ref())
                .save_file()
            else {
                return false;
            };
            *destination = chosen;
            true
        });
    if smoke {
        let timeout = proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(30));
            let _ = timeout.send_event(false);
        });
        builder = builder
            .with_ipc_handler(move |request| {
                let _ = proxy.send_event(request.body() == "ready");
            })
            .with_initialization_script(
                r#"
            window.addEventListener('DOMContentLoaded', async () => {
                for (let i = 0; i < 80; i++) {
                    if (document.querySelector('#ffmpegBadge.badge-ok') &&
                        document.querySelectorAll('#presetGrid .preset-card').length === 6 &&
                        document.querySelector('#encodingSel') &&
                        document.styleSheets.length > 0) {
                        const timeline = document.querySelector('#timeline');
                        const variants = document.querySelector('#variantBar');
                        const editor = document.querySelector('#clipEditor');
                        editor.classList.remove('hidden');
                        variants.hidden = false;
                        variants.textContent = '30s · 60s · 120s';
                        timeline.replaceChildren(...Array.from({ length: 12 }, (_, i) => {
                            const clip = document.createElement('div');
                            clip.className = 'clip';
                            clip.textContent = 'Clip ' + (i + 1);
                            return clip;
                        }));
                        const section = timeline.parentElement.getBoundingClientRect();
                        const rail = timeline.getBoundingClientRect();
                        const editorBox = editor.getBoundingClientRect();
                        const fits = rail.height >= 119 && rail.bottom <= section.bottom + 1 &&
                            editorBox.top >= section.bottom &&
                            document.documentElement.scrollWidth <= window.innerWidth;
                        window.ipc.postMessage(fits ? 'ready' : 'failed');
                        return;
                    }
                    await new Promise(resolve => setTimeout(resolve, 200));
                }
                window.ipc.postMessage('failed');
            });
        "#,
            );
    }
    let webview = builder
        .build(&window)
        .map_err(|e| format!("Could not start Microsoft Edge WebView2: {e}"))?;
    events.run(move |event, _, flow| {
        let _keep_alive = (&webview, &window, &context);
        *flow = ControlFlow::Wait;
        if let Event::UserEvent(ok) = event {
            std::process::exit(if ok { 0 } else { 1 });
        }
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *flow = ControlFlow::Exit;
        }
    })
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        #[cfg(windows)]
        if !std::env::args_os().any(|arg| arg == "--smoke-test" || arg == "--smoke-ui") {
            rfd::MessageDialog::new()
                .set_title("AutoCut Studio")
                .set_description(&error)
                .show();
        }
        std::process::exit(1);
    }
}
