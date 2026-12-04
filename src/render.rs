use crate::{
    media::{self, Encoded, Tools},
    project::{Project, TRANSITIONS},
};
use std::{ffi::OsString, fs, path::Path};

const FPS: f64 = 30.0;

pub fn speed(clip: &crate::project::Clip, index: usize, style: &crate::project::Preset) -> f64 {
    if let Some(value) = clip.speed_override {
        return value.clamp(0.5, 2.0);
    }
    if style.speed.enabled {
        style.speed.min
            + (style.speed.max - style.speed.min) * ((index * 13 + 7) % 17) as f64 / 16.0
    } else {
        1.0
    }
}

fn clip_duration(clip: &crate::project::Clip, index: usize, style: &crate::project::Preset) -> f64 {
    ((clip.end - clip.start) / speed(clip, index, style) * FPS)
        .round()
        .max(1.0)
        / FPS
}

fn overlap(clip: &crate::project::Clip, previous: f64, current: f64) -> f64 {
    clip.transition
        .as_ref()
        .filter(|transition| {
            transition.kind != "cut" && TRANSITIONS.contains(&transition.kind.as_str())
        })
        .map_or(0.0, |transition| {
            (transition.duration.clamp(0.0, previous.min(current) / 2.0) * FPS).floor() / FPS
        })
}

fn subtitles(project: &Project) -> String {
    fn time(seconds: f64) -> String {
        let ms = (seconds * 1000.0).round() as u64;
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    }
    let mut cues = Vec::new();
    let mut previous = 0.0;
    let mut end = 0.0;
    for (index, clip) in project.clips.iter().enumerate() {
        let length = clip_duration(clip, index, project.style());
        let start = end - overlap(clip, previous, length);
        end = start + length;
        previous = length;
        let (file_id, offset) = clip
            .audio_reference
            .as_ref()
            .map_or((clip.file_id.as_str(), 0.0), |reference| {
                (reference.file_id.as_str(), reference.offset)
            });
        let Some(file) = project.files.iter().find(|f| f.id == file_id) else {
            continue;
        };
        let source_start = clip.start + offset;
        let source_end = clip.end + offset;
        let speed = speed(clip, index, project.style());
        for cue in &file.transcript {
            let from = cue.start.max(source_start);
            let to = cue.end.min(source_end);
            if to > from {
                cues.push((
                    start + (from - source_start) / speed,
                    (start + (to - source_start) / speed).min(end),
                    &cue.text,
                ));
            }
        }
    }
    cues.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut result = String::new();
    for (index, &(start, end, text)) in cues.iter().enumerate() {
        let end = cues.get(index + 1).map_or(end, |next| end.min(next.0));
        if end - start >= 0.015 {
            use std::fmt::Write;
            let _ = writeln!(
                result,
                "{}\n{} --> {}\n{}\n",
                index + 1,
                time(start),
                time(end),
                text
            );
        }
    }
    result
}

pub fn timeline_starts(clips: &[crate::project::Clip], style: &crate::project::Preset) -> Vec<f64> {
    let mut previous = 0.0;
    let mut end = 0.0;
    clips
        .iter()
        .enumerate()
        .map(|(index, clip)| {
            let current = clip_duration(clip, index, style);
            let start = end - overlap(clip, previous, current);
            end = start + current;
            previous = current;
            start
        })
        .collect()
}

pub fn duration(clips: &[crate::project::Clip], style: &crate::project::Preset) -> f64 {
    let mut previous = 0.0;
    clips.iter().enumerate().fold(0.0, |sum, (index, clip)| {
        let current = clip_duration(clip, index, style);
        let result = sum + current - overlap(clip, previous, current);
        previous = current;
        result
    })
}

