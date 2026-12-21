use std::collections::BTreeMap;
use std::ops::Range;

use serde::Serialize;
use serde_json::{Value, json};

use super::{LayerSpan, layer_sequence};
use crate::{Document, Layer, raster::Sequence};

const MAX_CLIPS: usize = 256;
const MAX_FRAMES: usize = 128_000;
const MAX_RANGES: usize = 4096;

#[derive(Clone, Copy)]
struct Clip<'a> {
    layer: &'a Layer,
    sequence: &'a Sequence,
    span: LayerSpan,
}

impl<'a> Clip<'a> {
    fn output(self) -> Range<u32> {
        self.span.start..self.span.end
    }

    fn ordinal(self, frame: u32) -> usize {
        self.sequence
            .source_ordinal_at(frame)
            .expect("validated source frame")
    }

    fn original(self) -> &'a [String] {
        self.sequence.original_frames()
    }
}

enum Unsupported {
    Grouped,
    Multicam,
    Static,
}

impl Unsupported {
    fn description(&self) -> &'static str {
        match self {
            Self::Grouped => "grouped or nested composition",
            Self::Multicam => "multicamera or derived program",
            Self::Static => "static or generated picture",
        }
    }
}

#[derive(Default, Serialize)]
struct Scope {
    inspected_clips: usize,
    inspected_frames: usize,
    skipped_grouped_or_nested: usize,
    skipped_multicam: usize,
    skipped_static_or_generated: usize,
}

#[derive(Serialize)]
struct Use<'a> {
    clip: &'a str,
    visible: bool,
    ranges: Vec<[u32; 2]>,
}

fn manifest_id(original: &[String]) -> String {
    let bytes: Vec<u8> = original.iter().flat_map(|digest| digest.bytes()).collect();
    crate::raster::digest(&bytes)
}

fn runs(frames: impl Iterator<Item = u32>, count: &mut usize) -> Result<Vec<[u32; 2]>, String> {
    let mut ranges: Vec<[u32; 2]> = Vec::new();
    for frame in frames {
        if let Some(last) = ranges.last_mut()
            && last[1] == frame
        {
            last[1] += 1;
        } else {
            *count += 1;
            if *count > MAX_RANGES {
                return Err("Source-frame review exceeds 4096 ranges".into());
            }
            ranges.push([frame, frame + 1]);
        }
    }
    Ok(ranges)
}

