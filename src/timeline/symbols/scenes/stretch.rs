use std::collections::HashSet;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::{Definition, MAX_SYMBOL_FRAMES};
use super::{Document, LayerSpan, instance_id};

const PREVIEW_ROWS: usize = 48;

#[derive(Serialize)]
struct FrameMove<'a> {
    layer: &'a str,
    from: u32,
    to: u32,
}

#[derive(Serialize)]
struct SpanMove<'a> {
    layer: &'a str,
    from: LayerSpan,
    to: LayerSpan,
}

struct LayerTiming {
    frames: Vec<u32>,
    span: Option<LayerSpan>,
}

pub(super) struct Stretch {
    layers: Vec<LayerTiming>,
    key_frames: usize,
    moved_keys: usize,
    retimed_spans: usize,
    samples: Value,
    pub(super) digest: String,
}

// Integer round to nearest, with a half frame rounded towards the end.
fn project(value: u32, from: u32, to: u32) -> u32 {
    if from == 0 {
        return 0;
    }
    let (value, from, to) = (u64::from(value), u64::from(from), u64::from(to));
    ((value * to + from / 2) / from) as u32
}

impl Stretch {
    fn plan(definition: &Definition, frames: u32, digest: String) -> Result<Self, String> {
        let mut layers = Vec::with_capacity(definition.layers.len());
        let mut key_frames = 0;
        let mut moved_keys = 0;
        let mut retimed_spans = 0;
        let mut samples = Vec::new();
        let mut spans = Vec::new();
        let duration = definition.frames;
        if let Some(group) = definition
            .groups
            .iter()
            .find(|group| !group.keyframes.is_empty())
        {
            return Err(format!(
                "Scene stretch cannot move keys on group {:?}. Remove them first, or resize without moving keys.",
                group.id
            ));
        }
        for layer in &definition.layers {
            if layer.instance.is_some() || crate::timeline::layer_sequence(layer).is_some() {
                return Err(format!(
                    "Layer {:?} has an independent composition or image-sequence clock. Resize with key frames unchanged.",
                    layer.id
                ));
            }
            if layer.keyframes.iter().any(|key| key.motion_path.is_some()) {
                return Err(format!(
                    "Layer {:?} uses a motion path with timed pins or duration. Resize with key frames unchanged.",
                    layer.id
                ));
            }
            let span = layer
                .span
                .map(|span| {
                    let next = LayerSpan {
                        start: project(span.start, duration, frames),
                        end: project(span.end, duration, frames),
                    };
                    if next.start >= next.end {
                        return Err(format!(
                            "Scene stretch would collapse the visibility span on layer {:?}",
                            layer.id
                        ));
                    }
                    if (span.start, span.end) != (next.start, next.end) {
                        if layer.locked {
                            return Err(format!(
                                "Scene stretch would move a visibility span on locked layer {:?}",
                                layer.id
                            ));
                        }
                        retimed_spans += 1;
                        if spans.len() < PREVIEW_ROWS {
                            spans.push(SpanMove {
                                layer: &layer.id,
                                from: span,
                                to: next,
                            });
                        }
                    }
                    Ok(next)
                })
                .transpose()?;
            let mut mapped = Vec::with_capacity(layer.keyframes.len());
            let mut previous = None;
            for key in &layer.keyframes {
                key_frames += 1;
                let next = project(key.frame, duration - 1, frames - 1);
                if let Some((old, positioned)) = previous
                    && next <= positioned
                {
                    return Err(format!(
                        "Scene stretch would collide keys on layer {:?}: local frames {old} and {} both round to {next}. Choose a longer duration or resize without moving keys.",
                        layer.id, key.frame
                    ));
                }
                if let Some((before, after)) = layer.span.zip(span)
                    && before.contains(key.frame) != after.contains(next)
                {
                    return Err(format!(
                        "Scene stretch would move a key across a visibility cut on layer {:?}. Choose a different duration.",
                        layer.id
                    ));
                }
                if key.frame != next {
                    if layer.locked {
                        return Err(format!(
                            "Scene stretch would move a key on locked layer {:?}",
                            layer.id
                        ));
                    }
                    moved_keys += 1;
                    if samples.len() < PREVIEW_ROWS {
                        samples.push(FrameMove {
                            layer: &layer.id,
                            from: key.frame,
                            to: next,
                        });
                    }
                }
                mapped.push(next);
                previous = Some((key.frame, next));
            }
            layers.push(LayerTiming {
                frames: mapped,
                span,
            });
        }
        Ok(Self {
            layers,
            key_frames,
            moved_keys,
            retimed_spans,
            digest,
            samples: json!({"keys":samples,"visibility_spans":spans}),
        })
    }

    fn report(&self, id: &str, before: &Value) -> Value {
        json!({
            "id":id,"plan":self.digest,
            "before":before,
            "key_frame_count":self.key_frames,
            "moved_key_frame_count":self.moved_keys,
            "retimed_visibility_count":self.retimed_spans,
            "sample_limit":PREVIEW_ROWS,
            "samples":self.samples,
        })
    }

