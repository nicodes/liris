use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::TimelineClock;
use crate::{
    Change, Document, ProjectError, ProjectFile, TimelineMarker, TimelineMarkerEdit,
    TimelineMarkerKind, raster::decode_rgba,
};

pub const MAX_SCENE_CUTS: usize = 128;
const CELLS_PER_EDGE: usize = 16;

fn sensitivity() -> u8 {
    50
}

fn minimum_shot() -> u32 {
    6
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneDetectionOptions {
    pub layer: String,
    #[serde(default = "sensitivity")]
    pub sensitivity: u8,
    #[serde(default = "minimum_shot")]
    pub min_shot_frames: u32,
    pub from: Option<u32>,
    pub through: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SceneOutput {
    Split,
    Markers,
    SplitAndMarkers,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneDetectionEdit {
    pub options: SceneDetectionOptions,
    pub cuts: Vec<u32>,
    pub output: SceneOutput,
}

#[derive(Debug, Serialize)]
pub struct SceneDetectionPlan {
    pub layer: String,
    pub clock: TimelineClock,
    pub from: u32,
    pub through: u32,
    pub frames_checked: u32,
    pub sensitivity: u8,
    pub min_shot_frames: u32,
    pub score_threshold: f64,
    pub cuts: Vec<SceneCut>,
    pub segments: Vec<SceneSegment>,
    pub split_error: Option<String>,
}

/// The first frame after the change, with embedded originals on either side.
#[derive(Debug, Serialize)]
pub struct SceneCut {
    pub frame: u32,
    pub source_frame: usize,
    pub score: f64,
    pub before_asset: String,
    pub after_asset: String,
    pub split_id: String,
    pub marker_id: String,
    pub split_error: Option<String>,
}

/// The half-open timeline and source spans of a shot if all cuts are selected.
#[derive(Debug, Serialize)]
pub struct SceneSegment {
    pub timeline_start: u32,
    pub timeline_end: u32,
    pub source_start: usize,
    pub source_end: usize,
}

impl ProjectFile {
    pub fn preview_scene_detection(
        &self,
        revision: u64,
        options: &SceneDetectionOptions,
    ) -> Result<SceneDetectionPlan, ProjectError> {
        let snapshot = self.read()?;
        if revision != snapshot.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .scene_detection_plan(options)
            .map_err(ProjectError::InvalidEdit)
    }
}

// Average premultiplied encoded RGB in fixed cells, so a narrow moving feature
// contributes in proportion to its area and hidden RGB cannot produce a cut.
fn fingerprint(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let (width, height, rgba) = decode_rgba(bytes, true)?;
    let (width, height) = (width as usize, height as usize);
    let (columns, rows) = (width.min(CELLS_PER_EDGE), height.min(CELLS_PER_EDGE));
    let mut result = Vec::with_capacity(columns * rows * 3);
    for row in 0..rows {
        let (top, bottom) = (row * height / rows, (row + 1) * height / rows);
        for column in 0..columns {
            let (left, right) = (column * width / columns, (column + 1) * width / columns);
            let mut sum = [0_u64; 3];
            for y in top..bottom {
                let start = (y * width + left) * 4;
                let end = (y * width + right) * 4;
                for pixel in rgba[start..end].chunks_exact(4) {
                    let alpha = u64::from(pixel[3]);
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u64::from(pixel[channel]) * alpha;
                    }
                }
            }
            let scale = ((bottom - top) * (right - left)) as u64 * 255;
            result.extend(sum.map(|total| ((total + scale / 2) / scale) as u8));
        }
    }
    Ok(result)
}

fn reserve_id(ids: &mut BTreeSet<String>, stem: String) -> String {
    if ids.insert(stem.clone()) {
        return stem;
    }
    for suffix in 2.. {
        let name = format!("{stem}-{suffix}");
        if ids.insert(name.clone()) {
            return name;
        }
    }
    unreachable!()
}

impl Document {
    fn scene_detection_plan(
        &self,
        options: &SceneDetectionOptions,
    ) -> Result<SceneDetectionPlan, String> {
        let clock = self
            .timeline_clock()
            .ok_or("Scene detection requires a video timeline")?;
        let layer_id = self.resolve_selection(&options.layer)?;
        self.require_root_layer(layer_id, "analyze scene cuts in")?;
        let index = self.layer_index(layer_id)?;
        let layer = &self.layers[index];
        let span = layer
            .span
            .ok_or("Scene detection requires a timed footage layer")?;
        let sequence = layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .ok_or("Scene detection requires embedded MOV or image-sequence footage")?;
        if sequence.frame_hold.is_some() {
            return Err("Disable the frame hold before detecting source cuts".into());
        }
        if sequence.retime.is_some() || self.multicam.is_some() {
            return Err("Scene detection currently requires ordinary forward footage at its original playback rate".into());
        }
        if options.sensitivity > 100
            || !(1..=crate::SEQUENCE_MAX_FRAMES as u32).contains(&options.min_shot_frames)
        {
            return Err("Sensitivity must be 0–100 and minimum shot length 1–1024 frames".into());
        }
        let from = options.from.unwrap_or(span.start);
        let through = options.through.unwrap_or(span.end - 1);
        if from < span.start || from >= through || through >= span.end {
            return Err(format!(
                "Choose at least two consecutive frames inside clip frames {}–{}",
                span.start,
                span.end - 1
            ));
        }
        let threshold = 200 - u32::from(options.sensitivity);
        let mut layer_ids: BTreeSet<_> = self
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        self.collect_scene_audio_ids(&mut layer_ids);
        let mut marker_ids = self
            .timeline_markers
            .iter()
            .map(|marker| marker.id.clone())
            .collect();
        let split_error = layer.require_unlocked().err()
            .or_else(|| self.expressions.contains_key(layer_id).then(||
                "Remove the clip's expressions or choose timeline markers instead.".into()))
            .or_else(|| self.motion_scene.is_some().then(||
                "Splitting clips inside a camera scene is unsupported. You can add timeline markers.".into()));
        let mut cuts = Vec::new();
        let first = sequence
            .index_at(from)
            .ok_or("Scene source coverage is incomplete")?;
        let limit = sequence
            .index_at(through)
            .ok_or("Scene source coverage is incomplete")?;
        let mut fingerprints = BTreeMap::new();
        let mut last_cut = from;
        for source_frame in first..=limit {
            let asset = &sequence.frames[source_frame];
            if !fingerprints.contains_key(asset) {
                let bytes = self
                    .asset_png(asset)
                    .ok_or("Scene source image is missing")?;
                fingerprints.insert(asset, fingerprint(bytes)?);
            }
            if source_frame == first {
                continue;
            }
            let frame = from + (source_frame - first) as u32;
            let prior = &sequence.frames[source_frame - 1];
            if asset == prior || frame - last_cut < options.min_shot_frames {
                continue;
            }
            let before = &fingerprints[prior];
            let after = &fingerprints[asset];
            let difference: u32 = before
                .iter()
                .zip(after)
                .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                .sum();
            let maximum = 255 * before.len() as u32;
            if difference * 1000 < threshold * maximum {
                continue;
            }
            if cuts.len() == MAX_SCENE_CUTS {
                return Err(
                    "More than 128 scene cuts found. Shorten the frame range or lower sensitivity."
                        .into(),
                );
            }
            cuts.push(SceneCut {
                frame,
                source_frame,
                score: f64::from(difference) / f64::from(maximum),
                before_asset: prior.clone(),
                after_asset: asset.clone(),
                split_id: reserve_id(&mut layer_ids, format!("scene-cut-{frame}")),
                marker_id: reserve_id(&mut marker_ids, format!("scene-edit-{frame}")),
                split_error: self.check_scene_audio_split(index, frame).err(),
            });
            last_cut = frame;
        }
        let mut segments = Vec::with_capacity(cuts.len() + 1);
        let mut start = span.start;
        let mut source_start = sequence
            .index_at(span.start)
            .ok_or("Scene source coverage is incomplete")?;
        let source_end = source_start + (span.end - span.start) as usize;
        for (end, source_end) in cuts
            .iter()
            .map(|cut| (cut.frame, cut.source_frame))
            .chain(std::iter::once((span.end, source_end)))
        {
            segments.push(SceneSegment {
                timeline_start: start,
                timeline_end: end,
                source_start,
                source_end,
            });
            start = end;
            source_start = source_end;
        }
        Ok(SceneDetectionPlan {
            layer: layer_id.to_owned(),
            clock,
            from,
            through,
            frames_checked: through - from + 1,
            sensitivity: options.sensitivity,
            min_shot_frames: options.min_shot_frames,
            score_threshold: f64::from(threshold) / 1000.0,
            cuts,
            segments,
            split_error,
        })
    }

    pub(crate) fn apply_scene_detection(
        &self,
        edit: SceneDetectionEdit,
    ) -> Result<Document, String> {
        if edit.cuts.is_empty()
            || edit.cuts.len() > MAX_SCENE_CUTS
            || !edit.cuts.windows(2).all(|pair| pair[0] < pair[1])
        {
            return Err(
                "Choose one to 128 reviewed cut frames, in ascending order with no duplicates"
                    .into(),
            );
        }
        let plan = self.scene_detection_plan(&edit.options)?;
        let frames: BTreeMap<_, _> = plan.cuts.into_iter().map(|cut| (cut.frame, cut)).collect();
        let split = matches!(
            edit.output,
            SceneOutput::Split | SceneOutput::SplitAndMarkers
        );
        let mark = matches!(
            edit.output,
            SceneOutput::Markers | SceneOutput::SplitAndMarkers
        );
        if split && let Some(error) = plan.split_error {
            return Err(error);
        }
        let mut changes = Vec::new();
        let mut layer = plan.layer;
        for frame in edit.cuts {
            let cut = frames
                .get(&frame)
                .ok_or_else(|| format!("Frame {frame} is not a proposed scene cut"))?;
            if split {
                if let Some(error) = &cut.split_error {
                    return Err(format!("Frame {frame}: {error}"));
                }
                changes.push(Change::SplitLayer {
                    id: layer,
                    new_id: cut.split_id.clone(),
                    frame,
                });
                layer = cut.split_id.clone();
            }
            if mark {
                changes.push(Change::EditTimelineMarker {
                    edit: TimelineMarkerEdit::Add {
                        marker: TimelineMarker {
                            id: cut.marker_id.clone(),
                            kind: TimelineMarkerKind::Point,
                            start: frame,
                            end: None,
                            name: "Scene Edit".into(),
                            comment: format!("Source frame {}", cut.source_frame),
                            color: Some("#42A66A".into()),
                        },
                    },
                });
            }
        }
        self.edited_changes(changes.into_iter().map(Ok))
    }
}
