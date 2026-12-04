use crate::project::{Analysis, Encoding, Metadata, Preset, Scene, Silence};
use serde_json::Value;
use std::{
    ffi::{OsStr, OsString},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

#[derive(Clone)]
pub struct Tools {
    pub version: String,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(program);
        command.creation_flags(0x0800_0000);
        command
    }
    #[cfg(not(windows))]
    Command::new(program)
}

impl Tools {
    pub fn load(data: &Path) -> Result<Self, String> {
        #[cfg(all(windows, feature = "portable"))]
        let (ffmpeg, ffprobe) = extract_tools(data)?;
        #[cfg(not(all(windows, feature = "portable")))]
        let (ffmpeg, ffprobe) = {
            let _ = data;
            let name = |key, exe| {
                std::env::var_os(key)
                    .unwrap_or_else(|| OsString::from(exe))
                    .into()
            };
            (
                name("AUTOCUT_FFMPEG", "ffmpeg"),
                name("AUTOCUT_FFPROBE", "ffprobe"),
            )
        };
        let details = output(command(&ffmpeg).arg("-version"))?;
        output(command(&ffprobe).arg("-version"))?;
        let version = String::from_utf8_lossy(&details.stdout)
            .split_whitespace()
            .nth(2)
            .unwrap_or("ready")
            .to_owned();
        Ok(Self {
            ffmpeg,
            ffprobe,
            version,
        })
    }

    pub fn probe(&self, path: &Path) -> Result<Metadata, String> {
        let out = output(
            command(&self.ffprobe)
                .args([
                    "-v",
                    "error",
                    "-show_format",
                    "-show_streams",
                    "-of",
                    "json",
                ])
                .arg(path),
        )?;
        let info: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        let streams = info["streams"].as_array().ok_or("No media streams found")?;
        let video = streams
            .iter()
            .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
            .ok_or("No playable video stream found")?;
        let duration = info["format"]["duration"]
            .as_str()
            .or(video["duration"].as_str())
            .and_then(|d| d.parse::<f64>().ok())
            .filter(|d| d.is_finite() && *d > 0.0)
            .ok_or("Could not determine the video duration")?;
        Ok(Metadata {
            duration,
            width: video["width"].as_u64().unwrap_or_default() as u32,
            height: video["height"].as_u64().unwrap_or_default() as u32,
            field_order: video["field_order"].as_str().map(str::to_owned),
            has_audio: streams.iter().any(|s| s["codec_type"] == "audio"),
        })
    }

    pub fn analyze(
        &self,
        path: &Path,
        meta: &Metadata,
        preset: &Preset,
        mode: Encoding,
    ) -> Result<Analysis, String> {
        let mut analysis = Analysis {
            preset: preset.id.clone(),
            encoding: Some(mode),
            ..Analysis::default()
        };
        let mut video = None;
        for decoder in decoders(mode) {
            let mut process = command(&self.ffmpeg);
            process.args(["-hide_banner", "-nostdin", "-v", "error", "-xerror"]);
            process.args(decoder.args);
            process.args(["-i"]).arg(path).args([
                "-an",
                "-vf",
                "select='gt(scene,0.35)',metadata=print:file=-",
                "-f",
                "null",
                "-",
            ]);
            match output(&mut process) {
                Ok(result) => {
                    analysis.decoder = decoder.label.into();
                    video = Some(result);
                    break;
                }
                Err(error) => analysis
                    .decoder_details
                    .push(format!("{}: {error}", decoder.label)),
            }
        }
        let video = video.ok_or_else(|| analysis.decoder_details.join("\n\n"))?;
        let mut time = 0.0;
        for line in String::from_utf8_lossy(&video.stdout).lines() {
            if let Some(value) = number_after(line, "pts_time:") {
                time = value;
            }
            if let Some(score) = number_after(line, "lavfi.scene_score=") {
                analysis.scenes.push(Scene { time, score });
            }
        }
        if meta.has_audio {
            let audio_filter = format!(
                "silencedetect=n={}dB:d={},ebur128",
                preset.silence.threshold, preset.silence.min_silence
            );
            let audio = output(
                command(&self.ffmpeg)
                    .args(["-hide_banner", "-nostdin", "-i"])
                    .arg(path)
                    .args(["-vn", "-af", &audio_filter, "-f", "null", "-"]),
            )?;
            let log = String::from_utf8_lossy(&audio.stderr);
            let mut start = None;
            for line in log.lines() {
                if let Some(value) = number_after(line, "silence_start:") {
                    start = Some(value.max(0.0));
                }
                if let Some(end) = number_after(line, "silence_end:") {
                    analysis.silences.push(Silence {
                        start: start.take().unwrap_or(0.0),
                        end,
                    });
                }
            }
            if let Some(start) = start {
                analysis.silences.push(Silence {
                    start,
                    end: meta.duration,
                });
            }
            analysis.loudness = log
                .lines()
                .rev()
                .find_map(|line| number_after(line.trim_start(), "I:"))
                .filter(|value| *value > -70.0);
        }
        Ok(analysis)
    }