impl Document {
    fn source_clip<'a>(&self, layer: &'a Layer) -> Result<Clip<'a>, Unsupported> {
        if layer.instance.is_some()
            || self
                .groups
                .iter()
                .any(|group| group.members.iter().any(|id| id == &layer.id))
        {
            return Err(Unsupported::Grouped);
        }
        if self
            .multicam
            .as_ref()
            .is_some_and(|rig| rig.owns_layer(&layer.id))
        {
            return Err(Unsupported::Multicam);
        }
        let (Some(sequence), Some(span)) = (layer_sequence(layer), layer.span) else {
            return Err(Unsupported::Static);
        };
        Ok(Clip {
            layer,
            sequence,
            span,
        })
    }

    fn source_scope(&self) -> Result<(Vec<Clip<'_>>, Scope), String> {
        self.require_timeline()?;
        let mut clips = Vec::new();
        let mut scope = Scope::default();
        for layer in &self.layers {
            if layer.span.is_none() && layer.instance.is_none() {
                continue;
            }
            match self.source_clip(layer) {
                Ok(clip) => {
                    scope.inspected_clips += 1;
                    scope.inspected_frames += clip.output().len();
                    if scope.inspected_clips > MAX_CLIPS || scope.inspected_frames > MAX_FRAMES {
                        return Err(
                            "Source-frame review is limited to 256 clips and 128000 active frames"
                                .into(),
                        );
                    }
                    clips.push(clip);
                }
                Err(Unsupported::Grouped) => scope.skipped_grouped_or_nested += 1,
                Err(Unsupported::Multicam) => scope.skipped_multicam += 1,
                Err(Unsupported::Static) => scope.skipped_static_or_generated += 1,
            }
        }
        Ok((clips, scope))
    }

    fn selected_source_clip(&self, id: &str) -> Result<Clip<'_>, String> {
        self.source_clip(&self.layers[self.layer_index(id)?])
            .map_err(|reason| {
                format!(
                    "Layer {id:?} has no supported editable sequence source ({})",
                    reason.description()
                )
            })
    }

    fn source_point(&self, id: &str, frame: u32) -> Result<(Clip<'_>, usize, usize), String> {
        self.require_timeline()?.require_frame(frame)?;
        let clip = self.selected_source_clip(id)?;
        if !clip.span.contains(frame) {
            return Err("Choose a frame inside the selected clip's active span".into());
        }
        let output = clip
            .sequence
            .index_at(frame)
            .ok_or("Missing output frame mapping")?;
        Ok((clip, output, clip.ordinal(frame)))
    }

    /// Maps a selected clip's timeline frame to the original ordinal sampled by the renderer.
    pub fn match_source_frame(&self, id: &str, frame: u32) -> Result<Value, String> {
        let (clip, output, ordinal) = self.source_point(id, frame)?;
        let original = clip.original();
        Ok(json!({
            "clip":id,"timeline_frame":frame,"conformed_frame":output,"visible":clip.layer.visible,
            "source":{"manifest":manifest_id(original),"frame":ordinal,"frames":original.len(),"asset":original[ordinal]},
            "playback":clip.sequence.playback_info(clip.span)?,
        }))
    }

    /// Reads the original embedded normalized PNG, before any timeline effects.
    pub fn source_frame_png(&self, id: &str, frame: u32) -> Result<&[u8], String> {
        let (clip, _, ordinal) = self.source_point(id, frame)?;
        self.asset_png(&clip.original()[ordinal])
            .ok_or_else(|| "Missing original frame asset".into())
    }

    /// Returns all active ranges that use an original ordinal of the selected clip's source.
    pub fn reverse_match_source_frame(
        &self,
        id: &str,
        source_frame: usize,
    ) -> Result<Value, String> {
        let anchor = self.selected_source_clip(id)?;
        let original = anchor.original();
        if source_frame >= original.len() {
            return Err("Original source frame is outside the source manifest".into());
        }
        let (clips, scope) = self.source_scope()?;
        let mut uses = Vec::new();
        let mut count = 0;
        for clip in clips.into_iter().filter(|clip| clip.original() == original) {
            let ranges = runs(
                clip.output()
                    .filter(|&frame| clip.ordinal(frame) == source_frame),
                &mut count,
            )?;
            if !ranges.is_empty() {
                uses.push(Use {
                    clip: &clip.layer.id,
                    visible: clip.layer.visible,
                    ranges,
                });
            }
        }
        uses.sort_by_key(|entry| (entry.ranges[0][0], entry.clip));
        Ok(
            json!({"clip":id,"source_frame":source_frame,"source_manifest":manifest_id(original),"uses":uses,"scope":scope}),
        )
    }

    /// Returns timeline ranges whose original ordinals are also used by another editable clip.
    pub fn duplicate_source_frames(&self) -> Result<Value, String> {
        let (clips, scope) = self.source_scope()?;
        // 0 means unseen, 1–256 is the first clip, u16::MAX means multiple distinct clips.
        let mut uses: BTreeMap<&[String], Vec<u16>> = BTreeMap::new();
        for (index, &clip) in clips.iter().enumerate() {
            let original = clip.original();
            let by_frame = uses
                .entry(original)
                .or_insert_with(|| vec![0; original.len()]);
            let owner = index as u16 + 1;
            for frame in clip.output() {
                let seen = &mut by_frame[clip.ordinal(frame)];
                if *seen == 0 {
                    *seen = owner;
                } else if *seen != owner {
                    *seen = u16::MAX;
                }
            }
        }
        let mut markers = Vec::new();
        let mut count = 0;
        for clip in clips {
            let by_frame = &uses[clip.original()];
            let ranges = runs(
                clip.output()
                    .filter(|&frame| by_frame[clip.ordinal(frame)] == u16::MAX),
                &mut count,
            )?;
            if !ranges.is_empty() {
                markers.push(Use {
                    clip: &clip.layer.id,
                    visible: clip.layer.visible,
                    ranges,
                });
            }
        }
        markers.sort_by_key(|entry| (entry.ranges[0][0], entry.clip));
        Ok(json!({"markers":markers,"scope":scope}))
    }
}
