use crate::{
    media::{Tools, command},
    project::{Clip, Crop, CropPoint, Cue, Metadata},
};
use std::path::Path;

pub fn parse_srt(contents: &str, duration: f64) -> Result<Vec<Cue>, String> {
    fn timestamp(value: &str) -> Option<f64> {
        let mut fields = value.split_whitespace().next()?.split(':');
        let hours: f64 = fields.next()?.parse().ok()?;
        let minutes: f64 = fields.next()?.parse().ok()?;
        let seconds: f64 = fields.next()?.replace(',', ".").parse().ok()?;
        let time = hours * 3600.0 + minutes * 60.0 + seconds;
        (time.is_finite() && time >= 0.0 && fields.next().is_none()).then_some(time)
    }

    let clean = contents
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n");
    let mut cues = Vec::new();
    for block in clean.split("\n\n").filter(|block| !block.trim().is_empty()) {
        let mut lines = block.lines().skip_while(|line| !line.contains("-->"));
        let (start, end) = lines
            .next()
            .and_then(|line| line.split_once("-->"))
            .ok_or("Invalid SRT timing line.")?;
        let start = timestamp(start).ok_or("Invalid SRT start time.")?;
        let end = timestamp(end).ok_or("Invalid SRT end time.")?.min(duration);
        let text = lines.collect::<Vec<_>>().join("\n");
        if end > start && !text.trim().is_empty() {
            if cues.len() >= 5000 || text.len() > 4000 {
                return Err("The SRT exceeds the project limits.".into());
            }
            cues.push(Cue { start, end, text });
        }
    }
    if cues.is_empty() {
        return Err("No subtitle cues overlap the video.".into());
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(cues)
}

pub fn face_crop(tools: &Tools, path: &Path, clip: &Clip, meta: &Metadata) -> Result<Crop, String> {
    let model = rustface::read_model(&include_bytes!("../assets/seeta_fd_frontal_v1.0.bin")[..])
        .map_err(|error| error.to_string())?;
    let mut detector = rustface::create_detector_with_model(model);
    detector.set_min_face_size(20);
    detector.set_score_thresh(2.0);
    let span = clip.end - clip.start;
    let count = (span * 2.0).ceil().clamp(2.0, 12.0) as usize;
    let mut points = Vec::<CropPoint>::new();
    for i in 0..count {
        let fraction = i as f64 / (count - 1) as f64;
        let time = clip.start + (span * fraction).min((span - 0.05).max(0.0));
        let image = image::DynamicImage::ImageRgba8(tools.thumbnail(path, time)?).into_luma8();
        let data = rustface::ImageData::new(image.as_raw(), image.width(), image.height());
        let faces = detector.detect(&data);
        let center = |face: &rustface::FaceInfo| {
            let frame = face.bbox();
            (frame.x() as f64 + frame.width() as f64 / 2.0) / image.width() as f64
        };
        let face = if let Some(previous) = points.last() {
            let crop_width = (image.height() as f64 * 9.0 / 16.0) / image.width() as f64;
            let previous_center = previous.x * (1.0 - crop_width) + crop_width / 2.0;
            faces.iter().min_by(|a, b| {
                (center(a) - previous_center)
                    .abs()
                    .total_cmp(&(center(b) - previous_center).abs())
            })
        } else {
            faces.iter().max_by_key(|face| face.bbox().width())
        };
        if let Some(face) = face {
            let ratio = if image.height() > 0 {
                image.height() as f64 / image.width() as f64
            } else {
                meta.height as f64 / meta.width.max(1) as f64
            };
            let visible = (ratio * 9.0 / 16.0).clamp(0.0, 0.999);
            let x = ((center(face) - visible / 2.0) / (1.0 - visible)).clamp(0.0, 1.0);
            let x = points
                .last()
                .map_or(x, |previous| 0.35 * previous.x + 0.65 * x);
            points.push(CropPoint { at: fraction, x });
        }
    }
    let from = points
        .first()
        .ok_or("No frontal face found. Use manual portrait framing.")?
        .x;
    let to = points.last().expect("non-empty crop points").x;
    Ok(Crop {
        start_x: from,
        end_x: to,
        keyframes: points,
    })
}

const SAMPLE_RATE: usize = 8000;
const HOP: usize = 80;

pub fn camera_offset(tools: &Tools, reference: &Path, camera: &Path) -> Result<f64, String> {
    fn samples(tools: &Tools, path: &Path) -> Result<Vec<f64>, String> {
        let out = command(&tools.ffmpeg)
            .args(["-hide_banner", "-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args([
                "-t",
                "90",
                "-map",
                "0:a:0",
                "-af",
                "highpass=f=180",
                "-ac",
                "1",
                "-ar",
                "8000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .output()
            .map_err(|error| error.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "Could not read camera audio: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(out
            .stdout
            .chunks_exact(2)
            .map(|s| f64::from(i16::from_le_bytes([s[0], s[1]])))
            .collect())
    }

    let a = samples(tools, reference)?;
    let b = samples(tools, camera)?;
    align(&a, &b)
}

fn align(a: &[f64], b: &[f64]) -> Result<f64, String> {
    let envelope = |samples: &[f64]| {
        samples
            .chunks_exact(HOP)
            .map(|w| {
                (w.iter().map(|n| n * n).sum::<f64>() / HOP as f64)
                    .sqrt()
                    .ln_1p()
            })
            .collect::<Vec<_>>()
    };
    let x = envelope(a);
    let y = envelope(b);
    fn correlation(a: &[f64], b: &[f64], lag: isize, minimum: usize, stride: usize) -> f64 {
        let offset_a = (-lag).max(0) as usize;
        let offset_b = lag.max(0) as usize;
        let count = a
            .len()
            .saturating_sub(offset_a)
            .min(b.len().saturating_sub(offset_b));
        if count < minimum {
            return -1.0;
        }
        let mut n = 0.0;
        let (mut aa, mut bb, mut ab, mut sa, mut sb) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for i in (0..count).step_by(stride) {
            let x = a[offset_a + i];
            let y = b[offset_b + i];
            n += 1.0;
            aa += x * x;
            bb += y * y;
            ab += x * y;
            sa += x;
            sb += y;
        }
        let denominator = ((aa - sa * sa / n).max(0.0) * (bb - sb * sb / n).max(0.0)).sqrt();
        if denominator < 1e-8 {
            return -1.0;
        }
        (ab - sa * sb / n) / denominator
    }
    let mut ranked: Vec<_> = (-3000..=3000)
        .map(|lag| (correlation(&x, &y, lag, 250, 2), lag))
        .collect();
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let (peak, coarse) = ranked[0];
    let other = ranked
        .iter()
        .find(|(_, lag)| (lag - coarse).abs() > 10)
        .map_or(-1.0, |(value, _)| *value);
    if peak < 0.55 || peak - other < 0.025 {
        return Err("Camera audio did not have a unique match within ±30 seconds.".into());
    }
    let center = coarse * HOP as isize;
    let (quality, fine) = ((center - 100)..=(center + 100))
        .map(|lag| (correlation(a, b, lag, SAMPLE_RATE * 2, 16), lag))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .expect("search window");
    Ok(if quality > 0.35 { fine } else { center } as f64 / SAMPLE_RATE as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_srt_with_bom_and_windows_line_endings() {
        let cues = parse_srt(
            "\u{feff}1\r\n00:00:01,000 --> 00:00:04,000\r\nHello\r\n",
            3.0,
        )
        .unwrap();
        assert_eq!(
            (cues[0].start, cues[0].end, cues[0].text.as_str()),
            (1.0, 3.0, "Hello")
        );
    }
    #[test]
    fn synchronizes_later_camera_and_rejects_silence() {
        let mut seed = 41_u32;
        let audio: Vec<_> = (0..SAMPLE_RATE * 5)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                f64::from((seed >> 16) as i32 - 32768) * ((i / HOP * 7919 % 331) as f64)
            })
            .collect();
        let mut camera = vec![0.0; SAMPLE_RATE / 4];
        camera.extend_from_slice(&audio);
        assert!((align(&audio, &camera).unwrap() - 0.25).abs() < 0.011);
        assert!(align(&[0.0; 32000], &[0.0; 32000]).is_err());
    }
}

pub fn transcribe(
    tools: &Tools,
    source: &Path,
    work: &Path,
    duration: f64,
) -> Result<Vec<Cue>, String> {
    let binary = std::env::var_os("AUTOCUT_WHISPER").ok_or("Configure AUTOCUT_WHISPER and AUTOCUT_WHISPER_MODEL for offline speech recognition, or import an SRT file.")?;
    let model = std::env::var_os("AUTOCUT_WHISPER_MODEL")
        .ok_or("Set AUTOCUT_WHISPER_MODEL to a local Whisper model.")?;
    std::fs::create_dir(work).map_err(|error| error.to_string())?;
    let result = (|| {
        let wave = work.join("speech.wav");
        let output = work.join("transcript");
        let ffmpeg = command(&tools.ffmpeg)
            .args(["-hide_banner", "-nostdin", "-v", "error", "-i"])
            .arg(source)
            .args([
                "-map",
                "0:a:0",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&wave)
            .output()
            .map_err(|error| error.to_string())?;
        if !ffmpeg.status.success() {
            return Err(String::from_utf8_lossy(&ffmpeg.stderr).into_owned());
        }
        let result = command(binary)
            .arg("-m")
            .arg(model)
            .arg("-f")
            .arg(&wave)
            .args(["-l", "auto", "-osrt", "-of"])
            .arg(&output)
            .output()
            .map_err(|error| error.to_string())?;
        if !result.status.success() {
            return Err(String::from_utf8_lossy(&result.stderr)
                .chars()
                .take(2400)
                .collect());
        }
        let contents = std::fs::read_to_string(output.with_extension("srt"))
            .map_err(|error| error.to_string())?;
        parse_srt(&contents, duration)
    })();
    let _ = std::fs::remove_dir_all(work);
    result
}