    pub fn thumbnail(&self, path: &Path, at: f64) -> Result<image::RgbaImage, String> {
        let out = output(
            command(&self.ffmpeg)
                .args([
                    "-hide_banner",
                    "-nostdin",
                    "-v",
                    "error",
                    "-ss",
                    &format!("{at:.3}"),
                    "-i",
                ])
                .arg(path)
                .args([
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=640:640:force_original_aspect_ratio=decrease",
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "png",
                    "pipe:1",
                ]),
        )?;
        image::load_from_memory(&out.stdout)
            .map(|image| image.to_rgba8())
            .map_err(|e| e.to_string())
    }
}

fn number_after(line: &str, marker: &str) -> Option<f64> {
    line.split_once(marker)?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn output(command: &mut Command) -> Result<Output, String> {
    let result = command.output().map_err(|e| {
        format!(
            "Could not run {}: {e}",
            command.get_program().to_string_lossy()
        )
    })?;
    if result.status.success() {
        Ok(result)
    } else {
        Err(error_text(&result.stderr, result.status.to_string()))
    }
}

fn error_text(log: &[u8], default: String) -> String {
    let text = String::from_utf8_lossy(log);
    if text.trim().is_empty() {
        default
    } else {
        text.trim().chars().take(2400).collect()
    }
}

#[derive(Clone, Copy)]
pub struct Decoder {
    pub label: &'static str,
    pub args: &'static [&'static str],
}
const CUDA: Decoder = Decoder {
    label: "NVIDIA NVDEC",
    args: &["-hwaccel", "cuda"],
};
const DXVA: Decoder = Decoder {
    label: "Direct3D 11",
    args: &["-hwaccel", "d3d11va"],
};
const SOFTWARE: Decoder = Decoder {
    label: "CPU",
    args: &[],
};

pub fn decoders(mode: Encoding) -> Vec<Decoder> {
    let mut list = Vec::new();
    if mode != Encoding::Cpu {
        list.push(CUDA);
        if cfg!(windows) {
            list.push(DXVA);
        }
    }
    if mode != Encoding::RequireGpu {
        list.push(SOFTWARE);
    }
    list
}

#[derive(Clone, Copy)]
pub struct Encoder {
    pub codec: &'static str,
    pub label: &'static str,
}

const NVIDIA: Encoder = Encoder {
    codec: "h264_nvenc",
    label: "NVIDIA NVENC",
};
const AMD: Encoder = Encoder {
    codec: "h264_amf",
    label: "AMD AMF",
};
const INTEL: Encoder = Encoder {
    codec: "h264_qsv",
    label: "Intel Quick Sync",
};
const MEDIA_FOUNDATION: Encoder = Encoder {
    codec: "h264_mf",
    label: "Windows Media Foundation (hardware)",
};
const CPU: Encoder = Encoder {
    codec: "libx264",
    label: "CPU (libx264)",
};

impl Encoder {
    fn args(self, draft: bool) -> Vec<&'static str> {
        let quality = if draft { "27" } else { "20" };
        let mut args = vec!["-c:v", self.codec];
        args.extend(match self.codec {
            "h264_nvenc" => vec![
                "-preset", "p4", "-rc", "constqp", "-qp", quality, "-pix_fmt", "yuv420p",
            ],
            "h264_amf" => vec![
                "-quality", "balanced", "-rc", "cqp", "-qp_i", quality, "-qp_p", quality,
                "-pix_fmt", "nv12",
            ],
            "h264_qsv" => vec!["-global_quality", quality, "-pix_fmt", "nv12"],
            "h264_mf" => vec!["-hw_encoding", "1", "-pix_fmt", "nv12", "-b:v", "14M"],
            _ => vec![
                "-preset",
                if draft { "veryfast" } else { "medium" },
                "-crf",
                quality,
                "-pix_fmt",
                "yuv420p",
            ],
        });
        args
    }
}

pub struct Encoded {
    pub decoder: &'static str,
    pub encoder: &'static str,
    pub diagnostics: Vec<String>,
}