pub fn render(
    tools: &Tools,
    project: &Project,
    target: &Path,
    draft: bool,
    update: impl Fn(f32, &str),
) -> Result<Encoded, String> {
    let (_, graph, duration) = plan(project, draft, &[])?;
    let parent = target.parent().ok_or("Choose an output directory")?;
    let task = parent.join(format!(".autocut-{}-{}", std::process::id(), timestamp()));
    fs::create_dir(&task).map_err(|e| e.to_string())?;
    let result = (|| {
        let filter = task.join("graph.txt");
        fs::write(&filter, graph).map_err(|e| e.to_string())?;
        let intermediate = task.join("render.mp4");
        let mut inputs = Vec::new();
        let subs = if project.export_subtitles {
            subtitles(project)
        } else {
            String::new()
        };
        let subtitles_path = task.join("captions.srt");
        if !subs.is_empty() {
            fs::write(&subtitles_path, subs.as_bytes()).map_err(|e| e.to_string())?;
        }
        let decode_mode = if project.encoding == crate::project::Encoding::RequireGpu {
            crate::project::Encoding::Auto
        } else {
            project.encoding
        };
        for decoder in media::decoders(decode_mode) {
            let (mut args, _, _) = plan(project, draft, decoder.args)?;
            let subtitle_index = args.iter().filter(|arg| *arg == "-i").count();
            if !subs.is_empty() {
                args.extend([OsString::from("-i"), subtitles_path.as_os_str().to_owned()]);
            }
            args.extend([
                OsString::from("-filter_complex_script"),
                filter.as_os_str().to_owned(),
            ]);
            args.extend(["-map", "[video]", "-map", "[audio]", "-r", "30"].map(OsString::from));
            if !subs.is_empty() {
                args.extend([
                    "-map".into(),
                    format!("{subtitle_index}:s:0").into(),
                    "-c:s".into(),
                    "mov_text".into(),
                ]);
            }
            inputs.push((decoder, args));
        }
        let mut result = media::encode(
            tools,
            project.encoding,
            &inputs,
            &intermediate,
            duration,
            draft,
            &update,
        )?;
        if project.export_subtitles && subs.is_empty() {
            result
                .diagnostics
                .push("No transcript cues overlap the timeline.".into());
        }
        fs::rename(&intermediate, target).map_err(|e| format!("Could not save export: {e}"))?;
        Ok(result)
    })();
    let _ = fs::remove_dir_all(task);
    result
}

pub fn timestamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn crop_expression(crop: &crate::project::Crop, frames: f64) -> String {
    let count = (frames - 1.0).max(1.0);
    let from = crop.start_x.clamp(0.0, 1.0);
    let to = crop.end_x.clamp(0.0, 1.0);
    let mut keys = vec![(0.0, from), (1.0, to)];
    keys.extend(
        crop.keyframes
            .iter()
            .take(12)
            .filter(|p| p.at > 0.0 && p.at < 1.0)
            .map(|p| (p.at, p.x.clamp(0.0, 1.0))),
    );
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    keys.dedup_by(|a, b| a.0 == b.0);
    let mut expression = format!("{to:.6}");
    for pair in keys.windows(2).rev() {
        let ((begin, x), (end, y)) = (pair[0], pair[1]);
        let at = begin * count;
        let next = end * count;
        let length = next - at;
        let delta = y - x;
        expression =
            format!("if(lt(n,{next:.6}),{x:.6}+({delta:.6})*(n-{at:.6})/{length:.6},{expression})");
    }
    expression
}

