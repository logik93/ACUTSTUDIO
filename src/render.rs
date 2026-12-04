use crate::{
    media::{self, Encoded, Tools},
    project::{Project, TRANSITIONS},
};
use std::{ffi::OsString, fs, path::Path};

const FPS: f64 = 30.0;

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
        let decode_mode = if project.encoding == crate::project::Encoding::RequireGpu {
            crate::project::Encoding::Auto
        } else {
            project.encoding
        };
        for decoder in media::decoders(decode_mode) {
            let (mut args, _, _) = plan(project, draft, decoder.args)?;
            args.extend([
                OsString::from("-filter_complex_script"),
                filter.as_os_str().to_owned(),
            ]);
            args.extend(["-map", "[video]", "-map", "[audio]", "-r", "30"].map(OsString::from));
            inputs.push((decoder, args));
        }
        let result = media::encode(
            tools,
            project.encoding,
            &inputs,
            &intermediate,
            duration,
            draft,
            &update,
        )?;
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
        let speed = if style.speed.enabled {
            style.speed.min
                + (style.speed.max - style.speed.min) * ((i * 13 + 7) % 17) as f64 / 16.0
        } else {
            1.0
        };
        let frames = (length / speed * FPS).round().max(1.0);
        let duration = frames / FPS;
        durations.push(duration);

        let next_index = source_indices.len();
        let input = *source_indices.entry(&source.id).or_insert_with(|| {
            args.extend(decode.iter().map(OsString::from));
            args.extend([OsString::from("-i"), source.path.as_os_str().to_owned()]);
            next_index
        });
        let deinterlace = if matches!(
            source.meta.field_order.as_deref(),
            Some("tt" | "bb" | "tb" | "bt")
        ) {
            "bwdif=mode=send_frame,"
        } else {
            ""
        };
        let framing = if style.letterbox {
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

        let input = if source.meta.has_audio {
            format!(
                "[{input}:a:0]atrim=start={start:.6}:duration={length:.6},asetpts=PTS-STARTPTS,atempo={speed:.6}"
            )
        } else {
            "anullsrc=r=48000:cl=stereo".into()
        };
        let gain = if style.audio.normalize {
            source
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
        let length = transition
            .map_or(0.0, |t| t.duration)
            .clamp(0.0, durations[i - 1].min(durations[i]) / 2.0);
        let overlap = (length * FPS).floor() / FPS;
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
