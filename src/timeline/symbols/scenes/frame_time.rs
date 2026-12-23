//! Insert or remove a range in one owned Draw scene.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::{Definition, MAX_SYMBOL_FRAMES};
use super::{Document, LayerSpan};

const PREVIEW_ROWS: usize = 48;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TimeOperation {
    Insert,
    Remove,
}

impl TimeOperation {
    fn parse(operation: &str) -> Result<Self, String> {
        match operation {
            "insert" => Ok(Self::Insert),
            "remove" => Ok(Self::Remove),
            _ => Err("Choose insert or remove for the scene time edit".into()),
        }
    }
}

#[derive(Clone, Copy)]
struct Mapping {
    operation: TimeOperation,
    frame: u32,
    count: u32,
    end: u32,
    result_frames: u32,
}

impl Mapping {
    fn new(
        operation: TimeOperation,
        frame: u32,
        count: u32,
        old_frames: u32,
    ) -> Result<Self, String> {
        if frame >= old_frames || count == 0 {
            return Err("Choose an existing local frame and a positive frame count".into());
        }
        let end = frame
            .checked_add(count)
            .ok_or("Frame time range overflows")?;
        let result_frames = match operation {
            TimeOperation::Insert => old_frames.checked_add(count),
            TimeOperation::Remove if end <= old_frames => old_frames.checked_sub(count),
            TimeOperation::Remove => {
                return Err("Removal extends past the end of this scene".into());
            }
        }
        .filter(|&frames| (1..=MAX_SYMBOL_FRAMES).contains(&frames))
        .ok_or_else(|| {
            format!("Draw scenes require 1 to {MAX_SYMBOL_FRAMES} frames after the edit")
        })?;
        Ok(Self {
            operation,
            frame,
            count,
            end,
            result_frames,
        })
    }

    fn key(self, old: u32) -> Option<u32> {
        match self.operation {
            TimeOperation::Insert => Some(if old > self.frame {
                old + self.count
            } else {
                old
            }),
            TimeOperation::Remove if old < self.frame => Some(old),
            TimeOperation::Remove if old >= self.end => Some(old - self.count),
            TimeOperation::Remove => None,
        }
    }

    fn span(self, span: LayerSpan) -> LayerSpan {
        let map_boundary = |value: u32| match self.operation {
            TimeOperation::Insert => {
                if value > self.frame {
                    value + self.count
                } else {
                    value
                }
            }
            TimeOperation::Remove => {
                if value <= self.frame {
                    value
                } else {
                    self.frame.max(value.saturating_sub(self.count))
                }
            }
        };
        LayerSpan {
            start: map_boundary(span.start),
            end: map_boundary(span.end),
        }
    }
}

struct LayerTiming {
    keys: Vec<u32>,
    span: Option<LayerSpan>,
}

struct Planned {
    layers: Vec<LayerTiming>,
    report: Value,
    frames: u32,
    digest: String,
}

impl Planned {
    fn new(definition: &Definition, mapping: Mapping, digest: String) -> Result<Self, String> {
        let mut layers = Vec::with_capacity(definition.layers.len());
        let mut key_count = 0;
        let mut span_count = 0;
        let mut key_moves = Vec::new();
        let mut span_moves = Vec::new();
        if let Some(group) = definition
            .groups
            .iter()
            .find(|group| !group.keyframes.is_empty())
        {
            return Err(format!(
                "Frame time edits cannot move keys on group {:?}. Remove them first, or resize without moving keys.",
                group.id
            ));
        }
        for layer in &definition.layers {
            if layer.instance.is_some()
                || crate::timeline::layer_sequence(layer).is_some()
                || layer.keyframes.iter().any(|key| key.motion_path.is_some())
            {
                return Err(format!(
                    "Layer {:?} uses an independent picture clock or timed motion path. Detach it before editing scene frame time.",
                    layer.id
                ));
            }
            let locked = layer.locked || layer.track_locked;
            let mut keys = Vec::with_capacity(layer.keyframes.len());
            for key in &layer.keyframes {
                let next = mapping.key(key.frame).ok_or_else(|| format!(
                    "Removal would cut a saved key on layer {:?} at local frame {}. Narrow the range or explicitly edit the key first.",layer.id,key.frame))?;
                if next != key.frame {
                    if locked {
                        return Err(format!(
                            "Frame time edit would move a key on locked layer {:?}",
                            layer.id
                        ));
                    }
                    key_count += 1;
                    if key_moves.len() < PREVIEW_ROWS {
                        key_moves.push(json!({"layer":layer.id,"from":key.frame,"to":next}));
                    }
                }
                keys.push(next);
            }
            let span = layer.span.map(|old| {
                let next = mapping.span(old);
                if next.start >= next.end {
                    return Err(format!("Removal would erase the visibility span on layer {:?}. Narrow the range or edit the span first.",layer.id));
                }
                if (next.start,next.end) != (old.start,old.end) {
                    if locked {
                        return Err(format!("Frame time edit would move a visibility cut on locked layer {:?}",layer.id));
                    }
                    span_count += 1;
                    if span_moves.len() < PREVIEW_ROWS {
                        span_moves.push(json!({"layer":layer.id,"from":old,"to":next}));
                    }
                }
                Ok(next)
            }).transpose()?;
            layers.push(LayerTiming { keys, span });
        }
        Ok(Self {
            layers,
            report: json!({"moved_key_frame_count":key_count,"retimed_visibility_count":span_count,
                "sample_limit":PREVIEW_ROWS,"samples":{"keys":key_moves,"visibility_spans":span_moves}}),
            frames: mapping.result_frames,
            digest,
        })
    }

