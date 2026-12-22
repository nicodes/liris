use serde::Serialize;
use serde_json::Value;

use super::{LayerSpan, Timeline, layer_sequence};
use crate::{Change, Document, audio::LinkedAudioEdit, groups::Hierarchy};

pub(crate) mod gaps;
mod gestures;
pub(crate) mod range;
mod retime;
mod ripple;
mod through;
use gestures::SpanTarget;
pub(crate) use through::JoinThroughEdit;

#[derive(Clone, Copy, Serialize)]
struct CutPosition {
    start: u32,
    end: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_in: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_out: Option<u32>,
}

#[derive(Serialize)]
struct LayerCut {
    before: CutPosition,
    after: CutPosition,
    #[serde(skip)]
    index: usize,
    #[serde(skip)]
    origin: Option<i64>,
    #[serde(skip)]
    key_shift: i64,
}

#[derive(Serialize)]
struct TimelineEdit {
    before: u32,
    after: u32,
}

#[derive(Serialize)]
struct CutPlan {
    requested_frames: i32,
    applied_frames: i32,
    min_frames: i32,
    max_frames: i32,
    layers: Vec<LayerCut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline: Option<TimelineEdit>,
    #[serde(skip)]
    audio: Vec<LinkedAudioEdit>,
}

struct Track<'a> {
    id: &'a str,
    index: usize,
    start: i64,
    end: i64,
    origin: i64,
    source_end: i64,
}

impl Track<'_> {
    fn position(start: i64, end: i64, origin: Option<i64>) -> CutPosition {
        CutPosition {
            start: start as u32,
            end: end as u32,
            source_in: origin.map(|origin| (start - origin) as u32),
            source_out: origin.map(|origin| (end - origin) as u32),
        }
    }

    fn edit(&self, start: i64, end: i64, origin: i64, key_shift: i64) -> LayerCut {
        LayerCut {
            before: Self::position(self.start, self.end, Some(self.origin)),
            after: Self::position(start, end, Some(origin)),
            index: self.index,
            origin: Some(origin),
            key_shift,
        }
    }
}

#[derive(Clone, Copy)]
struct Delta {
    requested: i32,
    min: i32,
    max: i32,
    applied: i32,
}

impl Delta {
    fn new(requested: i32, min: i64, max: i64) -> Result<Self, String> {
        // Each source and key constraint includes zero on a valid document.
        let min = i32::try_from(min).map_err(|_| "edit minimum exceeds signed frame bounds")?;
        let max = i32::try_from(max).map_err(|_| "edit maximum exceeds signed frame bounds")?;
        if min > 0 || max < 0 {
            return Err("sequence edit has no valid frame range".into());
        }
        Ok(Self {
            requested,
            min,
            max,
            applied: requested.clamp(min, max),
        })
    }

    fn plan(self, layers: Vec<LayerCut>) -> CutPlan {
        CutPlan {
            requested_frames: self.requested,
            applied_frames: self.applied,
            min_frames: self.min,
            max_frames: self.max,
            layers,
            timeline: None,
            audio: Vec::new(),
        }
    }

    fn frames(self) -> i64 {
        i64::from(self.applied)
    }
}

