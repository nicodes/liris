use super::{CutPlan, Delta, LayerCut, TimelineEdit, Track};
use crate::{
    Document, Layer,
    timeline::{LayerSpan, RippleEdge, Timeline, layer_sequence},
};

impl Document {
    pub(super) fn plan_ripple(
        &self,
        id: &str,
        edge: RippleEdge,
        requested: i32,
    ) -> Result<CutPlan, String> {
        let before = self.require_timeline()?;
        let primary = self.cut_track(id, before)?;
        let plan = Ripple::new(&primary, edge, requested, before)?;
        let first = primary.edit(
            primary.start,
            primary.end + plan.shift,
            primary.origin + plan.head_shift,
            plan.head_shift,
        );
        let mut later = Vec::new();
        for (index, layer) in self.layers.iter().enumerate() {
            if index == primary.index {
                validate_shifted_keys(layer, plan.head_shift, plan.timeline)?;
                continue;
            }
            if let Some(span) = layer.span {
                if plan
                    .deleted
                    .is_some_and(|deleted| span.start < deleted.end && span.end > deleted.start)
                {
                    return Err(format!(
                        "layer {:?} overlaps the deleted ripple interval",
                        layer.id
                    ));
                }
                if plan.shift != 0 && span.start >= plan.boundary {
                    later.push(shift_layer(index, layer, span, plan.shift, plan.timeline)?);
                    continue;
                }
                span.validate(plan.timeline).map_err(|error| {
                    format!("ripple would exclude span on layer {:?}: {error}", layer.id)
                })?;
            }
            validate_shifted_keys(layer, 0, plan.timeline)?;
        }

        later.sort_by_key(|edit| (edit.before.start, edit.index));
        let mut layers = Vec::with_capacity(later.len() + 1);
        layers.push(first);
        layers.extend(later);
        let mut result = plan.delta.plan(layers);
        result.timeline = Some(TimelineEdit {
            before: before.frames,
            after: plan.timeline.frames,
        });
        result.audio = self.plan_cut_audio(&result.layers)?;
        result.audio.extend(self.plan_independent_audio_ripple(
            plan.boundary,
            plan.deleted,
            plan.shift,
        )?);
        Ok(result)
    }
}

struct Ripple {
    delta: Delta,
    boundary: u32,
    shift: i64,
    head_shift: i64,
    deleted: Option<LayerSpan>,
    timeline: Timeline,
}

impl Ripple {
    fn new(
        track: &Track<'_>,
        edge: RippleEdge,
        requested: i32,
        before: Timeline,
    ) -> Result<Self, String> {
        let duration = track.end - track.start;
        let (delta, boundary, shift, head_shift, deleted_start) = match edge {
            RippleEdge::In => {
                let delta = Delta::new(requested, track.origin - track.start, duration - 1)?;
                let shift = -delta.frames();
                (delta, track.start, shift, shift, track.start)
            }
            RippleEdge::Out => {
                let delta = Delta::new(requested, 1 - duration, track.source_end - track.end)?;
                let shift = delta.frames();
                (delta, track.end, shift, 0, track.end + shift)
            }
        };
        let frames = u32::try_from(i64::from(before.frames) + shift)
            .map_err(|_| "ripple moves timeline duration outside valid frame bounds")?;
        let timeline = Timeline { frames, ..before };
        timeline
            .validate()
            .map_err(|error| format!("invalid ripple timeline: {error}"))?;
        let deleted = (shift < 0).then(|| LayerSpan {
            start: deleted_start as u32,
            end: (deleted_start - shift) as u32,
        });
        Ok(Self {
            delta,
            boundary: boundary as u32,
            shift,
            head_shift,
            deleted,
            timeline,
        })
    }
}

fn shift_layer(
    index: usize,
    layer: &Layer,
    span: LayerSpan,
    shift: i64,
    timeline: Timeline,
) -> Result<LayerCut, String> {
    layer.require_unlocked()?;
    validate_shifted_keys(layer, shift, timeline)?;
    let span_start = i64::from(span.start);
    let span_end = i64::from(span.end);
    let start = span_start + shift;
    let end = span_end + shift;
    if start < 0 || end > i64::from(timeline.frames) {
        return Err(format!(
            "ripple moves layer {:?} outside timeline bounds",
            layer.id
        ));
    }
    let origin = layer_sequence(layer).map(|sequence| sequence.start);
    let moved_origin = origin
        .map(|value| {
            value
                .checked_add(shift)
                .ok_or("ripple sequence source origin overflows")
        })
        .transpose()?;
    Ok(LayerCut {
        before: Track::position(span_start, span_end, origin),
        after: Track::position(start, end, moved_origin),
        index,
        origin: moved_origin,
        key_shift: shift,
    })
}