    fn apply(self, definition: &mut Definition) {
        definition.frames = self.frames;
        for (layer, timing) in definition.layers.iter_mut().zip(self.layers) {
            for (key, frame) in layer.keyframes.iter_mut().zip(timing.keys) {
                key.frame = frame;
            }
            layer.span = timing.span;
            layer.shape_cache.clear();
        }
    }
}

impl Document {
    fn plan_draw_frame_time(
        &self,
        id: &str,
        operation: TimeOperation,
        frame: u32,
        count: u32,
    ) -> Result<Planned, String> {
        self.draw_scenes
            .as_ref()
            .ok_or("Document has no Draw scenes")?
            .find(id)?;
        if self.scene_in_use(id)? {
            return Err(format!(
                "Draw scene {id:?} is referenced outside its owned placement"
            ));
        }
        let definition = self.symbols_library()?.find(id)?;
        let mapping = Mapping::new(operation, frame, count, definition.frames)?;
        let rows = self.scene_rows()?;
        let ids = rows.iter().map(|row| row.instance.as_str()).collect();
        let source = serde_json::to_vec(&(
            "Draw scene frame time v1",
            id,
            operation,
            frame,
            count,
            definition,
            self.draw_scene_sequence()?,
            self.has_external_scene_time(&ids),
        ))
        .map_err(|error| error.to_string())?;
        Planned::new(definition, mapping, format!("{:x}", Sha256::digest(source)))
    }

    pub(super) fn commit_draw_frame_time(
        &mut self,
        id: &str,
        operation: TimeOperation,
        frame: u32,
        count: u32,
        expected: &str,
    ) -> Result<(), String> {
        let plan = self.plan_draw_frame_time(id, operation, frame, count)?;
        if expected != plan.digest {
            return Err("Review the current scene frame time preview before applying it".into());
        }
        self.apply_scene_timing(id, |definition| plan.apply(definition))
    }

    /// Preview a zero-based scene time insertion after a frame or removal starting at a frame.
    /// An optional proposed local frame includes the native SVG in the read-only report.
    pub fn preview_draw_scene_frame_time(
        &self,
        id: &str,
        operation: &str,
        frame: u32,
        count: u32,
        sample: Option<u32>,
    ) -> Result<Value, String> {
        let operation = TimeOperation::parse(operation)?;
        let plan = self.plan_draw_frame_time(id, operation, frame, count)?;
        if sample.is_some_and(|frame| frame >= plan.frames) {
            return Err("Preview sample must be inside the proposed scene".into());
        }
        let before = self.draw_scene_sequence()?;
        let mut candidate = self.clone();
        let mut report = plan.report.clone();
        report["plan"] = json!(plan.digest);
        report["request"] = json!({"id":id,"operation":operation,"frame":frame,"count":count});
        report["before"] = before;
        candidate.apply_scene_timing(id, |definition| plan.apply(definition))?;
        report["after"] = candidate.draw_scene_sequence()?;
        if let Some(sample) = sample {
            let scene = candidate
                .scene_rows()?
                .into_iter()
                .find(|row| row.id == id)
                .ok_or("Missing proposed scene")?;
            report["svg"] = json!(candidate.at_frame(scene.start + sample)?.svg()?);
            report["sample"] = json!({"local_frame":sample,"timeline_frame":scene.start + sample});
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(doc: &mut Document, edit: Value) -> Result<(), String> {
        doc.edit(&[json!({"op":"edit_draw_scene","edit":edit})])
    }

    fn fixture() -> Document {
        let mut doc = Document::new(96, 72).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":24}),
            json!({"op":"create","kind":"rectangle","id":"global","x":70,"y":5,"width":6,"height":6}),
            json!({"op":"set_key","id":"global","frame":20,"x":75}),
        ]).unwrap();
        edit(
            &mut doc,
            json!({"action":"create","id":"intro","name":"Intro","frames":9}),
        )
        .unwrap();
        edit(&mut doc,json!({"action":"edit","id":"intro","changes":[
            {"op":"create","kind":"rectangle","id":"badge","x":10,"y":18,"width":14,"height":12,"fill":"#d34b45"},
            {"op":"set_key","id":"badge","frame":0,"x":10},
            {"op":"set_key","id":"badge","frame":4,"x":34,"easing":{"x":"hold"}},
            {"op":"set_key","id":"badge","frame":8,"x":58},
            {"op":"set_span","id":"badge","start":0,"end":9},
            {"op":"create","kind":"rectangle","id":"later","x":12,"y":45,"width":14,"height":12},
            {"op":"set_span","id":"later","start":4,"end":9}
        ]})).unwrap();
        edit(
            &mut doc,
            json!({"action":"create","id":"end","name":"End","frames":3}),
        )
        .unwrap();
        edit(&mut doc,json!({"action":"edit","id":"end","changes":[
            {"op":"create","kind":"rectangle","id":"still","x":36,"y":16,"width":10,"height":10,"fill":"#648aaa"}
        ]})).unwrap();
        doc
    }