impl Document {
    /// Previews a supported edit without changing the document.
    pub fn preview_edit(&self, change: Value) -> Result<Value, String> {
        if change.get("op").and_then(Value::as_str) == Some("suggest_photo_corner") {
            return self.suggest_photo_repair_corner(change);
        }
        let change = Change::parse(&change).map_err(|error| error.to_string())?;
        if let Change::ImportPhotoChoices(choice) = change {
            return self.preview_photo_import(choice);
        }
        match &change {
            Change::EditDrawColors { edit } => {
                return serde_json::to_value(self.preview_draw_color_edit(edit)?)
                    .map_err(|error| error.to_string());
            }
            Change::EditLabelPreset { edit } => return self.preview_label_preset(edit.clone()),
            Change::EditSketch {
                edit: crate::sketch::SketchEdit::ConstructArc { request },
            } => {
                return self.preview_constructed_arc(request);
            }
            Change::EditVideoGuides { board, edit } => {
                return self.preview_video_guides(board.as_deref(), edit.clone());
            }
            Change::SetTrack(edit) if edit.changes_output() => {
                return self.preview_track_output(edit);
            }
            Change::EditReport { edit } if edit.changes_index() => {
                let candidate = self.edited_ordinary_changes([Ok(change)])?;
                let read = candidate.read_report(None)?;
                return Ok(
                    serde_json::json!({"index":read.index,"settings":read.report.index,"marks":read.report.index_marks}),
                );
            }
            Change::EditReport {
                edit: crate::docs::report::ReportEdit::EditSources { .. },
            } => {
                let candidate = self.edited_ordinary_changes([Ok(change)])?;
                return serde_json::to_value(candidate.read_report(None)?)
                    .map_err(|error| error.to_string());
            }
            Change::Component {
                edit: crate::components::ComponentEdit::TransferOverrides(edit),
            } => return self.preview_role_transfer(edit),
            Change::SheetView(edit) => return self.preview_sheet_view_edit(edit),
            Change::Sparkline(edit) => return self.preview_sparkline_edit(edit),
            Change::PhotoDevelopVariant(edit) => return self.preview_develop_variant(edit),
            Change::EditMaterial {
                edit: crate::sculpt::procedural::MaterialEdit::Layout { layout },
            } => return self.preview_material_layout(layout),
            Change::EditMaterial {
                edit: crate::sculpt::procedural::MaterialEdit::Duplicate { edit },
            } => return self.preview_material_duplicate(edit),
            Change::EditMaterial {
                edit: crate::sculpt::procedural::MaterialEdit::PasteBranch { edit },
            } => {
                return self.preview_material_paste(edit);
            }
            Change::EditCaptionGesture(input) => {
                return serde_json::to_value(self.preview_caption_gesture(input)?)
                    .map_err(|error| error.to_string());
            }
            Change::PasteVideoKeys(edit) => {
                return serde_json::to_value(self.preview_video_key_paste(edit)?)
                    .map_err(|error| error.to_string());
            }
            Change::ReverseVideoKeys(edit) => {
                return serde_json::to_value(self.preview_video_key_reverse(edit)?)
                    .map_err(|error| error.to_string());
            }
            Change::RenderClipGain { id } => return self.preview_render_clip_gain(id),
            Change::EditPdf {
                edit: crate::docs::pdf::PdfEdit::AddField { field },
            } => {
                return self.preview_pdf_field(field);
            }
            Change::VideoRangeEdit(edit) => return self.preview_video_range_edit(edit),
            Change::JoinThroughEdit(edit) => {
                return self.preview_join_through_edit(&edit.left, &edit.right);
            }
            Change::CloseVideoGap(edit) => {
                return serde_json::to_value(self.preview_close_video_gap(edit)?)
                    .map_err(|error| error.to_string());
            }
            Change::ReplaceClipPicture { id, replacement } => {
                return self.preview_picture_replacement(id, replacement);
            }
            Change::SetFrameHold { id, hold } => {
                return serde_json::to_value(self.preview_frame_hold(id, *hold)?)
                    .map_err(|error| error.to_string());
            }
            Change::EditPathEndpoints { edit } => return self.preview_path_endpoints(edit),
            Change::InsertPathAnchors { edit } => {
                return serde_json::to_value(self.preview_insert_path_anchors(edit)?)
                    .map_err(|error| error.to_string());
            }
            Change::SplitDrawGrid { edit } => {
                return serde_json::to_value(self.preview_draw_grid_split(edit)?)
                    .map_err(|error| error.to_string());
            }
            Change::EditSketch {
                edit:
                    crate::sketch::SketchEdit::LayerState {
                        edit: crate::sketch::layer_states::LayerStateEdit::Restore { id },
                    },
            } => return self.preview_sketch_layer_state(id),
            Change::HealAudioClip(edit) => return self.preview_heal_audio_clip(edit),
            Change::RepeatAudioClip(edit) => return self.preview_repeat_audio_clip(edit),
            Change::PunchAudioRange(edit) => return self.preview_punch_audio_range(edit),
            Change::SplitAudioTrackMono(edit) => return self.preview_split_audio_track_mono(edit),
            Change::PrintAudioTrack(edit) => return self.preview_audio_track_print(edit),
            Change::PaintTextFormat(edit) => return self.preview_text_format(edit),
            Change::CopyTextFragment(range) => return self.copy_text_fragment(range),
            Change::PasteTextFragment(edit) => return self.preview_paste_text_fragment(edit),
            Change::WriteMixRange(edit) => return self.preview_mix_range(edit),
            Change::ThinMixAutomation(edit) => return self.preview_mix_thinning(edit),
            Change::TransferMixAutomation(edit) => return self.preview_mix_transfer(edit),
            Change::ApplyMixStrip { track, preset } => {
                return self.preview_mix_strip(track, preset.clone());
            }
            Change::InspectArrangements {} => return self.read_pattern_arrangements(),
            Change::Sequence(crate::audio::SequenceEdit::EditArrangements { edit }) => {
                return self.preview_pattern_arrangements(edit.clone());
            }
            Change::Sequence(crate::audio::SequenceEdit::SplitPlacement { id, new_id, at }) => {
                return self.preview_split_placement(id, new_id, *at);
            }
            Change::Sequence(crate::audio::SequenceEdit::MakePatternUnique(edit)) => {
                return self.preview_make_pattern_unique(edit);
            }
            Change::Sequence(crate::audio::SequenceEdit::NoteTool {
                pattern,
                notes,
                tool,
            }) => {
                return self.preview_note_tool(pattern, notes, *tool);
            }
            Change::EditStencil {
                edit:
                    edit @ (crate::StencilEdit::SetMat { .. }
                    | crate::StencilEdit::RemoveMat { .. }
                    | crate::StencilEdit::AssignMat { .. }),
            } => {
                return self.preview_stencil_mat(edit.clone());
            }
            Change::EditStencil {
                edit: crate::StencilEdit::PlaceCopies { placement },
            } => {
                return self.preview_stencil_placement(placement);
            }
            Change::ApplyLayoutSuggestion(args) => return self.preview_layout_suggestion(args),
            Change::EditPhotoTrash { edit } => return self.preview_photo_trash(edit),
            Change::EditPhotoStack { edit } => return self.preview_photo_stack(edit),
            Change::EditPhotoSmartAlbum { edit } => return self.preview_photo_smart_album(edit),
            Change::EditPhotoDimensions {
                edit: crate::PhotoDimensionEdit::PerspectiveCrop { crop },
            } => {
                return serde_json::to_value(self.preview_photo_perspective_crop(crop)?)
                    .map_err(|error| error.to_string());
            }
            Change::EditPhotoDimensions {
                edit: crate::PhotoDimensionEdit::RadialLens { lens },
            } => {
                return serde_json::to_value(self.preview_photo_radial_lens(*lens)?)
                    .map_err(|error| error.to_string());
            }
            Change::SetSpan { id, start, end } => {
                return self.preview_span(
                    id,
                    SpanTarget::Set(LayerSpan {
                        start: *start,
                        end: *end,
                    }),
                );
            }
            Change::MoveSpan { id, start } => {
                return self.preview_span(id, SpanTarget::Move(*start));
            }
            Change::RetimeClip {
                id,
                rate,
                reverse,
                ripple,
                preserve_pitch,
                duration,
            } => {
                return self.preview_retime(
                    id,
                    *rate,
                    *reverse,
                    *ripple,
                    *preserve_pitch,
                    *duration,
                );
            }
            _ => {}
        }
        let plan = self.plan_cut(&change)?;
        let mut preview = serde_json::to_value(&plan).map_err(|error| error.to_string())?;
        for (index, edit) in plan.layers.iter().enumerate() {
            preview["layers"][index]["id"] = Value::String(self.layers[edit.index].id.clone());
        }
        if !plan.audio.is_empty() {
            preview["audio"] = Value::Array(
                plan.audio
                    .iter()
                    .map(|edit| self.linked_audio_preview(edit))
                    .collect(),
            );
        }
        if self.tracks.is_some() {
            let mut candidate = self.clone();
            candidate.apply_cut_plan(plan)?;
            candidate.reconcile_saved_tracks()?;
        }
        Ok(preview)
    }

