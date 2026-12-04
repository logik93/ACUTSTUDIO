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
    pub transcript: Vec<Cue>,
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
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub crop: Option<Crop>,
    #[serde(default)]
    pub audio_reference: Option<AudioReference>,
    #[serde(default)]
    pub speed_override: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crop {
    #[serde(default)]
    pub keyframes: Vec<CropPoint>,
    pub start_x: f64,
    pub end_x: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CropPoint {
    pub at: f64,
    pub x: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioReference {
    pub file_id: String,
    pub offset: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Variant {
    pub target: u32,
    pub clips: Vec<Clip>,
    pub privacy: Vec<Region>,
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
    pub variants: Vec<Variant>,
    pub active_variant: Option<u32>,
    #[serde(skip)]
    pub export_subtitles: bool,
    #[serde(skip)]
    pub export_center_crop: bool,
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
            variants: vec![],
            active_variant: None,
            export_subtitles: false,
            export_center_crop: false,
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
        self.clips = self.candidate_clips(None);
        self.active_variant = None;
        self.privacy.retain(|region| region.clip_id.is_none());
    }

    fn candidate_clips(&self, target: Option<u32>) -> Vec<Clip> {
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
                    let pacing = target.map_or(style.target_clip, |seconds| {
                        style
                            .target_clip
                            .max(seconds as f64 / 35.0)
                            .min(style.max_clip)
                    });
                    let pieces = if duration <= style.max_clip {
                        1
                    } else {
                        (duration / pacing).ceil() as usize
                    };
                    let length = duration / pieces as f64;
                    let samples = pieces.min(200);
                    for sample in 0..samples {
                        let piece = sample * pieces / samples;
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
        if target.is_none() {
            candidates.retain(|entry| {
                let count = selected.entry(&entry.0.id).or_insert(0);
                *count += 1;
                *count <= per_file
            });
            candidates.truncate(budget);
        }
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
        candidates
            .into_iter()
            .take(if target.is_some() { usize::MAX } else { budget })
            .enumerate()
            .map(|(index, (file, start, end, _))| Clip {
                id: format!("clip-{index}"),
                file_id: file.id.clone(),
                start,
                end,
                transition: (index > 0).then(|| style.transition.clone()),
                locked: false,
                crop: None,
                audio_reference: None,
                speed_override: None,
            })
            .collect()
    }

    pub fn build_variants(&mut self) {
        let locked: Vec<_> = self
            .clips
            .iter()
            .filter(|clip| clip.locked)
            .cloned()
            .collect();
        self.variants = [30, 60, 120]
            .into_iter()
            .map(|target| {
                let mut clips = locked.clone();
                for mut candidate in self.candidate_clips(Some(target)) {
                    if clips.len() >= 50
                        || crate::render::duration(&clips, self.style()) >= target as f64 - 0.02
                    {
                        break;
                    }
                    if locked.iter().any(|clip| {
                        clip.file_id == candidate.file_id
                            && clip.start < candidate.end
                            && candidate.start < clip.end
                    }) {
                        continue;
                    }
                    candidate.id = uuid::Uuid::new_v4().to_string();
                    candidate.transition = if clips.is_empty() {
                        None
                    } else {
                        Some(self.style().transition.clone())
                    };
                    clips.push(candidate);
                    if crate::render::duration(&clips, self.style()) > target as f64 {
                        let last = clips.len() - 1;
                        let original_end = clips[last].end;
                        let mut lo = clips[last].start + 0.05;
                        let mut hi = original_end;
                        if lo >= hi {
                            break;
                        }
                        for _ in 0..22 {
                            let mid = (lo + hi) / 2.0;
                            clips[last].end = mid;
                            if crate::render::duration(&clips, self.style()) > target as f64 {
                                hi = mid;
                            } else {
                                lo = mid;
                            }
                        }
                        clips[last].end = lo;
                        break;
                    }
                }
                let privacy = self
                    .privacy
                    .iter()
                    .filter(|region| {
                        region
                            .clip_id
                            .as_ref()
                            .is_none_or(|id| clips.iter().any(|clip| clip.id == *id))
                    })
                    .cloned()
                    .collect();
                Variant {
                    target,
                    clips,
                    privacy,
                }
            })
            .collect();
    }

    pub fn store_active_variant(&mut self) {
        if let Some(variant) = self
            .variants
            .iter_mut()
            .find(|v| Some(v.target) == self.active_variant)
        {
            variant.clips.clone_from(&self.clips);
            variant.privacy.clone_from(&self.privacy);
        }
    }

    pub fn select_variant(&mut self, target: u32) -> bool {
        self.store_active_variant();
        let Some(variant) = self.variants.iter().find(|v| v.target == target) else {
            return false;
        };
        self.clips.clone_from(&variant.clips);
        self.privacy.clone_from(&variant.privacy);
        self.active_variant = Some(target);
        true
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
    fn builds_three_durations_from_long_footage_without_changing_locks() {
        let mut project = Project {
            files: vec![Source {
                id: "long".into(),
                meta: Metadata {
                    duration: 3600.0,
                    ..Default::default()
                },
                analysis: Some(Analysis::default()),
                ..Default::default()
            }],
            ..Default::default()
        };
        project.auto_edit();
        project.clips[0].locked = true;
        let (id, start, end) = (
            project.clips[0].id.clone(),
            project.clips[0].start,
            project.clips[0].end,
        );
        project.privacy = vec![Region {
            clip_id: Some(id.clone()),
            ..Default::default()
        }];
        project.build_variants();
        assert_eq!(project.variants.len(), 3);
        for variant in &project.variants {
            let duration = crate::render::duration(&variant.clips, project.style());
            assert!(
                (duration - variant.target as f64).abs() <= 0.05,
                "{duration}"
            );
            assert!(variant.clips.iter().any(|clip| clip.id == id
                && clip.locked
                && clip.start == start
                && clip.end == end));
            assert_eq!(variant.privacy.len(), 1);
        }
        assert!(project.select_variant(60));
        project.clips[0].locked = false;
        assert!(project.select_variant(30));
        assert!(project.select_variant(60));
        assert!(!project.clips[0].locked);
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
