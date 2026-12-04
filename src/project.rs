use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const EXTENSIONS: &[&str] = &[
    "mp4", "mov", "m4v", "webm", "mkv", "avi", "mts", "m2ts", "m2t", "ts", "mpg", "mpeg", "m2v",
    "wmv", "asf", "flv", "3gp", "3g2", "ogv", "vob", "mxf",
];
pub const TRANSITIONS: &[&str] = &[
    "cut",
    "fade",
    "wipeleft",
    "wiperight",
    "slideup",
    "slidedown",
    "zoomin",
    "circleopen",
    "fadeblack",
    "dissolve",
];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Metadata {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub field_order: Option<String>,
    pub has_audio: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Source {
    pub analysis_error: String,
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub meta: Metadata,
    pub analysis: Option<Analysis>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Analysis {
    pub preset: String,
    pub encoding: Option<Encoding>,
    pub decoder: String,
    pub decoder_details: Vec<String>,
    pub scenes: Vec<Scene>,
    pub silences: Vec<Silence>,
    pub loudness: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Scene {
    pub time: f64,
    pub score: f64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Silence {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub file_id: String,
    pub start: f64,
    pub end: f64,
    pub transition: Option<Transition>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Transition {
    #[serde(rename = "type")]
    pub kind: String,
    pub duration: f64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Region {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub mode: String,
    pub clip_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Export {
    pub size: u64,
    pub duration: f64,
    pub preset: String,
    pub aspect: String,
    pub draft: bool,
    pub file_name: String,
    pub encoder: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Auto,
    RequireGpu,
    Cpu,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Project {
    pub preset: String,
    pub aspect: String,
    pub resolution: String,
    pub order: String,
    pub max_clips: usize,
    pub encoding: Encoding,
    pub files: Vec<Source>,
    pub clips: Vec<Clip>,
    pub privacy: Vec<Region>,
    pub exports: Vec<Export>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            preset: "dramatic".into(),
            aspect: "9:16".into(),
            resolution: "1080".into(),
            order: "chronological".into(),
            max_clips: 12,
            encoding: Encoding::Auto,
            files: vec![],
            clips: vec![],
            privacy: vec![],
            exports: vec![],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub emoji: String,
    pub name: String,
    pub description: String,
    pub min_clip: f64,
    pub max_clip: f64,
    pub target_clip: f64,
    pub transition: Transition,
    pub grade: String,
    pub vignette: f64,
    pub letterbox: bool,
    pub zoom: Zoom,
    pub silence: SilenceOptions,
    pub speed: Speed,
    pub audio: Audio,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Zoom {
    pub push: f64,
    pub punch: f64,
    pub punch_time: f64,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SilenceOptions {
    pub enabled: bool,
    pub threshold: f64,
    pub min_silence: f64,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Speed {
    pub enabled: bool,
    pub min: f64,
    pub max: f64,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Audio {
    pub normalize: bool,
}

pub fn presets() -> &'static [Preset] {
    static PRESETS: std::sync::LazyLock<Vec<Preset>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("presets.json")).expect("bundled editing presets")
    });
    &PRESETS
}

impl Project {
    pub fn style(&self) -> &'static Preset {
        presets()
            .iter()
            .find(|p| p.id == self.preset)
            .unwrap_or(&presets()[0])
    }

    pub fn auto_edit(&mut self) {
        let style = self.style();
        let mut candidates = Vec::new();
        for file in &self.files {
            let Some(analysis) = &file.analysis else {
                continue;
            };
            let mut boundaries = vec![0.0];
            boundaries.extend(
                analysis.scenes.iter().filter_map(|s| {
                    (s.time > 0.0 && s.time < file.meta.duration).then_some(s.time)
                }),
            );
            boundaries.push(file.meta.duration);
            boundaries.sort_by(f64::total_cmp);

            for pair in boundaries.windows(2) {
                let mut ranges = vec![(pair[0], pair[1])];
                if style.silence.enabled {
                    for silence in &analysis.silences {
                        ranges = ranges
                            .into_iter()
                            .flat_map(|(start, end)| {
                                if silence.end <= start || silence.start >= end {
                                    [Some((start, end)), None]
                                } else {
                                    [
                                        (silence.start > start).then_some((start, silence.start)),
                                        (silence.end < end).then_some((silence.end, end)),
                                    ]
                                }
                            })
                            .flatten()
                            .collect();
                    }
                }
                for (start, end) in ranges {
                    let duration = end - start;
                    if duration < style.min_clip {
                        continue;
                    }
                    let pieces = if duration <= style.max_clip {
                        1
                    } else {
                        (duration / style.target_clip).ceil() as usize
                    };
                    let length = duration / pieces as f64;
                    for piece in 0..pieces.min(200) {
                        let from = start + length * piece as f64;
                        candidates.push((
                            file,
                            from,
                            from + length,
                            analysis
                                .scenes
                                .iter()
                                .filter(|s| s.time >= from && s.time <= from + length)
                                .map(|s| s.score)
                                .sum::<f64>()
                                + length / style.max_clip,
                        ));
                    }
                }
            }
            if !candidates.iter().any(|(source, ..)| source.id == file.id)
                && file.meta.duration > 0.0
            {
                candidates.push((file, 0.0, file.meta.duration.min(style.target_clip), 0.0));
            }
        }
        let budget = self.max_clips.clamp(1, 50);
        let source_count = candidates
            .iter()
            .map(|entry| &entry.0.id)
            .collect::<std::collections::HashSet<_>>()
            .len()
            .max(1);
        let per_file = budget.div_ceil(source_count);
        candidates.sort_by(|a, b| b.3.total_cmp(&a.3));
        let mut selected = std::collections::HashMap::new();
        candidates.retain(|entry| {
            let count = selected.entry(&entry.0.id).or_insert(0);
            *count += 1;
            *count <= per_file
        });
        candidates.truncate(budget);
        match self.order.as_str() {
            "score" => candidates.sort_by(|a, b| b.3.total_cmp(&a.3)),
            "shortest" => candidates.sort_by(|a, b| (a.2 - a.1).total_cmp(&(b.2 - b.1))),
            "longest" => candidates.sort_by(|a, b| (b.2 - b.1).total_cmp(&(a.2 - a.1))),
            _ => {
                let order: std::collections::HashMap<_, _> = self
                    .files
                    .iter()
                    .enumerate()
                    .map(|(index, source)| (&source.id, index))
                    .collect();
                candidates.sort_by(|a, b| {
                    order[&a.0.id]
                        .cmp(&order[&b.0.id])
                        .then(a.1.total_cmp(&b.1))
                });
            }
        }
        self.clips = candidates
            .into_iter()
            .take(self.max_clips.clamp(1, 50))
            .enumerate()
            .map(|(index, (file, start, end, _))| Clip {
                id: format!("clip-{index}"),
                file_id: file.id.clone(),
                start,
                end,
                transition: (index > 0).then(|| style.transition.clone()),
            })
            .collect();
        self.privacy.retain(|region| region.clip_id.is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_edit_shares_the_clip_budget_and_respects_import_order() {
        let mut project = Project {
            max_clips: 4,
            files: ["first", "second"]
                .into_iter()
                .map(|id| Source {
                    id: id.into(),
                    meta: Metadata {
                        duration: 35.0,
                        ..Metadata::default()
                    },
                    analysis: Some(Analysis::default()),
                    ..Source::default()
                })
                .collect(),
            ..Project::default()
        };
        project.auto_edit();
        let ids: Vec<_> = project
            .clips
            .iter()
            .map(|clip| clip.file_id.as_str())
            .collect();
        assert_eq!(ids, ["first", "first", "second", "second"]);
        assert!(project.clips[0].transition.is_none());
        assert!(
            project.clips[1..]
                .iter()
                .all(|clip| clip.transition.is_some())
        );
    }

    #[test]
    fn keeps_older_projects_without_an_encoder_preference() {
        let project: Project = serde_json::from_str(
            r#"{
            "files":[{"id":"f","path":"old.mp4","meta":{"duration":2,"hasAudio":true}}],
            "clips":[{"id":"c","fileId":"f","start":0,"end":2,"transition":null}]
        }"#,
        )
        .unwrap();
        assert_eq!(project.encoding, Encoding::Auto);
        assert!(project.files[0].meta.has_audio);
        assert_eq!(project.clips[0].file_id, "f");
    }
}