fn plan(
    project: &Project,
    draft: bool,
    decode: &[&str],
) -> Result<(Vec<OsString>, String, f64), String> {
    let style = project.style();
    let short = if draft {
        368
    } else {
        project
            .resolution
            .parse::<u32>()
            .unwrap_or(1080)
            .clamp(480, 1080)
    };
    let long = (short as f64 * 16.0 / 9.0 / 2.0).round() as u32 * 2;
    let (width, height) = match project.aspect.as_str() {
        "16:9" => (long, short),
        "1:1" => (short, short),
        _ => (short, long),
    };

    let mut args = vec![
        OsString::from("-filter_complex_threads"),
        OsString::from("2"),
    ];
    let mut source_indices = std::collections::HashMap::new();
    let mut add_input = |source: &crate::project::Source| {
        let next_index = source_indices.len();
        *source_indices.entry(source.id.clone()).or_insert_with(|| {
            args.extend(decode.iter().map(OsString::from));
            args.extend([OsString::from("-i"), source.path.as_os_str().to_owned()]);
            next_index
        })
    };
    let mut chains = Vec::new();
    let mut durations = Vec::new();
    for (i, clip) in project.clips.iter().enumerate() {
        let source = project
            .files
            .iter()
            .find(|f| f.id == clip.file_id)
            .ok_or("A timeline source is missing")?;
        if !source.path.is_file() {
            return Err(format!("Source file missing: {}", source.path.display()));
        }
        let start = clip.start.max(0.0);
        let end = clip.end.min(source.meta.duration);
        if !end.is_finite() || end <= start {
            return Err("A timeline clip has invalid trim points".into());
        }
        let length = end - start;
        let speed = speed(clip, i, style);
        let frames = (length / speed * FPS).round().max(1.0);
        let duration = frames / FPS;
        durations.push(duration);

        let input = add_input(source);
        let deinterlace = if matches!(
            source.meta.field_order.as_deref(),
            Some("tt" | "bb" | "tb" | "bt")
        ) {
            "bwdif=mode=send_frame,"
        } else {
            ""
        };
        let framing = if project.aspect == "9:16"
            && let Some(crop) = &clip.crop
        {
            let position = crop_expression(crop, frames);
            format!(
                "scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height}:x='(iw-ow)*({position})':y='(ih-oh)/2'"
            )
        } else if style.letterbox && !project.export_center_crop {
            let inner = height * 88 / 100 / 2 * 2;
            format!(
                "scale={width}:{inner}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
            )
        } else {
            format!(
                "scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height}"
            )
        };
        let mut video = format!(
            "[{input}:v:0]{deinterlace}trim=start={start:.6}:duration={length:.6},setpts=(PTS-STARTPTS)/{speed:.6},fps=30,tpad=stop_mode=clone:stop_duration=1,trim=end_frame={frames:.0},{framing}"
        );
        if style.zoom.push > 0.0 || style.zoom.punch > 0.0 {
            let push = style.zoom.push;
            let punch = style.zoom.punch;
            let punch_frames = (style.zoom.punch_time * FPS).round().max(1.0);
            video.push_str(&format!(",zoompan=z='1+{push}*on/{frames:.0}+{punch}*min(1,on/{punch_frames:.0})':x='iw/2-iw/zoom/2':y='ih/2-ih/zoom/2':d=1:s={width}x{height}:fps=30"));
        }
        if !style.grade.is_empty() {
            video.push(',');
            video.push_str(&style.grade);
        }
        if style.vignette > 0.0 {
            video.push_str(&format!(
                ",vignette=angle={:.5}",
                std::f64::consts::PI / (4.0 + style.vignette * 8.0)
            ));
        }
        video.push_str(&format!(",setsar=1,format=yuv420p,fps=30[v{i}]"));
        chains.push(video);

        let (audio_source, audio_start) = if let Some(reference) = &clip.audio_reference {
            let master = project
                .files
                .iter()
                .find(|f| f.id == reference.file_id)
                .ok_or("The multicam audio reference is missing")?;
            let at = start + reference.offset;
            if at < -0.001 || at + length > master.meta.duration + 0.001 || !master.path.is_file() {
                return Err("The multicam audio reference does not cover this clip.".into());
            }
            (master, at.max(0.0))
        } else {
            (source, start)
        };
        let input = if audio_source.meta.has_audio {
            let audio_index = add_input(audio_source);
            format!(
                "[{audio_index}:a:0]atrim=start={audio_start:.6}:duration={length:.6},asetpts=PTS-STARTPTS,atempo={speed:.6}"
            )
        } else {
            "anullsrc=r=48000:cl=stereo".into()
        };
        let gain = if style.audio.normalize {
            audio_source
                .analysis
                .as_ref()
                .and_then(|a| a.loudness)
                .map_or(0.0, |l| (-16.0 - l).clamp(-12.0, 12.0))
        } else {
            0.0
        };
        chains.push(format!("{input},aresample=48000,aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo,volume={gain:.2}dB,apad,atrim=duration={duration:.6}[a{i}]"));
    }
    let Some(&first) = durations.first() else {
        return Err("The timeline is empty".into());
    };
    let (mut video, mut audio) = ("v0".to_owned(), "a0".to_owned());
    let mut total = first;
    let mut spans = vec![(0.0, first)];
    for i in 1..durations.len() {
        let transition = project.clips[i].transition.as_ref();
        let kind = transition
            .map(|t| t.kind.as_str())
            .filter(|name| TRANSITIONS.contains(name))
            .unwrap_or("cut");
        let overlap = overlap(&project.clips[i], durations[i - 1], durations[i]);
        if kind == "cut" || overlap < 1.0 / FPS {
            // Concatenate video and audio independently to retain the exact
            // video frame rate for a later transition.
            chains.push(format!("[{video}][v{i}]concat=n=2:v=1:a=0,fps=30[mv{i}]"));
            chains.push(format!("[{audio}][a{i}]concat=n=2:v=0:a=1[ma{i}]"));
            spans.push((total, total + durations[i]));
            total += durations[i];
        } else {
            let offset = total - overlap;
            chains.push(format!("[{video}][v{i}]xfade=transition={kind}:duration={overlap:.6}:offset={offset:.6},fps=30[mv{i}]"));
            chains.push(format!("[{audio}][a{i}]acrossfade=d={overlap:.6}[ma{i}]"));
            total = offset + durations[i];
            spans.push((offset, total));
        }
        video = format!("mv{i}");
        audio = format!("ma{i}");
    }
    for (i, region) in project.privacy.iter().enumerate() {
        let x = (region.x.clamp(0.0, 0.99) * width as f32) as u32 / 2 * 2;
        let y = (region.y.clamp(0.0, 0.99) * height as f32) as u32 / 2 * 2;
        let w = ((region.w * width as f32) as u32).clamp(2, width - x) / 2 * 2;
        let h = ((region.h * height as f32) as u32).clamp(2, height - y) / 2 * 2;
        let span = region
            .clip_id
            .as_ref()
            .and_then(|id| project.clips.iter().position(|c| &c.id == id))
            .map_or((0.0, total), |index| spans[index]);
        let enable = format!("enable='between(t,{:.6},{:.6})'", span.0, span.1);
        let next = format!("pv{i}");
        if region.mode == "box" {
            chains.push(format!(
                "[{video}]drawbox=x={x}:y={y}:w={w}:h={h}:color=black:t=fill:{enable}[{next}]"
            ));
        } else {
            let effect = if region.mode == "pixelate" {
                format!(
                    "scale={}:{},scale={w}:{h}:flags=neighbor",
                    (w / 14).max(2),
                    (h / 14).max(2)
                )
            } else {
                let radius = (w.min(h) / 4).min(12);
                format!("boxblur=luma_radius={radius}:chroma_radius={}", radius / 2)
            };
            chains.push(format!("[{video}]split[base{i}][crop{i}];[crop{i}]crop={w}:{h}:{x}:{y},{effect}[patch{i}];[base{i}][patch{i}]overlay={x}:{y}:{enable}[{next}]"));
        }
        video = next;
    }
    chains.extend([
        format!("[{video}]format=yuv420p[video]"),
        format!("[{audio}]anull[audio]"),
    ]);
    Ok((args, chains.join(";\n"), total))
}