    pub(super) fn apply(self, definition: &mut Definition, frames: u32) {
        definition.frames = frames;
        for (layer, planned) in definition.layers.iter_mut().zip(self.layers) {
            for (key, frame) in layer.keyframes.iter_mut().zip(planned.frames) {
                key.frame = frame;
            }
            layer.span = planned.span;
            layer.shape_cache.clear();
        }
    }
}

impl Document {
    pub(super) fn plan_draw_stretch(&self, id: &str, frames: u32) -> Result<Stretch, String> {
        self.draw_scenes
            .as_ref()
            .ok_or("Document has no Draw scenes")?
            .find(id)?;
        if !(1..=MAX_SYMBOL_FRAMES).contains(&frames) {
            return Err(format!(
                "Draw scenes require 1 to {MAX_SYMBOL_FRAMES} frames"
            ));
        }
        let definition = self.symbols_library()?.find(id)?;
        if definition.frames == frames {
            return Err("Choose a different scene duration to stretch the keys".into());
        }
        if self.scene_in_use(id)? {
            return Err(format!(
                "Draw scene {id:?} is referenced outside its owned placement"
            ));
        }
        let rows = self.scene_rows()?;
        let ids: HashSet<_> = rows.iter().map(|row| row.instance.as_str()).collect();
        let source = serde_json::to_vec(&(
            "Draw scene stretch v1",
            id,
            frames,
            definition,
            self.draw_scene_sequence()?,
            self.has_external_scene_time(&ids),
        ))
        .map_err(|error| error.to_string())?;
        Stretch::plan(definition, frames, format!("{:x}", Sha256::digest(source)))
    }

    /// Reviews an explicit scene-local retime without writing the project.
    pub fn preview_draw_scene_stretch(&self, id: &str, frames: u32) -> Result<Value, String> {
        let plan = self.plan_draw_stretch(id, frames)?;
        let before = self.draw_scene_sequence()?;
        let mut candidate = self.clone();
        let mut summary = plan.report(id, &before);
        candidate.apply_scene_timing(id, |definition| plan.apply(definition, frames))?;
        summary["after"] = candidate.draw_scene_sequence()?;
        Ok(summary)
    }

