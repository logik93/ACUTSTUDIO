#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod media;
mod project;
mod render;

use eframe::egui;
use media::Tools;
use project::{Encoding, Export, Project, Region, Source, TRANSITIONS, Transition, presets};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
};

enum Update {
    Progress(f32, String),
    Imported(Vec<Source>, Vec<String>),
    Analysis(Vec<Source>, Vec<String>),
    Rendered(Result<(PathBuf, media::Encoded), String>, bool),
    Frame(Result<image::RgbaImage, String>),
}

struct Editor {
    project: Project,
    data: PathBuf,
    tools: Result<Tools, String>,
    messages: (Sender<Update>, Receiver<Update>),
    status: String,
    diagnostics: String,
    busy: bool,
    progress: f32,
    preview: Option<PathBuf>,
    texture: Option<egui::TextureHandle>,
    preview_at: f64,
    preview_duration: f64,
    confirm_reset: bool,
    draw_region: bool,
    drag_start: Option<egui::Pos2>,
    region_mode: String,
    saved: Vec<u8>,
}

impl Editor {
    fn new(data: PathBuf) -> Self {
        let path = data.join("project-rust.json");
        let previous = data.join("state").join("project.json");
        let mut status = "Ready".into();
        let project_path = if path.exists() { path } else { previous };
        let project = match fs::read(&project_path) {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|error| {
                status = format!("Could not read the previous project: {error}");
                Project::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Project::default(),
            Err(error) => {
                status = format!("Could not open project: {error}");
                Project::default()
            }
        };
        let saved = serde_json::to_vec_pretty(&project).unwrap_or_default();
        let tools = Tools::load(&data);
        Self {
            project,
            tools,
            data,
            messages: mpsc::channel(),
            status,
            diagnostics: String::new(),
            busy: false,
            progress: 0.0,
            preview: None,
            texture: None,
            preview_at: 0.0,
            preview_duration: 0.0,
            confirm_reset: false,
            draw_region: false,
            drag_start: None,
            region_mode: "blur".into(),
            saved,
        }
    }

    fn task(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(Tools, Sender<Update>, egui::Context) + Send + 'static,
    ) {
        let tools = match &self.tools {
            Ok(tools) => tools.clone(),
            Err(error) => {
                self.status = error.clone();
                return;
            }
        };
        self.busy = true;
        self.progress = 0.0;
        let tx = self.messages.0.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            work(tools, tx, ctx.clone());
            ctx.request_repaint();
        });
    }

    fn import(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if self.busy || paths.is_empty() {
            return;
        }
        let existing: Vec<_> = self.project.files.iter().map(|f| f.path.clone()).collect();
        let style = self.project.style();
        self.status = "Importing and analyzing footage…".into();
        self.task(ctx, move |tools, tx, _| {
            let mut files = Vec::new();
            let mut errors = Vec::new();
            for path in paths {
                if existing.contains(&path) || files.iter().any(|file: &Source| file.path == path) {
                    continue;
                }
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let result = tools.probe(&path).and_then(|meta| {
                    let analysis = tools.analyze(&path, &meta, style)?;
                    Ok(Source {
                        id: format!("source-{}", render::timestamp()),
                        name: name.clone(),
                        path,
                        meta,
                        analysis: Some(analysis),
                    })
                });
                match result {
                    Ok(file) => files.push(file),
                    Err(error) => errors.push(format!("{name}: {error}")),
                }
            }
            let _ = tx.send(Update::Imported(files, errors));
        });
    }

    fn auto_edit(&mut self, ctx: &egui::Context) {
        let style = self.project.style();
        let mut files = self.project.files.clone();
        self.status = "Analyzing scenes and silence…".into();
        self.task(ctx, move |tools, tx, _| {
            let mut errors = Vec::new();
            for file in &mut files {
                match tools.analyze(&file.path, &file.meta, style) {
                    Ok(analysis) => file.analysis = Some(analysis),
                    Err(error) => errors.push(format!("{}: {error}", file.name)),
                }
            }
            let _ = tx.send(Update::Analysis(files, errors));
        });
    }

    fn render(&mut self, ctx: &egui::Context, draft: bool) {
        let destination = if draft {
            let dir = self.data.join("previews");
            if let Err(error) = fs::create_dir_all(&dir) {
                self.status = error.to_string();
                return;
            }
            dir.join(format!("preview-{}.mp4", render::timestamp()))
        } else {
            let Some(file) = rfd::FileDialog::new()
                .add_filter("MP4 video", &["mp4"])
                .set_file_name("autocut-export.mp4")
                .save_file()
            else {
                return;
            };
            file.with_extension("mp4")
        };
        let project = self.project.clone();
        self.diagnostics.clear();
        self.task(ctx, move |tools, tx, ctx| {
            let result =
                render::render(&tools, &project, &destination, draft, |percent, encoder| {
                    let _ = tx.send(Update::Progress(percent, encoder.to_owned()));
                    ctx.request_repaint();
                })
                .map(|encoded| (destination, encoded));
            let _ = tx.send(Update::Rendered(result, draft));
        });
    }

    fn load_frame(&mut self, ctx: &egui::Context) {
        let Some(path) = self.preview.clone() else {
            return;
        };
        let at = self.preview_at;
        self.task(ctx, move |tools, tx, _| {
            let _ = tx.send(Update::Frame(tools.thumbnail(&path, at)));
        });
    }

    fn handle_updates(&mut self, ctx: &egui::Context) {
        while let Ok(update) = self.messages.1.try_recv() {
            match update {
                Update::Progress(percent, encoder) => {
                    self.progress = percent;
                    self.status = format!("Rendering with {encoder}…");
                }
                Update::Imported(files, errors) => {
                    self.busy = false;
                    self.status = format!("Imported {} video(s).", files.len());
                    self.diagnostics = errors.join("\n\n");
                    self.project.files.extend(files);
                }
                Update::Analysis(files, errors) => {
                    self.busy = false;
                    self.project.files = files;
                    self.project.auto_edit();
                    self.status = format!("Created {} timeline clip(s).", self.project.clips.len());
                    self.diagnostics = errors.join("\n\n");
                }
                Update::Rendered(result, draft) => {
                    self.busy = false;
                    match result {
                        Ok((path, encoded)) => {
                            self.diagnostics = encoded.diagnostics.join("\n\n");
                            self.status = format!(
                                "{} complete · {}",
                                if draft { "Preview" } else { "Export" },
                                encoded.encoder
                            );
                            if !draft {
                                self.project.exports.insert(
                                    0,
                                    Export {
                                        file_name: path.to_string_lossy().into_owned(),
                                        encoder: encoded.encoder.into(),
                                    },
                                );
                                self.project.exports.truncate(25);
                            }
                            if let Some(old) = self
                                .preview
                                .take()
                                .filter(|old| old.starts_with(self.data.join("previews")))
                            {
                                let _ = fs::remove_file(old);
                            }
                            self.preview_duration = self
                                .tools
                                .as_ref()
                                .ok()
                                .and_then(|tools| tools.probe(&path).ok())
                                .map_or(0.0, |meta| meta.duration);
                            self.preview_at = 0.0;
                            self.preview = Some(path);
                            self.load_frame(ctx);
                        }
                        Err(error) => {
                            self.status = "Render failed.".into();
                            self.diagnostics = error;
                        }
                    }
                }
                Update::Frame(result) => {
                    self.busy = false;
                    match result {
                        Ok(image) => {
                            let pixels = egui::ColorImage::from_rgba_unmultiplied(
                                [image.width() as usize, image.height() as usize],
                                image.as_raw(),
                            );
                            self.texture =
                                Some(ctx.load_texture("preview", pixels, Default::default()));
                        }
                        Err(error) => self.diagnostics = error,
                    }
                }
            }
        }
    }

    fn save(&mut self) {
        let Ok(current) = serde_json::to_vec_pretty(&self.project) else {
            return;
        };
        if current == self.saved {
            return;
        }
        let path = self.data.join("project-rust.json");
        let temp = self
            .data
            .join(format!("project-rust-{}.tmp", std::process::id()));
        match fs::write(&temp, &current).and_then(|()| fs::rename(&temp, &path)) {
            Ok(()) => self.saved = current,
            Err(error) => self.status = format!("Could not save project: {error}"),
        }
    }

    fn preview_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Preview");
        if let Some(path) = self.preview.as_ref() {
            if ui.button("Play video").clicked() {
                open_file(path);
            }
            ui.add(
                egui::Slider::new(
                    &mut self.preview_at,
                    0.0..=(self.preview_duration - 0.12).max(0.0),
                )
                .suffix(" s"),
            );
            if ui
                .add_enabled(!self.busy, egui::Button::new("Show frame"))
                .clicked()
            {
                self.load_frame(ctx);
            }
        }
        let Some(texture) = self.texture.as_ref() else {
            return;
        };
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.draw_region, "Draw redaction");
            select(
                ui,
                "redaction",
                &mut self.region_mode,
                &[
                    ("blur", "Blur"),
                    ("pixelate", "Pixelate"),
                    ("box", "Solid box"),
                ],
            );
        });
        let max = egui::vec2(ui.available_width().min(660.0), 360.0);
        let source_size = texture.size_vec2();
        let scale = (max.x / source_size.x).min(max.y / source_size.y);
        let response = ui.add(
            egui::Image::new(texture)
                .fit_to_exact_size(source_size * scale)
                .sense(if self.draw_region {
                    egui::Sense::drag()
                } else {
                    egui::Sense::hover()
                }),
        );
        let rect = response.rect;
        if response.drag_started() {
            self.drag_start = response.interact_pointer_pos();
        }
        if response.drag_stopped()
            && let Some(start) = self.drag_start.take()
            && let Some(end) = response.interact_pointer_pos()
        {
            let selection = egui::Rect::from_two_pos(start, end).intersect(rect);
            if selection.width() > 5.0 && selection.height() > 5.0 {
                self.project.privacy.push(Region {
                    x: (selection.min.x - rect.min.x) / rect.width(),
                    y: (selection.min.y - rect.min.y) / rect.height(),
                    w: selection.width() / rect.width(),
                    h: selection.height() / rect.height(),
                    mode: self.region_mode.clone(),
                    clip_id: None,
                });
            }
        }
        for region in &self.project.privacy {
            let origin = rect.min + egui::vec2(region.x * rect.width(), region.y * rect.height());
            let region_rect = egui::Rect::from_min_size(
                origin,
                egui::vec2(region.w * rect.width(), region.h * rect.height()),
            );
            ui.painter().rect_stroke(
                region_rect,
                0.0,
                egui::Stroke::new(1.5, egui::Color32::LIGHT_RED),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(start) = self.drag_start
            && let Some(end) = response.interact_pointer_pos()
        {
            ui.painter().rect_stroke(
                egui::Rect::from_two_pos(start, end).intersect(rect),
                0.0,
                egui::Stroke::new(1.5, egui::Color32::YELLOW),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn timeline_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Timeline");
        let mut action = None;
        let count = self.project.clips.len();
        for (index, clip) in self.project.clips.iter_mut().enumerate() {
            let Some(source) = self.project.files.iter().find(|f| f.id == clip.file_id) else {
                continue;
            };
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.strong(format!("{} · {}", index + 1, source.name));
                    if ui.add_enabled(index > 0, egui::Button::new("↑")).clicked() {
                        action = Some((index, index - 1));
                    }
                    if ui
                        .add_enabled(index + 1 < count, egui::Button::new("↓"))
                        .clicked()
                    {
                        action = Some((index, index + 1));
                    }
                    if ui.button("Remove").clicked() {
                        action = Some((index, index));
                    }
                });
                ui.horizontal(|ui| {
                    let duration = source.meta.duration.max(0.05);
                    ui.label("In");
                    ui.add(
                        egui::DragValue::new(&mut clip.start)
                            .speed(0.025)
                            .range(0.0..=(clip.end - 0.05).max(0.0))
                            .suffix(" s"),
                    );
                    ui.label("Out");
                    ui.add(
                        egui::DragValue::new(&mut clip.end)
                            .speed(0.025)
                            .range((clip.start + 0.05).min(duration)..=duration)
                            .suffix(" s"),
                    );
                });
                if index > 0 {
                    let transition = clip.transition.get_or_insert_with(|| Transition {
                        kind: "cut".into(),
                        duration: 0.3,
                    });
                    ui.horizontal(|ui| {
                        ui.label("Incoming transition");
                        let options: Vec<_> =
                            TRANSITIONS.iter().map(|&name| (name, name)).collect();
                        select(ui, ("transition", index), &mut transition.kind, &options);
                        if transition.kind != "cut" {
                            ui.add(
                                egui::DragValue::new(&mut transition.duration)
                                    .range(0.05..=3.0)
                                    .speed(0.025)
                                    .suffix(" s"),
                            );
                        }
                    });
                }
            });
        }
        if let Some((from, to)) = action {
            if from == to {
                let clip = self.project.clips.remove(from);
                self.project
                    .privacy
                    .retain(|region| region.clip_id.as_deref() != Some(&clip.id));
            } else {
                self.project.clips.swap(from, to);
            }
        }
    }
}