pub fn encode(
    tools: &Tools,
    mode: Encoding,
    inputs: &[(Decoder, Vec<OsString>)],
    target: &Path,
    duration: f64,
    draft: bool,
    update: &impl Fn(f32, &str),
) -> Result<Encoded, String> {
    let mut diagnostics = Vec::new();
    let encoders: &[Encoder] = match mode {
        Encoding::Auto => &[NVIDIA, AMD, INTEL, MEDIA_FOUNDATION, CPU],
        Encoding::RequireGpu => &[NVIDIA, AMD, INTEL, MEDIA_FOUNDATION],
        Encoding::Cpu => &[CPU],
    };
    let supported = output(command(&tools.ffmpeg).args(["-hide_banner", "-encoders"]))
        .map(|result| String::from_utf8_lossy(&result.stdout).into_owned())
        .unwrap_or_default();
    for &encoder in encoders {
        if !supported.is_empty()
            && !supported
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some(encoder.codec))
        {
            diagnostics.push(format!(
                "{}: not included in this FFmpeg build.",
                encoder.label
            ));
            continue;
        }
        for (decoder, args) in inputs {
            let label = format!("{} · {} decode", encoder.label, decoder.label);
            update(0.0, &label);
            match encode_once(
                tools,
                args,
                target,
                encoder,
                duration,
                draft,
                &|ratio, _| update(ratio, &label),
            ) {
                Ok(()) => {
                    return Ok(Encoded {
                        encoder: encoder.label,
                        decoder: decoder.label,
                        diagnostics,
                    });
                }
                Err(error) => {
                    diagnostics.push(format!("{label}: {error}"));
                    let _ = std::fs::remove_file(target);
                }
            }
        }
    }
    Err(diagnostics.join("\n\n"))
}

fn encode_once(
    tools: &Tools,
    args: &[OsString],
    target: &Path,
    encoder: Encoder,
    duration: f64,
    draft: bool,
    update: &impl Fn(f32, &str),
) -> Result<(), String> {
    let mut child = command(&tools.ffmpeg)
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-xerror",
            "-y",
        ])
        .args(args)
        .args(encoder.args(draft))
        .args([
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
            "-t",
        ])
        .arg(format!("{duration:.6}"))
        .arg(target)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stderr = child.stderr.take().expect("piped stderr");
    let log = std::thread::spawn(move || {
        let mut contents = Vec::new();
        let _ = stderr.read_to_end(&mut contents);
        contents
    });
    let stdout = child.stdout.take().expect("piped stdout");
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(microseconds) = number_after(&line, "out_time_us=") {
            update(
                (microseconds / 1_000_000.0 / duration).clamp(0.0, 0.99) as f32,
                encoder.label,
            );
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let log = log.join().unwrap_or_default();
    if status.success() {
        tools.probe(target)?;
        Ok(())
    } else {
        Err(error_text(&log, status.to_string()))
    }
}

#[cfg(all(windows, feature = "portable"))]
fn extract_tools(data: &Path) -> Result<(PathBuf, PathBuf), String> {
    use std::{
        fs,
        io::{self, Cursor},
    };
    let dir = data.join("tools").join("ffmpeg-7.1.1");
    let bin = dir.join("ffmpeg.exe");
    let probe = dir.join("ffprobe.exe");
    if bin.is_file() && probe.is_file() {
        return Ok((bin, probe));
    }
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let mut archive = zip::ZipArchive::new(Cursor::new(include_bytes!(env!("AUTOCUT_TOOLS_ZIP"))))
        .map_err(|err| err.to_string())?;
    for name in ["LICENSE", "README.txt", "ffmpeg.exe", "ffprobe.exe"] {
        let mut entry = archive.by_name(name).map_err(|err| err.to_string())?;
        let temp = dir.join(format!("{name}.{}.tmp", std::process::id()));
        let mut file = fs::File::create(&temp).map_err(|err| err.to_string())?;
        io::copy(&mut entry, &mut file).map_err(|err| err.to_string())?;
        drop(file);
        fs::rename(&temp, dir.join(name)).map_err(|err| err.to_string())?;
    }
    Ok((bin, probe))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoder_modes_control_whether_software_fallback_is_allowed() {
        assert!(
            !decoders(Encoding::RequireGpu)
                .iter()
                .any(|d| d.args.is_empty())
        );
        assert!(decoders(Encoding::Auto).last().unwrap().args.is_empty());
        assert_eq!(decoders(Encoding::Cpu).len(), 1);
        assert!(decoders(Encoding::Cpu)[0].args.is_empty());
    }
}