    /// Renders the proposed sequence at a local scene frame without writing.
    pub fn preview_draw_scene_stretch_svg(
        &self,
        id: &str,
        frames: u32,
        frame: u32,
    ) -> Result<String, String> {
        if frame >= frames {
            return Err("Stretch preview frame is outside the proposed scene".into());
        }
        let plan = self.plan_draw_stretch(id, frames)?;
        let mut candidate = self.clone();
        candidate.apply_scene_timing(id, |definition| plan.apply(definition, frames))?;
        let start = candidate
            .scene_rows()?
            .into_iter()
            .find(|row| row.instance == instance_id(id))
            .ok_or("Missing stretched Draw scene")?
            .start;
        candidate.at_frame(start + frame)?.svg()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(document: &mut Document, edit: Value) -> Result<(), String> {
        document.edit(&[json!({"op":"edit_draw_scene","edit":edit})])
    }

    fn seed() -> Document {
        let mut doc = Document::new(96, 64).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":24}),
            json!({"op":"create","kind":"rectangle","id":"global","x":70,"y":8,"width":6,"height":6,"fill":"#003344"}),
            json!({"op":"set_key","id":"global","frame":20,"x":72}),
        ]).unwrap();
        edit(
            &mut doc,
            json!({"action":"create","id":"signal","name":"Signal","frames":9}),
        )
        .unwrap();
        edit(&mut doc,json!({"action":"edit","id":"signal","changes":[
            {"op":"create","kind":"rectangle","id":"badge","x":8,"y":12,"width":16,"height":12,"fill":"#bf4232"},
            {"op":"set_key","id":"badge","frame":0,"x":8,"y":12,"rotation":0,"easing":{"x":[0.25,0.6,0.8,0.9]}},
            {"op":"set_key","id":"badge","frame":3,"x":37,"rotation":45,"scale_x":1.2,"opacity":0.75},
            {"op":"set_key","id":"badge","frame":8,"x":82,"rotation":90},
            {"op":"create","kind":"rectangle","id":"early","x":8,"y":34,"width":6,"height":6,"fill":"#554a36"},
            {"op":"set_span","id":"early","start":0,"end":4},
            {"op":"create","kind":"rectangle","id":"late","x":18,"y":34,"width":6,"height":6,"fill":"#554a36"},
            {"op":"set_span","id":"late","start":4,"end":9}
        ]})).unwrap();
        edit(
            &mut doc,
            json!({"action":"create","id":"cut","name":"Later cut","frames":4}),
        )
        .unwrap();
        edit(&mut doc,json!({"action":"edit","id":"cut","changes":[
            {"op":"create","kind":"rectangle","id":"blue","x":18,"y":42,"width":6,"height":6,"fill":"#3355aa"},
            {"op":"set_key","id":"blue","frame":0,"y":42},
            {"op":"set_key","id":"blue","frame":3,"y":46}
        ]})).unwrap();
        doc
    }

    #[test]
    fn draw_stretch_preview_and_apply_keep_transform_records_and_following_cut() {
        let mut doc = seed();
        let before = doc
            .symbols_library()
            .unwrap()
            .find("signal")
            .unwrap()
            .clone();
        let next =
            serde_json::to_value(doc.symbols_library().unwrap().find("cut").unwrap()).unwrap();
        let global = serde_json::to_value(
            doc.layers
                .iter()
                .find(|layer| layer.id == "global")
                .unwrap(),
        )
        .unwrap();
        let review = doc.preview_draw_scene_stretch("signal", 13).unwrap();
        assert_eq!(doc.draw_scene_sequence().unwrap()["scenes"][1]["start"], 9);
        assert_eq!(review["before"]["scenes"][1]["start"], 9);
        assert_eq!(review["after"]["scenes"][1]["start"], 13);
        assert_eq!(review["after"]["scenes"][1]["frames"], 4);
        assert_eq!(review["after"]["timeline_frames"], 24);
        assert_eq!(review["moved_key_frame_count"], 2);
        assert_eq!(review["retimed_visibility_count"], 2);
        assert_eq!(
            review["samples"]["keys"][0],
            json!({"layer":"badge","from":3,"to":5})
        );
        let svg = doc.preview_draw_scene_stretch_svg("signal", 13, 5).unwrap();
        edit(&mut doc,json!({"action":"resize","id":"signal","frames":13,"scale_keys":true,"plan":review["plan"]})).unwrap();
        assert_eq!(doc.at_frame(5).unwrap().svg().unwrap(), svg);
        let definition = doc.symbols_library().unwrap().find("signal").unwrap();
        let [first, mid, last] = definition.layers[0].keyframes.as_slice() else {
            panic!("changed key count")
        };
        assert_eq!([first.frame, mid.frame, last.frame], [0, 5, 12]);
        for (before, after) in before.layers[0]
            .keyframes
            .iter()
            .zip(&definition.layers[0].keyframes)
        {
            let mut copy = after.clone();
            copy.frame = before.frame;
            assert_eq!(
                serde_json::to_value(before).unwrap(),
                serde_json::to_value(copy).unwrap()
            );
        }
        assert_eq!(definition.layers[1].span.unwrap().end, 6);
        assert_eq!(definition.layers[2].span.unwrap().start, 6);
        assert_eq!(
            serde_json::to_value(doc.symbols_library().unwrap().find("cut").unwrap()).unwrap(),
            next
        );
        assert_eq!(
            serde_json::to_value(
                doc.layers
                    .iter()
                    .find(|layer| layer.id == "global")
                    .unwrap()
            )
            .unwrap(),
            global
        );
    }

    #[test]
    fn draw_stretch_refuses_collisions_and_requires_a_fresh_plan() {
        let mut doc = seed();
        let before = doc.draw_scene_sequence().unwrap();
        let collision = doc.preview_draw_scene_stretch("signal", 2).unwrap_err();
        assert!(collision.contains("collide") && collision.contains("badge"));
        assert!(
            edit(
                &mut doc,
                json!({"action":"resize","id":"signal","frames":13,"scale_keys":true})
            )
            .is_err()
        );
        let plan = doc.preview_draw_scene_stretch("signal", 13).unwrap();
        edit(
            &mut doc,
            json!({"action":"edit","id":"signal","changes":[
                {"op":"set_key","id":"badge","frame":3,"x":41}
            ]}),
        )
        .unwrap();
        assert!(edit(&mut doc,json!({"action":"resize","id":"signal","frames":13,"scale_keys":true,"plan":plan["plan"]})).is_err());
        assert_eq!(doc.draw_scene_sequence().unwrap(), before);
        edit(
            &mut doc,
            json!({"action":"resize","id":"signal","frames":13}),
        )
        .unwrap();
        assert_eq!(
            doc.symbols_library()
                .unwrap()
                .find("signal")
                .unwrap()
                .layers[0]
                .keyframes
                .iter()
                .map(|key| key.frame)
                .collect::<Vec<_>>(),
            [0, 3, 8]
        );
    }

    #[test]
    fn draw_stretch_locks_and_one_frame_rounding_are_explicit() {
        assert_eq!(
            [project(0, 0, 8), project(3, 8, 12), project(8, 8, 12)],
            [0, 5, 12]
        );
        let mut doc = seed();
        edit(
            &mut doc,
            json!({"action":"edit","id":"signal","changes":[
                {"op":"set","id":"badge","locked":true}
            ]}),
        )
        .unwrap();
        assert!(
            doc.preview_draw_scene_stretch("signal", 13)
                .unwrap_err()
                .contains("locked layer")
        );
    }
}