fn validate_shifted_keys(layer: &Layer, delta: i64, timeline: Timeline) -> Result<(), String> {
    if let (Some(first), Some(last)) = (layer.keyframes.first(), layer.keyframes.last())
        && (i64::from(first.frame) + delta < 0
            || i64::from(last.frame) + delta >= i64::from(timeline.frames))
    {
        return Err(format!(
            "ripple would move a keyframe on layer {:?} outside timeline bounds",
            layer.id
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

    fn audio(doc: &mut Document, id: &str, start: u32, count: u32) {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + count * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(count * 4).to_le_bytes());
        wav.resize(44 + count as usize * 4, 0);
        wav[44..46].copy_from_slice(&3_i16.to_le_bytes());
        doc.apply_wav(WavPlacement::new(&wav, id, start).unwrap())
            .unwrap();
    }

    fn sequence(doc: &mut Document, id: &str, frames: u32) {
        let png = encode_png(1, 1, vec![31, 90, 145, 255]).unwrap();
        let samples = (0..frames)
            .map(|i| (format!("{i}.png"), png.clone()))
            .collect::<Vec<_>>();
        doc.apply_sequence(SequencePlacement::new(&samples, id, 0, 0.0, 0.0).unwrap())
            .unwrap();
    }

    fn scene() -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":9})])
            .unwrap();
        sequence(&mut doc, "take", 8);
        doc.edit(&[
            json!({"op":"set_span","id":"take","start":2,"end":6}),
            json!({"op":"create","id":"later","kind":"rectangle","x":1,"y":1,"width":2,"height":3}),
            json!({"op":"set_span","id":"later","start":6,"end":8}),
            json!({"op":"create","id":"untimed","kind":"rectangle","x":1,"y":1,"width":2,"height":3}),
        ]).unwrap();
        audio(&mut doc, "cue", 24000, 400);
        doc
    }

    fn change(edge: &str, frames: i32) -> Value {
        json!({"op":"ripple","id":"@selection","edge":edge,"frames":frames})
    }

    #[test]
    fn ripple_out_moves_all_later_explicit_spans_and_independent_audio_with_padding() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set_key","id":"later","frame":8,"x":6})])
            .unwrap();
        let initial = doc.inspect();
        let op = change("out", -1);
        let preview = doc.preview_edit(op.clone()).unwrap();
        assert_eq!(doc.inspect(), initial);
        assert_eq!(
            preview,
            json!({
                "requested_frames":-1,"applied_frames":-1,"min_frames":-3,"max_frames":2,
                "timeline":{"before":9,"after":8},
                "layers":[
                    {"id":"take","before":{"start":2,"end":6,"source_in":2,"source_out":6},
                        "after":{"start":2,"end":5,"source_in":2,"source_out":5}},
                    {"id":"later","before":{"start":6,"end":8},"after":{"start":5,"end":7}}
                ],
                "audio":[{"id":"cue","linked_layer":null,"before":{"start":24000,"offset":0,"length":400},
                    "after":{"start":20000,"offset":0,"length":400}}]
            })
        );
        doc.edit(&[op]).unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][1]["keyframes"][0]["frame"], 7);
        assert_eq!(state["layers"][2], initial["layers"][2]);
        assert_eq!(state["selection"], "take");
        assert_eq!(state["timeline"]["frames"], 8);
        assert_eq!(state["audio"]["clips"][0]["start"], 20000);
    }

    #[test]
    fn ripple_in_shifts_origin_and_keys_and_clamps_signed_extremes() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set_key","id":"take","frame":1,"x":4})])
            .unwrap();
        let extend = change("in", i32::MIN);
        let preview = doc.preview_edit(extend.clone()).unwrap();
        assert_eq!(preview["applied_frames"], -2);
        assert_eq!(preview["timeline"]["after"], 11);
        assert_eq!(
            preview["layers"][0]["after"],
            json!({"start":2,"end":8,"source_in":0,"source_out":6})
        );
        doc.edit(&[extend]).unwrap();
        assert_eq!(doc.inspect()["layers"][0]["keyframes"][0]["frame"], 3);
        let initial = doc.inspect();
        assert!(
            doc.preview_edit(change("in", i32::MAX))
                .unwrap_err()
                .contains("keyframe")
        );
        assert!(doc.edit(&[change("in", i32::MAX)]).is_err());
        assert_eq!(doc.inspect(), initial);

        let mut doc = scene();
        let trim = change("in", i32::MAX);
        let preview = doc.preview_edit(trim.clone()).unwrap();
        assert_eq!(preview["applied_frames"], 3);
        assert_eq!(
            preview["layers"][0]["after"],
            json!({"start":2,"end":3,"source_in":5,"source_out":6})
        );
        doc.edit(&[trim]).unwrap();
        assert_eq!(
            doc.inspect()["layers"][0]["raster"]["sequence"]["start"],
            -3
        );
        assert_eq!(doc.inspect()["timeline"]["frames"], 6);
    }

    #[test]
    fn shortening_rejects_overlapping_audio_picture_and_excluded_keys_but_growth_anchors_crossings()
    {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"create","id":"crossing","kind":"rectangle","x":1,"y":1,"width":2,"height":3}),
            json!({"op":"set_span","id":"crossing","start":4,"end":7}),
        ]).unwrap();
        assert!(
            doc.preview_edit(change("out", -1))
                .unwrap_err()
                .contains("crossing")
        );
        doc.edit(&[change("out", 1)]).unwrap();
        assert_eq!(
            doc.inspect()["layers"][3]["span"],
            json!({"start":4,"end":7})
        );
        let mut doc = scene();
        audio(&mut doc, "crossing", 19000, 8000);
        assert!(
            doc.preview_edit(change("out", -1))
                .unwrap_err()
                .contains("audio clip")
        );
        doc.edit(&[change("out", 1)]).unwrap();
        assert_eq!(doc.inspect()["audio"]["clips"][1]["start"], 19000);

        let mut doc = scene();
        doc.edit(&[json!({"op":"set_key","id":"untimed","frame":8,"x":2})])
            .unwrap();
        let initial = doc.inspect();
        assert!(
            doc.preview_edit(change("out", -1))
                .unwrap_err()
                .contains("untimed")
        );
        assert!(doc.edit(&[change("out", -1)]).is_err());
        assert_eq!(doc.inspect(), initial);
    }

    #[test]
    fn rejects_locked_followers_and_preserves_revision_candidate_on_failure() {
        let mut doc = scene();
        for lock in [
            json!({"op":"set","id":"later","locked":true}),
            json!({"op":"set_clip","id":"cue","locked":true}),
        ] {
            let mut copy = doc.clone();
            copy.edit(&[lock]).unwrap();
            let initial = copy.inspect();
            assert!(
                copy.preview_edit(change("out", -1))
                    .unwrap_err()
                    .contains("locked")
            );
            assert!(copy.edit(&[change("out", -1)]).is_err());
            assert_eq!(copy.inspect(), initial);
        }
        doc.edit(&[json!({"op":"select","id":"later"}), change("out", -1)])
            .unwrap();
        assert_eq!(doc.inspect()["selection"], "later");
    }

    #[test]
    fn ripple_moves_linked_ntsc_shots_and_preserves_independent_subframe_offsets() {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":30000.0/1001.0,"frames":18})])
            .unwrap();
        sequence(&mut doc, "first", 12);
        audio(&mut doc, "soundtrack", 0, 19219);
        doc.edit(&[
            json!({"op":"link","id":"first","clip":"soundtrack"}),
            json!({"op":"split_layer","id":"first","frame":4,"new_id":"middle"}),
            json!({"op":"split_layer","id":"middle","frame":8,"new_id":"last"}),
        ])
        .unwrap();
        audio(&mut doc, "cue", 12829, 300);
        let op = json!({"op":"ripple","id":"middle","edge":"in","frames":1});
        let preview = doc.preview_edit(op.clone()).unwrap();
        assert_eq!(preview["timeline"], json!({"before":18,"after":17}));
        assert_eq!(
            preview["layers"][0]["after"],
            json!({"start":4,"end":7,"source_in":5,"source_out":8})
        );
        assert_eq!(
            preview["layers"][1]["after"],
            json!({"start":7,"end":11,"source_in":8,"source_out":12})
        );
        assert_eq!(preview["audio"][0]["linked_layer"], "middle");
        assert_eq!(
            preview["audio"][0]["after"],
            json!({"start":6406,"offset":8007,"length":4805})
        );
        assert_eq!(preview["audio"][1]["linked_layer"], "last");
        assert_eq!(
            preview["audio"][1]["after"],
            json!({"start":11211,"offset":12812,"length":6406})
        );
        assert_eq!(
            preview["audio"][2]["after"],
            json!({"start":11228,"offset":0,"length":300})
        );
        doc.edit(&[op]).unwrap();
        let state = doc.inspect();
        for (i, clip) in state["audio"]["clips"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .skip(1)
        {
            assert_eq!(
                json!({"start":clip["start"],"offset":clip["offset"],"length":clip["length"]}),
                preview["audio"][i - 1]["after"]
            );
        }
        let persisted: Document =
            serde_json::from_value(serde_json::to_value(doc).unwrap()).unwrap();
        assert_eq!(persisted.inspect(), state);
    }
}