    pub(crate) fn apply_cut(&mut self, change: &Change) -> Result<(), String> {
        self.apply_cut_plan(self.plan_cut(change)?)
    }

    fn apply_cut_plan(&mut self, plan: CutPlan) -> Result<(), String> {
        for edit in plan.layers {
            let layer = &mut self.layers[edit.index];
            layer.span = Some(LayerSpan {
                start: edit.after.start,
                end: edit.after.end,
            });
            if let Some(origin) = edit.origin {
                if let Some(sequence) = layer
                    .raster
                    .as_mut()
                    .and_then(|raster| raster.sequence.as_mut())
                {
                    sequence.start = origin;
                } else if let Some(instance) = &mut layer.instance {
                    instance.source_origin = Some(origin);
                }
            }
            if edit.key_shift != 0 {
                layer.shift_title_keys(edit.key_shift);
                for key in &mut layer.keyframes {
                    // The planner bounds the first and last frame, keeping all keys in range.
                    key.frame = (i64::from(key.frame) + edit.key_shift) as u32;
                }
            }
        }
        if let Some(edit) = plan.timeline {
            let timeline = self.require_timeline()?;
            self.set_timeline(Timeline {
                frames: edit.after,
                ..timeline
            })?;
        }
        for audio in plan.audio {
            self.apply_linked_audio(Some(audio));
        }
        Ok(())
    }