fn select(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    value: &mut String,
    options: &[(&str, &str)],
) {
    let current = options
        .iter()
        .find(|(key, _)| *key == value)
        .map_or(value.as_str(), |(_, label)| *label);
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for &(key, label) in options {
                ui.selectable_value(value, key.to_owned(), label);
            }
        });
}

fn open_file(path: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

impl eframe::App for Editor {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.handle_updates(ctx);
        let dropped = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        self.import(ctx, dropped);

        egui::TopBottomPanel::top("title").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("AutoCut Studio");
                ui.separator();
                ui.label("Local video editor");
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Reset project…"))
                    .clicked()
                {
                    self.confirm_reset = true;
                }
            });
        });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.label(&self.status);
            if self.busy {
                ui.add(egui::ProgressBar::new(self.progress).show_percentage());
            }
            ui.collapsing("Application license", |ui| {
                ui.label(include_str!("../LICENSE"));
            });
            if !self.diagnostics.is_empty() {
                ui.collapsing("Encoder and media details", |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(&self.diagnostics).selectable(true));
                        });
                });
            }
        });
        egui::SidePanel::left("settings")
            .default_width(260.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Footage");
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Import videos…"))
                        .clicked()
                        && let Some(files) = rfd::FileDialog::new()
                            .add_filter("Video", project::EXTENSIONS)
                            .pick_files()
                    {
                        self.import(ctx, files);
                    }
                    ui.label("Drop video files anywhere in this window.");
                    let mut remove = None;
                    for file in &self.project.files {
                        ui.horizontal(|ui| {
                            if ui.add_enabled(!self.busy, egui::Button::new("×")).clicked() {
                                remove = Some(file.id.clone());
                            }
                            ui.label(&file.name);
                        });
                        ui.weak(format!(
                            "{} × {} · {:.1}s",
                            file.meta.width, file.meta.height, file.meta.duration
                        ));
                    }
                    if let Some(id) = remove {
                        self.project.files.retain(|file| file.id != id);
                        self.project.clips.retain(|clip| clip.file_id != id);
                    }

                    ui.separator();
                    ui.heading("Editing settings");
                    let styles: Vec<_> = presets()
                        .iter()
                        .map(|p| (p.id.as_str(), p.name.as_str()))
                        .collect();
                    select(ui, "style", &mut self.project.preset, &styles);
                    ui.label(&self.project.style().description);
                    ui.label("Aspect ratio");
                    select(
                        ui,
                        "aspect",
                        &mut self.project.aspect,
                        &[
                            ("9:16", "Portrait 9:16"),
                            ("16:9", "Landscape 16:9"),
                            ("1:1", "Square 1:1"),
                        ],
                    );
                    ui.label("Resolution");
                    select(
                        ui,
                        "resolution",
                        &mut self.project.resolution,
                        &[("1080", "1080p"), ("720", "720p"), ("480", "480p")],
                    );
                    ui.label("Clip order");
                    select(
                        ui,
                        "order",
                        &mut self.project.order,
                        &[
                            ("chronological", "Source order"),
                            ("score", "Highlight score"),
                            ("shortest", "Shortest first"),
                            ("longest", "Longest first"),
                        ],
                    );
                    ui.add(
                        egui::Slider::new(&mut self.project.max_clips, 1..=50)
                            .text("Maximum clips"),
                    );
                    ui.separator();
                    ui.heading("Export encoding");
                    egui::ComboBox::from_id_salt("encoder")
                        .selected_text(self.project.encoding.label())
                        .show_ui(ui, |ui| {
                            for mode in [Encoding::Auto, Encoding::RequireGpu, Encoding::Cpu] {
                                ui.selectable_value(&mut self.project.encoding, mode, mode.label());
                            }
                        });
                    ui.separator();
                    ui.heading("Exports");
                    for export in &self.project.exports {
                        let path = PathBuf::from(&export.file_name);
                        let path = if path.is_absolute() {
                            path
                        } else {
                            self.data.join("exports").join(path)
                        };
                        if let Some(name) = path.file_name()
                            && ui.link(name.to_string_lossy()).clicked()
                        {
                            open_file(&path);
                        }
                        if !export.encoder.is_empty() {
                            ui.weak(&export.encoder);
                        }
                    }
                });
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.busy && !self.project.files.is_empty(),
                        egui::Button::new("Auto Edit"),
                    )
                    .clicked()
                {
                    self.auto_edit(ctx);
                }
                if ui
                    .add_enabled(
                        !self.busy && !self.project.clips.is_empty(),
                        egui::Button::new("Render preview"),
                    )
                    .clicked()
                {
                    self.render(ctx, true);
                }
                if ui
                    .add_enabled(
                        !self.busy && !self.project.clips.is_empty(),
                        egui::Button::new("Export MP4"),
                    )
                    .clicked()
                {
                    self.render(ctx, false);
                }
            });
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let Err(error) = &self.tools {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                }
                self.preview_ui(ui, ctx);
                if !self.project.privacy.is_empty() {
                    ui.collapsing("Redaction regions", |ui| {
                        let mut remove = None;
                        for (i, region) in self.project.privacy.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{}", i + 1));
                                select(
                                    ui,
                                    ("region", i),
                                    &mut region.mode,
                                    &[
                                        ("blur", "Blur"),
                                        ("pixelate", "Pixelate"),
                                        ("box", "Solid box"),
                                    ],
                                );
                                if ui.button("Remove").clicked() {
                                    remove = Some(i);
                                }
                            });
                        }
                        if let Some(i) = remove {
                            self.project.privacy.remove(i);
                        }
                        if ui.button("Clear redactions").clicked() {
                            self.project.privacy.clear();
                        }
                    });
                }
                ui.separator();
                self.timeline_ui(ui);
            });
        });
        if self.confirm_reset {
            egui::Window::new("Reset project").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Clear imported references, timeline edits, redactions, and export history?");
                ui.label("Your video files and exported MP4s stay on disk.");
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() { self.confirm_reset = false; }
                    if ui.button("Reset").clicked() {
                        self.project = Project::default();
                        self.preview = None;
                        self.texture = None;
                        self.diagnostics.clear();
                        self.status = "Project reset.".into();
                        self.confirm_reset = false;
                    }
                });
            });
        }
        self.save();
    }
}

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
        let analysis = tools.analyze(&input, &meta, project.style())?;
        project.files.push(Source {
            id: "sample".into(),
            name: "sample.MTS".into(),
            path: input,
            meta,
            analysis: Some(analysis),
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
        let result = render::render(&tools, &project, &output, false, |_, _| {})?;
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

fn main() -> eframe::Result {
    let data = data_directory();
    if std::env::args_os().any(|arg| arg == "--smoke-test") {
        if let Err(error) = smoke_test(&data) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let _ = fs::create_dir_all(&data);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1250.0, 850.0])
            .with_min_inner_size([860.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "AutoCut Studio",
        options,
        Box::new(move |_| Ok(Box::new(Editor::new(data)))),
    )
}
