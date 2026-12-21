//! A Draw sequence places one owned composition instance per scene.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AddSymbol, EditSymbol, Instance, LayerSpan, Playback, valid_id};
use crate::{Document, timeline::Timeline};

mod frame_time;
mod stretch;

/// Maximum number of scenes in one editable Draw sequence.
pub const MAX_DRAW_SCENES: usize = 32;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DrawScenes {
    order: Vec<String>,
    initial_timeline_frames: u32,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SceneEdit {
    Create {
        id: String,
        name: String,
        frames: u32,
    },
    Rename {
        id: String,
        name: String,
    },
    Resize {
        id: String,
        frames: u32,
        #[serde(default)]
        scale_keys: bool,
        #[serde(default, deserialize_with = "crate::present")]
        plan: Option<String>,
    },
    FrameTime {
        id: String,
        operation: frame_time::TimeOperation,
        frame: u32,
        count: u32,
        plan: String,
    },
    Duplicate {
        id: String,
        into: String,
        name: String,
    },
    Reorder {
        id: String,
        index: usize,
    },
    Delete {
        id: String,
    },
    Edit {
        id: String,
        changes: Vec<Value>,
    },
}

impl SceneEdit {
    pub(crate) fn is_frame_time(&self) -> bool {
        matches!(self, Self::FrameTime { .. })
    }
}

#[derive(Serialize)]
struct SceneRow<'a> {
    id: &'a str,
    name: &'a str,
    instance: String,
    start: u32,
    end: u32,
    frames: u32,
    layers: usize,
}

fn instance_id(id: &str) -> String {
    format!("draw-scene-{id}")
}

impl DrawScenes {
    fn find(&self, id: &str) -> Result<usize, String> {
        self.order
            .iter()
            .position(|known| known == id)
            .ok_or_else(|| format!("Unknown Draw scene {id:?}"))
    }
}