    fn cut_track<'a>(&'a self, id: &'a str, timeline: Timeline) -> Result<Track<'a>, String> {
        let id = self.resolve_selection(id)?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        let sequence =
            layer_sequence(layer).ok_or_else(|| format!("layer {id:?} is not a PNG sequence"))?;
        let span = layer
            .span
            .ok_or_else(|| format!("PNG sequence layer {id:?} has no span"))?;
        span.validate(timeline)?;
        sequence.contains(span)?;
        let (origin, source_end) = sequence.bounds()?;
        Ok(Track {
            id,
            index,
            start: i64::from(span.start),
            end: i64::from(span.end),
            origin,
            source_end,
        })
    }

    fn plan_cut(&self, change: &Change) -> Result<CutPlan, String> {
        if let Change::Ripple { id, edge, frames } = change {
            return self.plan_ripple(id, *edge, *frames);
        }
        let (ids, requested): (&[&str], i32) = match change {
            Change::Slip { id, frames } => (&[id], *frames),
            Change::Roll {
                left,
                right,
                frames,
            } => (&[left, right], *frames),
            Change::Slide {
                left,
                id,
                right,
                frames,
            } => (&[left, id, right], *frames),
            _ => return Err(
                "preview only supports set_span, move_span, slip, roll, slide, and ripple edits"
                    .into(),
            ),
        };
        let timeline = self.require_timeline()?;
        let tracks = ids
            .iter()
            .map(|id| self.cut_track(id, timeline))
            .collect::<Result<Vec<_>, _>>()?;
        self.check_cut_tracks(&tracks)?;
        match tracks.as_slice() {
            [track] => self.plan_paired_cut(
                requested,
                track.origin - track.start,
                track.source_end - track.end,
                |delta| vec![track.edit(track.start, track.end, track.origin - delta, 0)],
            ),
            [left, right] => self.plan_paired_cut(
                requested,
                (left.start + 1 - left.end).max(right.origin - right.start),
                (left.source_end - left.end).min(right.end - 1 - right.start),
                |delta| {
                    let cut = left.end + delta;
                    vec![
                        left.edit(left.start, cut, left.origin, 0),
                        right.edit(cut, right.end, right.origin, 0),
                    ]
                },
            ),
            [left, middle, right] => {
                let mut min = (left.start + 1 - middle.start).max(right.origin - middle.end);
                let mut max = (left.source_end - middle.start).min(right.end - 1 - middle.end);
                if let Some((first, last)) = self.layers[middle.index].keyframe_extent() {
                    min = min.max(-i64::from(first));
                    max = max.min(i64::from(timeline.frames) - 1 - i64::from(last));
                }
                // The unchanged outer neighbors bound the middle to the timeline.
                self.plan_paired_cut(requested, min, max, |delta| {
                    let start = middle.start + delta;
                    let end = middle.end + delta;
                    vec![
                        left.edit(left.start, start, left.origin, 0),
                        middle.edit(start, end, middle.origin + delta, delta),
                        right.edit(end, right.end, right.origin, 0),
                    ]
                })
            }
            _ => unreachable!("only the three supported edit shapes produce tracks"),
        }
    }

    fn plan_paired_cut(
        &self,
        requested: i32,
        min: i64,
        max: i64,
        layers_at: impl Fn(i64) -> Vec<LayerCut>,
    ) -> Result<CutPlan, String> {
        let limits = Delta::new(requested, min, max)?;
        let initial = layers_at(0);
        let current_audio = self.plan_cut_audio(&initial)?;
        if current_audio.is_empty() {
            return Ok(limits.plan(layers_at(limits.frames())));
        }
        // Each cut is already bounded by the source sequence length. Preserve
        // the contiguous run of legal paired positions around the current cut.
        let mut paired_min = 0;
        while paired_min > min && self.plan_cut_audio(&layers_at(paired_min - 1)).is_ok() {
            paired_min -= 1;
        }
        let mut paired_max = 0;
        while paired_max < max && self.plan_cut_audio(&layers_at(paired_max + 1)).is_ok() {
            paired_max += 1;
        }
        let delta = Delta::new(requested, paired_min, paired_max)?;
        let mut plan = delta.plan(layers_at(delta.frames()));
        plan.audio = self.plan_cut_audio(&plan.layers)?;
        Ok(plan)
    }

