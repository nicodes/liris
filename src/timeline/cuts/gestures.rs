use serde_json::{Value, json};

use super::Track;
use crate::{
    Document,
    audio::LinkedAudioEdit,
    timeline::{LayerSpan, effective_span, layer_sequence},
};

#[derive(Clone, Copy)]
pub(super) enum SpanTarget {
    Set(LayerSpan),
    Move(u32),
}

struct SpanPlan {
    index: usize,
    before: LayerSpan,
    after: LayerSpan,
    previous_origin: Option<i64>,
    origin: Option<i64>,
    write_span: bool,
    key_shift: i64,
    audio: Option<LinkedAudioEdit>,
}

impl Document {
    pub(crate) fn set_span(&mut self, id: &str, span: LayerSpan) -> Result<(), String> {
        let edit = self.plan_span(id, SpanTarget::Set(span))?;
        self.apply_span(edit);
        Ok(())
    }

    pub(crate) fn move_span(&mut self, id: &str, start: u32) -> Result<(), String> {
        let edit = self.plan_span(id, SpanTarget::Move(start))?;
        self.apply_span(edit);
        Ok(())
    }

    pub(super) fn preview_span(&self, id: &str, target: SpanTarget) -> Result<Value, String> {
        let plan = self.plan_span(id, target)?;
        let operation = match target {
            SpanTarget::Set(_) => "set_span",
            SpanTarget::Move(_) => "move_span",
        };
        let position = |span: LayerSpan, origin| {
            Track::position(i64::from(span.start), i64::from(span.end), origin)
        };
        let mut preview = json!({
            "op": operation,
            "layers":[{
                "id": self.layers[plan.index].id,
                "before": position(plan.before,plan.previous_origin),
                "after": position(plan.after,plan.origin),
                "key_shift": plan.key_shift,
            }],
        });
        if let Some(edit) = &plan.audio {
            preview["audio"] = Value::Array(vec![self.linked_audio_preview(edit)]);
        }
        if self.tracks.is_some() {
            let mut candidate = self.clone();
            candidate.apply_span(plan);
            candidate.reconcile_saved_tracks()?;
        }
        Ok(preview)
    }

    fn plan_span(&self, id: &str, target: SpanTarget) -> Result<SpanPlan, String> {
        let id = self.resolve_selection(id)?;
        let index = self.unlocked_index(id)?;
        let timeline = self.require_timeline()?;
        let layer = &self.layers[index];
        let before = effective_span(layer, timeline);
        let sequence = layer_sequence(layer);
        let composition = layer
            .instance
            .as_ref()
            .and_then(|instance| instance.source_origin);
        let previous_origin = sequence.map(|sequence| sequence.start).or(composition);
        let (after, key_shift, write_span) = match target {
            SpanTarget::Set(span) => {
                span.validate(timeline)?;
                if let Some(sequence) = sequence {
                    sequence.contains(span)?;
                }
                (span, 0, true)
            }
            SpanTarget::Move(start) => {
                let end = start
                    .checked_add(before.end - before.start)
                    .ok_or("layer span end overflows the timeline")?;
                let moved = LayerSpan { start, end };
                moved.validate(timeline)?;
                let delta = i64::from(start) - i64::from(before.start);
                if let Some((first, last)) = layer.keyframe_extent()
                    && (i64::from(first) + delta < 0
                        || i64::from(last) + delta >= i64::from(timeline.frames))
                {
                    return Err(format!(
                        "moving span would exclude a keyframe on layer {id:?}"
                    ));
                }
                (moved, delta, delta != 0)
            }
        };
        let origin = previous_origin
            .map(|origin| {
                origin
                    .checked_add(key_shift)
                    .ok_or("sequence source start overflows")
            })
            .transpose()?;
        if composition.is_some() {
            let mut projected = layer.clone();
            projected.span = Some(after);
            projected
                .instance
                .as_mut()
                .expect("composition instance")
                .source_origin = origin;
            self.composition_source_span(&projected)?;
        }
        let audio = self.plan_linked_audio(index, Some(after), origin)?;
        Ok(SpanPlan {
            index,
            before,
            after,
            previous_origin,
            origin,
            write_span,
            key_shift,
            audio,
        })
    }