impl Document {
    fn scene_rows(&self) -> Result<Vec<SceneRow<'_>>, String> {
        let Some(sequence) = &self.draw_scenes else {
            return Ok(vec![]);
        };
        let library = self.symbols_library()?;
        let mut start = 0_u32;
        sequence
            .order
            .iter()
            .map(|id| {
                let definition = library.find(id)?;
                let end = start
                    .checked_add(definition.frames)
                    .ok_or("Draw scene duration exceeds the timeline limit")?;
                let row = SceneRow {
                    id,
                    name: &definition.name,
                    instance: instance_id(id),
                    start,
                    end,
                    frames: definition.frames,
                    layers: definition.layers.len(),
                };
                start = end;
                Ok(row)
            })
            .collect()
    }

    /// Reads sequence order, editable content counts and the retained global clock.
    pub fn draw_scene_sequence(&self) -> Result<Value, String> {
        let rows = self.scene_rows()?;
        let scene_frames = rows.last().map_or(0, |row| row.end);
        let timeline_frames = self.timeline.map_or(0, |timeline| timeline.frames);
        let fps = self.symbol_fps();
        Ok(json!({
            "scenes": rows, "fps":fps, "scene_frames":scene_frames,
            "timeline_frames":timeline_frames,
            "initial_timeline_frames":self.draw_scenes.as_ref().map_or(timeline_frames, |seq| seq.initial_timeline_frames),
            "retained_tail_frames":timeline_frames.saturating_sub(scene_frames),
            "scene_seconds":f64::from(scene_frames)/fps,
            "timeline_seconds":f64::from(timeline_frames)/fps,
        }))
    }

    /// Computes a read-only seek target in the saved scene sequence.
    pub fn draw_scene_position(&self, id: &str, step: Option<&str>) -> Result<Value, String> {
        let rows = self.scene_rows()?;
        let sequence = self
            .draw_scenes
            .as_ref()
            .ok_or("Document has no Draw scenes")?;
        let origin = sequence.find(id)?;
        let index = match step {
            None => origin,
            Some("previous") => origin.saturating_sub(1),
            Some("next") => (origin + 1).min(rows.len() - 1),
            _ => return Err("Scene step must be previous or next".into()),
        };
        let mut row = json!(rows[index]);
        row["index"] = json!(index);
        row["moved"] = json!(index != origin);
        row["previous"] = json!(index.checked_sub(1).map(|i| rows[i].id));
        row["next"] = json!(rows.get(index + 1).map(|row| row.id));
        Ok(row)
    }

    pub(crate) fn validate_draw_scenes(&self) -> Result<(), String> {
        let Some(sequence) = &self.draw_scenes else {
            return Ok(());
        };
        if sequence.order.is_empty() || sequence.order.len() > MAX_DRAW_SCENES {
            return Err(format!(
                "Draw sequences require 1 to {MAX_DRAW_SCENES} scenes"
            ));
        }
        let timeline = self.require_timeline()?;
        if sequence.initial_timeline_frames > timeline.frames {
            return Err("Keep the original global clock when editing Draw scenes".into());
        }
        let mut seen = HashSet::new();
        for row in self.scene_rows()? {
            if !valid_id(row.id) || !seen.insert(row.id) {
                return Err("Draw scenes require distinct valid IDs".into());
            }
            let definition = self.symbols_library()?.find(row.id)?;
            if !definition.composition {
                return Err(format!("Draw scene {:?} must own a composition", row.id));
            }
            self.require_root_layer(
                &row.instance,
                "use a Draw scene as a stand-alone stage layer",
            )?;
            let layer = &self.layers[self.layer_index(&row.instance)?];
            let placed = layer.instance.as_ref().is_some_and(|instance| {
                instance.symbol == row.id
                    && instance.source_origin == Some(i64::from(row.start))
                    && instance.playback == Playback::Once
                    && instance.offset == 0
            });
            if !placed
                || layer.span.map(|span| (span.start, span.end)) != Some((row.start, row.end))
                || !layer.locked
                || !layer.visible
                || layer.name.as_deref() != Some(row.name)
                || (layer.x, layer.y, layer.width, layer.height, layer.opacity)
                    != (0.0, 0.0, definition.width, definition.height, 1.0)
                || layer.transform.is_some()
                || !layer.keyframes.is_empty()
                || self.expressions.contains_key(&row.instance)
            {
                return Err(format!(
                    "Use Draw scene controls to edit the owned placement {:?}",
                    row.instance
                ));
            }
        }
        Ok(())
    }

    fn add_scene_placement(&mut self, id: &str) -> Result<(), String> {
        let name = self.symbols_library()?.find(id)?.name.clone();
        let instance = Instance {
            symbol: id.into(),
            offset: 0,
            playback: Playback::Once,
            source_origin: Some(0),
        };
        let selection = self.selection.clone();
        self.append_instance(instance_id(id), instance, 0.0, 0.0, None)?;
        self.selection = selection;
        let mut layer = self.layers.pop().expect("appended scene placement");
        layer.name = Some(name);
        layer.locked = true;
        // Scene picture is a background below independently managed global layers.
        self.layers.insert(0, layer);
        Ok(())
    }

    fn scene_in_use(&self, id: &str) -> Result<bool, String> {
        let owned = instance_id(id);
        let used = |layer: &crate::Layer| {
            layer
                .instance
                .as_ref()
                .is_some_and(|instance| instance.symbol == id)
        };
        let library = self.symbols_library()?;
        Ok(self
            .layers
            .iter()
            .any(|layer| layer.id != owned && used(layer))
            || library.layers().any(used))
    }

    fn has_external_scene_time(&self, ids: &HashSet<&str>) -> bool {
        self.layers
            .iter()
            .any(|layer| !ids.contains(layer.id.as_str()))
            || self.audio.is_some()
            || self.captions.is_some()
            || self.multicam.is_some()
            || self.motion_scene.is_some()
            || self.episode.is_some()
            || !self.timeline_markers.is_empty()
            || self.sculpt_animation.is_some()
    }

    fn layout_draw_scenes(
        &mut self,
        old_scene_frames: u32,
        old_timeline_frames: u32,
        floor: u32,
    ) -> Result<(), String> {
        let layout: Vec<_> = self
            .scene_rows()?
            .into_iter()
            .map(|row| (row.instance, row.start, row.end))
            .collect();
        let ids: HashSet<_> = layout.iter().map(|(id, _, _)| id.as_str()).collect();
        let has_external_time = self.has_external_scene_time(&ids);
        let retained = if has_external_time || old_timeline_frames > old_scene_frames {
            old_timeline_frames
        } else {
            floor
        };
        let sequence_frames = layout.last().map_or(0, |(_, _, end)| *end);
        let clock = Timeline {
            fps: self.symbol_fps(),
            frames: sequence_frames.max(retained).max(1),
        };
        for (id, start, end) in layout {
            let index = self.layer_index(&id)?;
            let layer = &mut self.layers[index];
            layer.span = Some(LayerSpan { start, end });
            layer
                .instance
                .as_mut()
                .ok_or("Missing Draw scene instance")?
                .source_origin = Some(i64::from(start));
        }
        self.set_timeline(clock)?;
        self.validate_draw_scenes()
    }

    pub(crate) fn draw_scene_scope_for_shift(&self, id: &str) -> Result<Document, String> {
        self.draw_scenes
            .as_ref()
            .ok_or("Document has no Draw scenes")?
            .find(id)?;
        self.symbols_library()?.find(id)?.scope(self.symbol_fps())
    }

    fn apply_scene_timing(
        &mut self,
        id: &str,
        apply: impl FnOnce(&mut super::Definition),
    ) -> Result<(), String> {
        let old_frames = self.timeline.map_or(0, |timeline| timeline.frames);
        let old_scene_frames = self.scene_rows()?.last().map_or(0, |row| row.end);
        let floor = self
            .draw_scenes
            .as_ref()
            .ok_or("Document has no Draw scenes")?
            .initial_timeline_frames;
        let definition = self
            .symbols_mut()
            .definitions
            .get_mut(id)
            .ok_or("Missing Draw scene definition")?;
        apply(definition);
        self.layout_draw_scenes(old_scene_frames, old_frames, floor)?;
        self.validate_symbols()
    }

    pub(crate) fn edit_draw_scene(&mut self, edit: SceneEdit) -> Result<(), String> {
        if let SceneEdit::Edit { id, changes } = edit {
            self.draw_scenes
                .as_ref()
                .ok_or("Document has no Draw scenes")?
                .find(&id)?;
            return self.edit_composition(EditSymbol { id, changes });
        }
        if let SceneEdit::FrameTime {
            id,
            operation,
            frame,
            count,
            plan,
        } = edit
        {
            return self.commit_draw_frame_time(&id, operation, frame, count, &plan);
        }
        if let SceneEdit::Resize {
            ref id,
            frames,
            scale_keys,
            ref plan,
        } = edit
        {
            if scale_keys {
                let retime = self.plan_draw_stretch(id, frames)?;
                if plan.as_deref() != Some(retime.digest.as_str()) {
                    return Err(
                        "Review the current scene stretch preview before applying it.".into(),
                    );
                }
                return self.apply_scene_timing(id, |definition| retime.apply(definition, frames));
            }
            if plan.is_some() {
                return Err("A stretch plan requires scale_keys: true".into());
            }
        }
        let old_frames = self.timeline.map_or(0, |timeline| timeline.frames);
        let old_scene_frames = self.scene_rows()?.last().map_or(0, |row| row.end);
        let sequence = self.draw_scenes.get_or_insert_with(|| DrawScenes {
            order: vec![],
            initial_timeline_frames: old_frames,
        });
        let scene_clock_floor = sequence.initial_timeline_frames;
        match edit {
            SceneEdit::Create { id, name, frames } => {
                if sequence.order.len() >= MAX_DRAW_SCENES || !valid_id(&id) {
                    return Err(format!(
                        "Provide a valid ID within the {MAX_DRAW_SCENES}-scene limit"
                    ));
                }
                sequence.order.push(id.clone());
                self.add_symbol(
                    AddSymbol {
                        id: id.clone(),
                        name,
                        frames,
                        width: self.width,
                        height: self.height,
                        source: None,
                    },
                    true,
                )?;
                self.add_scene_placement(&id)?;
            }
            SceneEdit::Duplicate { id, into, name } => {
                let index = sequence.find(&id)?;
                if sequence.order.len() >= MAX_DRAW_SCENES || !valid_id(&into) {
                    return Err(format!(
                        "Provide a valid new ID within the {MAX_DRAW_SCENES}-scene limit"
                    ));
                }
                sequence.order.insert(index + 1, into.clone());
                let library = self.symbols_mut();
                if library.definitions.contains_key(&into) {
                    return Err(format!("Definition {into:?} already exists"));
                }
                let mut copy = library.find(&id)?.clone();
                copy.name = name;
                library.definitions.insert(into.clone(), copy);
                self.add_scene_placement(&into)?;
            }
            SceneEdit::Rename { id, name } => {
                sequence.find(&id)?;
                let index = self.layer_index(&instance_id(&id))?;
                self.layers[index].name = Some(name.clone());
                self.symbols_mut()
                    .definitions
                    .get_mut(&id)
                    .ok_or("Missing Draw scene definition")?
                    .name = name;
            }
            SceneEdit::Resize { id, frames, .. } => {
                sequence.find(&id)?;
                if self.scene_in_use(&id)? {
                    return Err(format!(
                        "Draw scene {id:?} is referenced outside its owned placement"
                    ));
                }
                self.symbols_mut()
                    .definitions
                    .get_mut(&id)
                    .ok_or("Missing Draw scene definition")?
                    .frames = frames;
            }
            SceneEdit::Reorder { id, index } => {
                let from = sequence.find(&id)?;
                if index >= sequence.order.len() {
                    return Err("Draw scene index is outside the sequence".into());
                }
                sequence.order.remove(from);
                sequence.order.insert(index, id);
            }
            SceneEdit::Delete { id } => {
                let index = sequence.find(&id)?;
                sequence.order.remove(index);
                if self.scene_in_use(&id)? {
                    return Err(format!(
                        "Draw scene {id:?} is referenced outside its owned placement"
                    ));
                }
                let owned = instance_id(&id);
                let layer = self.layer_index(&owned)?;
                self.layers.remove(layer);
                if self.selection.as_deref() == Some(owned.as_str()) {
                    self.selection = None;
                }
                self.remove_symbol(&id)?;
                if self
                    .draw_scenes
                    .as_ref()
                    .is_some_and(|sequence| sequence.order.is_empty())
                {
                    self.draw_scenes = None;
                }
            }
            SceneEdit::Edit { .. } | SceneEdit::FrameTime { .. } => {
                unreachable!("Scoped edits were handled before layout")
            }
        }
        self.layout_draw_scenes(old_scene_frames, old_frames, scene_clock_floor)?;
        self.validate_symbols()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn change(edit: Value) -> Value {
        json!({"op":"edit_draw_scene","edit":edit})
    }

    fn scene(doc: &mut Document, edit: Value) -> Result<(), String> {
        doc.edit(&[change(edit)])
    }

    fn color_at(doc: &Document, frame: u32, x: usize, y: usize) -> [u8; 4] {
        let bytes = doc
            .at_frame(frame)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        let start = (y * info.width as usize + x) * 4;
        data[start..start + 4].try_into().unwrap()
    }

    fn two_scenes() -> Document {
        let mut doc = Document::new(64, 48).unwrap();
        doc.edit(&[
            change(json!({"action":"create","id":"red","name":"Red signal","frames":3})),
            change(json!({"action":"edit","id":"red","changes":[
                {"op":"create","kind":"rectangle","id":"signal","x":0,"y":0,"width":16,"height":16,"fill":"#ab4738"},
                {"op":"set_key","id":"signal","frame":0,"x":0},
                {"op":"set_key","id":"signal","frame":2,"x":12}
            ]})),
            change(json!({"action":"create","id":"blue","name":"Blue signal","frames":4})),
            change(json!({"action":"edit","id":"blue","changes":[
                {"op":"create","kind":"rectangle","id":"signal","x":0,"y":0,"width":16,"height":16,"fill":"#335a9f"},
                {"op":"set_key","id":"signal","frame":0,"y":0},
                {"op":"set_key","id":"signal","frame":3,"y":12}
            ]})),
        ]).unwrap();
        doc
    }

    #[test]
    fn cut_boundaries_remap_only_scene_instances_and_keep_local_animation() {
        let mut doc = two_scenes();
        assert_eq!(doc.draw_scene_sequence().unwrap()["scene_frames"], 7);
        assert_eq!(
            doc.draw_scene_position("red", Some("next")).unwrap()["start"],
            3
        );
        assert_eq!(
            doc.draw_scene_position("blue", Some("next")).unwrap()["moved"],
            false
        );
        assert_eq!(color_at(&doc, 0, 4, 4), [171, 71, 56, 255]);
        assert_eq!(color_at(&doc, 2, 4, 4), [0, 0, 0, 0]);
        assert_eq!(color_at(&doc, 2, 13, 4), [171, 71, 56, 255]);
        assert_eq!(color_at(&doc, 3, 4, 4), [51, 90, 159, 255]);
        assert_eq!(color_at(&doc, 6, 4, 13), [51, 90, 159, 255]);

        scene(
            &mut doc,
            json!({"action":"duplicate","id":"red","into":"copy","name":"Copied signal"}),
        )
        .unwrap();
        scene(&mut doc, json!({"action":"reorder","id":"copy","index":2})).unwrap();
        scene(
            &mut doc,
            json!({"action":"edit","id":"copy","changes":[
                {"op":"set","id":"signal","fill":"#376d49"}
            ]}),
        )
        .unwrap();
        assert_eq!(doc.draw_scene_sequence().unwrap()["timeline_frames"], 10);
        assert_eq!(color_at(&doc, 0, 4, 4), [171, 71, 56, 255]);
        assert_eq!(color_at(&doc, 7, 4, 4), [55, 109, 73, 255]);
        assert_eq!(color_at(&doc, 9, 13, 4), [55, 109, 73, 255]);
        let bytes = serde_json::to_vec(&doc.view(false)).unwrap();
        let mut reopened: Document = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            reopened.draw_scene_sequence().unwrap(),
            doc.draw_scene_sequence().unwrap()
        );
        assert_eq!(color_at(&reopened, 9, 13, 4), [55, 109, 73, 255]);

        scene(&mut reopened, json!({"action":"delete","id":"red"})).unwrap();
        assert_eq!(
            reopened.draw_scene_sequence().unwrap()["timeline_frames"],
            7
        );
        assert_eq!(color_at(&reopened, 0, 4, 4), [51, 90, 159, 255]);
        assert_eq!(color_at(&reopened, 4, 4, 4), [55, 109, 73, 255]);
    }

    #[test]
    fn protected_dependencies_and_native_timing_fail_atomically() {
        let mut doc = two_scenes();
        doc.edit(&[
            json!({"op":"place_composition","id":"reference","composition":"red","start":4}),
        ])
        .unwrap();
        let before = doc.inspect();
        for edit in [
            json!({"action":"delete","id":"red"}),
            json!({"action":"resize","id":"red","frames":2}),
            json!({"action":"resize","id":"blue","frames":2}),
            json!({"action":"reorder","id":"blue","index":4}),
            json!({"action":"duplicate","id":"blue","into":"red","name":"Collision"}),
            json!({"action":"edit","id":"blue","changes":[{"op":"place_composition","composition":"blue","id":"loop","start":0}]}),
        ] {
            assert!(scene(&mut doc, edit).is_err());
            assert_eq!(doc.inspect(), before);
        }
        assert!(
            doc.edit(&[json!({"op":"set","id":"draw-scene-red","locked":false})])
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn an_explicit_empty_global_clock_survives_deleting_the_only_scene() {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":6}),
            change(json!({"action":"create","id":"only","name":"Only","frames":6})),
        ])
        .unwrap();
        scene(&mut doc, json!({"action":"delete","id":"only"})).unwrap();
        assert_eq!(doc.draw_scene_sequence().unwrap()["timeline_frames"], 6);
        assert_eq!(doc.draw_scene_sequence().unwrap()["scene_frames"], 0);
    }
}