    fn render(doc: &Document, frame: u32) -> Vec<u8> {
        doc.at_frame(frame)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap()
    }

    #[test]
    fn edits_half_open_spans_and_moves_later_scene_cut_with_global_time_preserved() {
        let mut doc = fixture();
        let end_before = render(&doc, 9);
        let tween_before = render(&doc, 2);
        let local_end =
            serde_json::to_value(doc.symbols_library().unwrap().find("end").unwrap()).unwrap();
        let sequence = doc.draw_scene_sequence().unwrap();
        let proposed = doc
            .preview_draw_scene_frame_time("intro", "insert", 2, 2, Some(3))
            .unwrap();
        assert_eq!(doc.draw_scene_sequence().unwrap(), sequence);
        assert_eq!(proposed["after"]["scenes"][1]["start"], 11);
        assert_eq!(proposed["after"]["timeline_frames"], 24);
        assert_eq!(
            proposed["samples"]["keys"],
            json!([
                {"layer":"badge","from":4,"to":6},{"layer":"badge","from":8,"to":10}
            ])
        );
        assert_eq!(proposed["retimed_visibility_count"], 2);
        let change = |plan: &Value| json!({"action":"frame_time","id":"intro","operation":"insert","frame":2,"count":2,"plan":plan});
        assert!(edit(&mut doc, change(&json!("wrong"))).is_err());
        assert_eq!(doc.draw_scene_sequence().unwrap(), sequence);
        edit(&mut doc, change(&proposed["plan"])).unwrap();
        assert_eq!(render(&doc, 11), end_before);
        assert_eq!(render(&doc, 3), tween_before);
        assert_eq!(proposed["svg"], doc.at_frame(3).unwrap().svg().unwrap());
        assert_eq!(
            serde_json::to_value(doc.symbols_library().unwrap().find("end").unwrap()).unwrap(),
            local_end
        );
        let global = doc
            .layers
            .iter()
            .find(|layer| layer.id == "global")
            .unwrap();
        assert_eq!(global.keyframes[0].frame, 20);
        let removal = doc
            .preview_draw_scene_frame_time("intro", "remove", 3, 2, None)
            .unwrap();
        edit(&mut doc,json!({"action":"frame_time","id":"intro","operation":"remove","frame":3,"count":2,"plan":removal["plan"]})).unwrap();
        assert_eq!(doc.draw_scene_sequence().unwrap(), sequence);
        assert_eq!(render(&doc, 2), tween_before);
    }

    #[test]
    fn protects_keys_locks_and_cut_boundaries() {
        let mut doc = fixture();
        let preview = |doc: &Document, op: &str, frame, count| {
            doc.preview_draw_scene_frame_time("intro", op, frame, count, None)
        };
        assert!(
            preview(&doc, "remove", 4, 1)
                .unwrap_err()
                .contains("cut a saved key")
        );
        assert!(
            preview(&doc, "remove", 8, 2)
                .unwrap_err()
                .contains("past the end")
        );
        assert!(
            preview(&doc, "remove", 0, 9)
                .unwrap_err()
                .contains("after the edit")
        );
        assert!(
            preview(&doc, "insert", 9, 1)
                .unwrap_err()
                .contains("existing local frame")
        );
        assert_eq!(
            preview(&doc, "insert", 8, 1).unwrap()["after"]["scenes"][0]["frames"],
            10
        );
        edit(&mut doc,json!({"action":"edit","id":"intro","changes":[{"op":"set","id":"badge","locked":true}]})).unwrap();
        assert!(
            preview(&doc, "insert", 2, 2)
                .unwrap_err()
                .contains("locked layer")
        );
        let map = Mapping::new(TimeOperation::Insert, 3, 2, 9).unwrap();
        assert_eq!(
            json!(map.span(LayerSpan { start: 1, end: 4 })),
            json!({"start":1,"end":6})
        );
        assert_eq!(
            json!(map.span(LayerSpan { start: 4, end: 7 })),
            json!({"start":6,"end":9})
        );
    }
}