    fn apply_span(&mut self, plan: SpanPlan) {
        let layer = &mut self.layers[plan.index];
        if plan.key_shift != 0 {
            if let Some(origin) = plan.origin {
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
            layer.shift_title_keys(plan.key_shift);
            for key in &mut layer.keyframes {
                key.frame = (i64::from(key.frame) + plan.key_shift) as u32;
            }
        }
        if plan.write_span {
            layer.span = Some(plan.after);
        }
        self.apply_linked_audio(plan.audio);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

    fn scene() -> Document {
        let mut doc = Document::new(12, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":14})])
            .unwrap();
        let png = encode_png(1, 1, vec![186, 84, 40, 255]).unwrap();
        let frames = (0..6)
            .map(|index| (format!("{index}.png"), png.clone()))
            .collect::<Vec<_>>();
        doc.apply_sequence(SequencePlacement::new(&frames, "shot", 0, 0.0, 0.0).unwrap())
            .unwrap();
        let samples = 24_000_u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for field in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&field.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 4).to_le_bytes());
        wav.resize(44 + samples as usize * 4, 0);
        doc.apply_wav(WavPlacement::new(&wav, "sound", 0).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"link","id":"shot","clip":"sound"}),
            json!({"op":"set_key","id":"shot","frame":0,"x":4}),
            json!({"op":"set_span","id":"shot","start":2,"end":5}),
            json!({"op":"create","id":"still","kind":"rectangle","x":1,"y":1,"width":2,"height":2}),
        ])
        .unwrap();
        doc
    }

    fn timing(clip: &Value) -> Value {
        json!({"start":clip["start"],"offset":clip["offset"],"length":clip["length"]})
    }

    #[test]
    fn move_and_trim_preview_retains_source_keys_and_paired_audio() {
        let mut doc = scene();
        let base = doc.inspect();
        let moved = json!({"op":"move_span","id":"@selection","start":3});
        let preview = doc.preview_edit(moved.clone()).unwrap();
        assert_eq!(
            preview,
            json!({"op":"move_span","layers":[
            {"id":"shot","before":{"start":2,"end":5,"source_in":2,"source_out":5},
             "after":{"start":3,"end":6,"source_in":2,"source_out":5},"key_shift":1}],
            "audio":[{"id":"sound","linked_layer":"shot",
                "before":{"start":8000,"offset":8000,"length":12000},
                "after":{"start":12000,"offset":8000,"length":12000}}]})
        );
        assert_eq!(doc.inspect(), base);
        doc.edit(&[moved]).unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][0]["span"], json!({"start":3,"end":6}));
        assert_eq!(state["layers"][0]["keyframes"][0]["frame"], 1);
        assert_eq!(
            timing(&state["audio"]["clips"][0]),
            preview["audio"][0]["after"]
        );

        let trim = json!({"op":"set_span","id":"shot","start":4,"end":5});
        let preview = doc.preview_edit(trim.clone()).unwrap();
        assert_eq!(preview["op"], "set_span");
        assert_eq!(preview["layers"][0]["key_shift"], 0);
        assert_eq!(
            preview["layers"][0]["after"],
            json!({"start":4,"end":5,"source_in":3,"source_out":4})
        );
        assert_eq!(
            preview["audio"][0]["after"],
            json!({"start":16000,"offset":12000,"length":4000})
        );
        doc.edit(&[trim]).unwrap();
        let state = doc.inspect();
        assert_eq!(state["layers"][0]["keyframes"][0]["frame"], 1);
        assert_eq!(
            timing(&state["audio"]["clips"][0]),
            preview["audio"][0]["after"]
        );
    }

    #[test]
    fn untimed_layers_preview_effective_span_and_omits_source_fields() {
        let mut doc = scene();
        let still = json!({"op":"move_span","id":"still","start":0});
        assert_eq!(
            doc.preview_edit(still.clone()).unwrap(),
            json!({
                "op":"move_span","layers":[{"id":"still","before":{"start":0,"end":14},
                    "after":{"start":0,"end":14},"key_shift":0}]
            })
        );
        doc.edit(&[still]).unwrap();
        assert!(doc.inspect()["layers"][1].get("span").is_none());

        let set_same = json!({"op":"set_span","id":"still","start":0,"end":14});
        let preview = doc.preview_edit(set_same.clone()).unwrap();
        assert_eq!(preview["op"], "set_span");
        assert_eq!(
            preview["layers"][0]["before"],
            preview["layers"][0]["after"]
        );
        doc.edit(&[set_same]).unwrap();
        assert_eq!(
            doc.inspect()["layers"][1]["span"],
            json!({"start":0,"end":14})
        );
    }

    #[test]
    fn previews_and_commits_refuse_the_same_invalid_bounds_and_locks() {
        let mut doc = scene();
        let invalid = [
            json!({"op":"move_span","id":"shot","start":1}),
            json!({"op":"move_span","id":"shot","start":u32::MAX}),
            json!({"op":"set_span","id":"shot","start":0,"end":7}),
            json!({"op":"set_span","id":"shot","start":4,"end":4}),
            json!({"op":"set_span","id":"shot","start":0,"end":15}),
            json!({"op":"move_span","id":"still","start":2}),
        ];
        for change in invalid {
            let base = doc.inspect();
            let preview = doc.preview_edit(change.clone()).unwrap_err();
            let commit = doc.edit(&[change]).unwrap_err();
            assert_eq!(commit, format!("change 1: {preview}"));
            assert_eq!(doc.inspect(), base);
        }
        for lock in [
            json!({"op":"set","id":"shot","locked":true}),
            json!({"op":"set_clip","id":"sound","locked":true}),
        ] {
            let mut locked = doc.clone();
            locked.edit(&[lock]).unwrap();
            for change in [
                json!({"op":"move_span","id":"shot","start":3}),
                json!({"op":"set_span","id":"shot","start":3,"end":4}),
            ] {
                let preview = locked.preview_edit(change.clone()).unwrap_err();
                assert!(preview.contains("locked"));
                assert_eq!(
                    locked.edit(&[change]).unwrap_err(),
                    format!("change 1: {preview}")
                );
            }
        }
        for invalid in [
            json!({"op":"set_span","id":"shot","start":0,"end":2,"future":0}),
            json!({"op":"move_span","id":"shot","start":-1}),
            json!({"op":"move_span","id":"shot"}),
        ] {
            assert!(doc.preview_edit(invalid.clone()).is_err());
            assert!(doc.edit(&[invalid]).is_err());
        }
    }

    #[test]
    fn span_batch_resolves_selection_once_and_rolls_back_failed_edits() {
        let mut doc = scene();
        let before = doc.inspect();
        let alter = json!({"op":"move_span","id":"@selection","start":3});
        assert!(
            doc.edit(&[
                json!({"op":"select","id":"still"}),
                alter.clone(),
                json!({"op":"set_span","id":"shot","start":0,"end":14})
            ])
            .is_err()
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"select","id":"still"}), alter])
            .unwrap();
        assert_eq!(doc.inspect()["selection"], "still");
        assert_eq!(
            doc.inspect()["layers"][0]["span"],
            json!({"start":3,"end":6})
        );
        assert!(doc.inspect()["layers"][1].get("span").is_none());
    }
}