    fn plan_cut_audio(&self, layers: &[LayerCut]) -> Result<Vec<LinkedAudioEdit>, String> {
        let mut result = Vec::new();
        for edit in layers {
            let span = LayerSpan {
                start: edit.after.start,
                end: edit.after.end,
            };
            if let Some(audio) = self.plan_linked_audio(edit.index, Some(span), edit.origin)? {
                result.push(audio);
            }
        }
        Ok(result)
    }

    fn check_cut_tracks(&self, tracks: &[Track<'_>]) -> Result<(), String> {
        if tracks.len() == 1 {
            return Ok(());
        }
        let hierarchy = Hierarchy::new(self)?;
        let parent = hierarchy.parents.get(tracks[0].id);
        for (index, track) in tracks.iter().enumerate() {
            if tracks[..index]
                .iter()
                .any(|prior| prior.index == track.index)
            {
                return Err("sequence edit requires distinct layers".into());
            }
            if hierarchy.parents.get(track.id) != parent {
                return Err("sequence edit requires sibling layers".into());
            }
        }
        if tracks.windows(2).any(|pair| pair[0].end != pair[1].start) {
            return Err(
                "sequence edit requires immediately abutting spans in the named order".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{png_render::encode_png, raster::SequencePlacement};

    fn scene() -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":24})])
            .unwrap();
        let frames = (0..8)
            .map(|frame| {
                let rgba = vec![frame as u8 * 29, 128, 65, 255];
                (format!("{frame}.png"), encode_png(1, 1, rgba).unwrap())
            })
            .collect::<Vec<_>>();
        for (id, start) in [("mid", 3), ("right", 6), ("left", 0)] {
            doc.apply_sequence(SequencePlacement::new(&frames, id, start, 0.0, 0.0).unwrap())
                .unwrap();
        }
        doc.edit(&[
            json!({"op":"set_span","id":"left","start":1,"end":4}),
            json!({"op":"set_span","id":"mid","start":4,"end":7}),
            json!({"op":"set_span","id":"right","start":7,"end":10}),
        ])
        .unwrap();
        doc
    }

    #[test]
    fn slip_preview_maps_source_without_moving_keys_or_span() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set_key","id":"mid","frame":3,"x":1})])
            .unwrap();
        let initial = doc.inspect();
        let change = json!({"op":"slip","id":"mid","frames":i32::MAX});
        let preview = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(
            preview,
            json!({
                "requested_frames":i32::MAX,"applied_frames":4,"min_frames":-1,"max_frames":4,
                "layers":[{"id":"mid","before":{"start":4,"end":7,"source_in":1,"source_out":4},
                    "after":{"start":4,"end":7,"source_in":5,"source_out":8}}]
            })
        );
        assert_eq!(doc.inspect(), initial);
        doc.edit(&[change]).unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][0]["raster"]["sequence"]["start"], -1);
        assert_eq!(
            state["layers"][0]["keyframes"],
            initial["layers"][0]["keyframes"]
        );
        assert_eq!(state["layers"][0]["span"], initial["layers"][0]["span"]);
        assert_eq!(state["layers"][1], initial["layers"][1]);
        assert_eq!(state["layers"][2], initial["layers"][2]);
        assert_eq!(
            doc.sample_frame(6).unwrap()["layers"][0]["raster"]["frame_asset"],
            initial["layers"][0]["raster"]["sequence"]["frames"][7]
        );
        let zero = json!({"op":"slip","id":"mid","frames":1});
        assert_eq!(doc.preview_edit(zero.clone()).unwrap()["applied_frames"], 0);
        doc.edit(&[zero]).unwrap();
        assert_eq!(doc.inspect(), state);
    }

    #[test]
    fn roll_changes_shared_cut_and_preserves_sources_tracks_and_stacking() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_key","id":"left","frame":20,"rotation":90}),
            json!({"op":"set_key","id":"mid","frame":0,"opacity":1}),
        ])
        .unwrap();
        let before = doc.inspect();
        let change = json!({"op":"roll","left":"left","right":"mid","frames":i32::MIN});
        let preview = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(
            preview,
            json!({
                "requested_frames":i32::MIN,"applied_frames":-1,"min_frames":-1,"max_frames":2,
                "layers":[
                    {"id":"left","before":{"start":1,"end":4,"source_in":1,"source_out":4},
                        "after":{"start":1,"end":3,"source_in":1,"source_out":3}},
                    {"id":"mid","before":{"start":4,"end":7,"source_in":1,"source_out":4},
                        "after":{"start":3,"end":7,"source_in":0,"source_out":4}}
                ]
            })
        );
        doc.edit(&[change]).unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][0]["span"], json!({"start":3,"end":7}));
        assert_eq!(state["layers"][2]["span"], json!({"start":1,"end":3}));
        for index in 0..3 {
            for field in ["id", "keyframes", "raster"] {
                assert_eq!(
                    state["layers"][index][field],
                    before["layers"][index][field]
                );
            }
        }
    }

    #[test]
    fn slide_clamps_to_middle_key_bounds_and_keeps_outer_keys_fixed() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_key","id":"mid","frame":0,"x":1,"easing":{"x":"ease-out"}}),
            json!({"op":"set_key","id":"mid","frame":22,"x":4}),
            json!({"op":"set_key","id":"left","frame":23,"y":3}),
            json!({"op":"set_key","id":"right","frame":0,"y":5}),
        ])
        .unwrap();
        let original = doc.inspect();
        let change = json!({"op":"slide","left":"left","id":"mid","right":"right","frames":99});
        let preview = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(preview["min_frames"], 0);
        assert_eq!(preview["max_frames"], 1);
        assert_eq!(preview["applied_frames"], 1);
        assert_eq!(
            preview["layers"][0]["after"],
            json!({"start":1,"end":5,"source_in":1,"source_out":5})
        );
        assert_eq!(
            preview["layers"][1]["after"],
            json!({"start":5,"end":8,"source_in":1,"source_out":4})
        );
        assert_eq!(
            preview["layers"][2]["after"],
            json!({"start":8,"end":10,"source_in":2,"source_out":4})
        );
        doc.edit(&[change]).unwrap();
        let after = doc.inspect();
        assert_eq!(after["layers"][0]["raster"]["sequence"]["start"], 4);
        assert_eq!(after["layers"][0]["keyframes"][0]["frame"], 1);
        assert_eq!(
            after["layers"][0]["keyframes"][0]["easing"],
            json!({"x":"ease-out"})
        );
        assert_eq!(after["layers"][0]["keyframes"][1]["frame"], 23);
        for index in 1..3 {
            assert_eq!(
                after["layers"][index]["keyframes"],
                original["layers"][index]["keyframes"]
            );
            assert_eq!(
                after["layers"][index]["raster"],
                original["layers"][index]["raster"]
            );
        }
    }

    #[test]
    fn requires_explicit_abutting_unlocked_siblings_and_rejects_invalid_batches() {
        let mut doc = scene();
        let saved = doc.inspect();
        for invalid in [
            json!({"op":"roll","left":"right","right":"mid","frames":0}),
            json!({"op":"roll","left":"left","right":"left","frames":0}),
            json!({"op":"roll","left":"left","right":"right","frames":0}),
            json!({"op":"slide","left":"left","id":"mid","right":"missing","frames":0}),
            json!({"op":"slip","id":"left","frames":2.5}),
            json!({"op":"slip","id":"left","frames":2147483648i64}),
            json!({"op":"slip","id":"left","frames":0,"extra":true}),
        ] {
            assert!(doc.preview_edit(invalid.clone()).is_err());
            assert!(
                doc.edit(&[json!({"op":"slip","id":"left","frames":1}), invalid])
                    .is_err()
            );
            assert_eq!(doc.inspect(), saved);
        }
        doc.edit(&[
            json!({"op":"group","id":"nested","members":["left","mid"]}),
            json!({"op":"select","id":"left"}),
        ])
        .unwrap();
        let cross_group = json!({"op":"slide","left":"left","id":"mid","right":"right","frames":1});
        assert!(
            doc.preview_edit(cross_group)
                .unwrap_err()
                .contains("sibling")
        );
        let roll = json!({"op":"roll","left":"@selection","right":"mid","frames":1});
        assert!(doc.preview_edit(roll.clone()).is_ok());
        // The original, selected left layer remains the explicit operand throughout this batch.
        assert!(
            doc.edit(&[json!({"op":"select","id":"right"}), roll.clone()])
                .is_ok()
        );
        assert_eq!(doc.inspect()["selection"], "right");
        doc.edit(&[
            json!({"op":"select","id":"left"}),
            json!({"op":"set","id":"mid","locked":true}),
        ])
        .unwrap();
        assert!(doc.preview_edit(roll).unwrap_err().contains("locked"));
    }
}
