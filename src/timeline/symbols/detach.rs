use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Document, Group, Layer, Shape};

use super::expand::{group_from_instance, instance_transform};

const MAX_PREVIEW_PIXELS: f64 = 4_194_304.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DetachSymbol {
    pub(crate) id: String,
}

struct DetachedSymbol {
    index: usize,
    group: Group,
    layers: Vec<Layer>,
    report: Value,
}

impl Document {
    /// Describes the editable group and source-to-child ID mapping at the saved revision.
    pub fn preview_detach_symbol(&self, id: &str) -> Result<Value, String> {
        Ok(self.plan_detach_symbol(id)?.report)
    }

    /// Renders an exact PNG of the reviewed stage when the replacement pixels agree.
    pub fn render_detach_symbol_preview(&self, id: &str) -> Result<(Vec<u8>, Value), String> {
        let report = self.preview_detach_symbol(id)?;
        if self.width * self.height > MAX_PREVIEW_PIXELS {
            return Err("The stage is too large for a detach image preview; review the editable group plan instead".into());
        }
        let render = |document: &Self| {
            if document.timeline.is_some() {
                document.at_frame(0)?.render_png(None, 1, None)
            } else {
                document.render_png(None, 1, None)
            }
        };
        let before = render(self)?;
        let mut proposed = self.clone();
        proposed.edit(&[json!({"op":"detach_symbol","id":id})])?;
        let after = render(&proposed)?;
        if before != after {
            return Err("The proposed symbol detach changes the sampled stage image".into());
        }
        Ok((after, report))
    }

    pub(crate) fn detach_symbol(&mut self, args: DetachSymbol) -> Result<(), String> {
        let plan = self.plan_detach_symbol(&args.id)?;
        if self.selection.as_ref() == Some(&plan.group.id) {
            self.selection = plan.layers.last().map(|layer| layer.id.clone());
        }
        self.layers.splice(plan.index..=plan.index, plan.layers);
        self.groups.push(plan.group);
        self.validate_hierarchy()
    }

    fn plan_detach_symbol(&self, id: &str) -> Result<DetachedSymbol, String> {
        let id = self.resolve_selection(id)?;
        self.require_root_layer(id, "detach the symbol from")?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        let instance = layer
            .instance
            .as_ref()
            .filter(|instance| instance.source_origin.is_none())
            .ok_or("Choose a Draw graphic symbol instance on the stage")?;
        let definition = self.symbols_library()?.lookup(instance)?;
        if definition.composition
            || definition.frames != 1
            || layer.span.is_some()
            || !layer.keyframes.is_empty()
            || self.draw_scenes.is_some()
        {
            return Err("Detach supports a static one-frame graphic symbol on the ordinary Draw stage. Animation, timed instances, compositions and scene sequences require the live link.".into());
        }
        if !layer.visible
            || layer.opacity == 0.0
            || !is_plain(layer)
            || layer.editorial_label.is_some()
        {
            return Err("Detach requires a visible symbol instance without effects, guides, adjustments or editorial labels".into());
        }
        if definition.layers.is_empty() || !definition.groups.is_empty() {
            return Err(
                "Detach supports a nonempty flat vector definition without nested groups".into(),
            );
        }
        if self.components.clipboard_member(id)
            || self.component_incompatible_compound_node(id)
            || self.has_linked_audio(id)
            || self.motion_controlled_layer(id)
            || self.expressions.contains_key(id)
            || self.motion_scene.is_some()
            || self.multicam.is_some()
            || self.draw_perspective.is_some()
            || self.publication.is_some()
            || !self.layer_comps.is_empty()
            || self.tracks.is_some()
            || self.interactions.iter().any(|interaction| {
                interaction.id == id
                    || interaction.target.as_deref() == Some(id)
                    || interaction.else_target.as_deref() == Some(id)
            })
        {
            return Err("Detach cannot preserve saved layer-only references, tracks, layer comps, perspective or interactions for the new group".into());
        }
        for child in &definition.layers {
            if child.instance.is_some()
                || !is_plain(child)
                || child.span.is_some()
                || !child.keyframes.is_empty()
                || child.locked
                || child.track_locked
                || child.raster.is_some()
                || child.typography.is_some()
                || matches!(child.kind, Shape::Raster)
            {
                return Err(format!(
                    "Detach cannot preserve nested, animated, protected or effected artwork {:?}",
                    child.id
                ));
            }
        }
        let transform = instance_transform(layer, definition)?;
        let mut used: HashSet<_> = self
            .layers
            .iter()
            .map(|item| item.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        let mut layers = Vec::with_capacity(definition.layers.len());
        let mut mappings = Vec::with_capacity(definition.layers.len());
        for (offset, source) in definition.layers.iter().enumerate() {
            let mut child = source.clone();
            child.id = child_id(id, offset + 1, &mut used);
            if child.name.is_none() {
                child.name = Some(source.id.clone());
            }
            mappings.push(json!({"source":source.id,"id":child.id,"visible":child.visible}));
            layers.push(child);
        }
        let others = self
            .layers
            .iter()
            .filter(|item| {
                item.id != id
                    && item
                        .instance
                        .as_ref()
                        .is_some_and(|other| other.symbol == instance.symbol)
            })
            .count();
        let group = group_from_instance(
            layer.clone(),
            layers.iter().map(|child| child.id.clone()).collect(),
            transform,
            None,
        );
        let report = json!({
            "instance":id, "symbol":instance.symbol, "group":group.id,
            "children":mappings, "other_stage_instances":others,
            "placement":transform, "opacity":group.opacity,"blend":group.blend,
            "stack_index":index,"preview_frame":0, "png_preview_available":self.width * self.height <= MAX_PREVIEW_PIXELS
        });
        Ok(DetachedSymbol {
            index,
            group,
            layers,
            report,
        })
    }
}

fn is_plain(layer: &Layer) -> bool {
    layer.effects.is_empty()
        && layer.pattern.is_none()
        && layer.envelope.is_none()
        && layer.adjustment.is_none()
        && !layer.guide
        && !layer.keep_area
}

fn child_id(instance: &str, offset: usize, used: &mut HashSet<String>) -> String {
    let prefix = instance.chars().take(64).collect::<String>();
    let base = format!("{prefix}-art-{offset}");
    let mut id = base.clone();
    let mut serial = 1;
    while !used.insert(id.clone()) {
        id = format!("{base}-{serial}");
        serial += 1;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> Document {
        let mut document = Document::new(120, 80).unwrap();
        document.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":4}),
            json!({"op":"add_symbol","id":"panel","name":"Panel","width":44,"height":30,"frames":1}),
            json!({"op":"edit_symbol","id":"panel","changes":[
                {"op":"create","kind":"rectangle","id":"base","x":0,"y":0,"width":44,"height":30,"fill":"#348b83"},
                {"op":"create","kind":"ellipse","id":"rivets","x":8,"y":6,"width":14,"height":14,"fill":"#e7784d"}
            ]}),
            json!({"op":"place_symbol","id":"first","symbol":"panel","x":12,"y":10}),
            json!({"op":"create","kind":"rectangle","id":"second-art-1","x":64,"y":20,"width":42,"height":40,"fill":"#666666"}),
            json!({"op":"place_symbol","id":"second","symbol":"panel","x":66,"y":26}),
            json!({"op":"set","id":"second","width":38,"opacity":0.8}),
            json!({"op":"transform","id":"second","matrix":[1.0,0.15,0.05,0.9,-3.0,2.0]}),
        ]).unwrap();
        document
    }

    #[test]
    fn detach_keeps_transformed_pixels_sibling_and_stack_after_reopen() {
        let mut document = stage();
        let (expected, plan) = document.render_detach_symbol_preview("second").unwrap();
        assert_eq!(plan["children"][0]["id"], "second-art-1-1");
        assert_eq!(plan["other_stage_instances"], 1);
        document
            .edit(&[json!({"op":"detach_symbol","id":"@selection"})])
            .unwrap();
        let data = serde_json::to_vec(&document).unwrap();
        let mut document: Document = serde_json::from_slice(&data).unwrap();
        assert_eq!(
            document
                .at_frame(3)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            expected
        );
        assert_eq!(document.read_symbols()["instances"][0]["id"], "first");
        assert_eq!(document.selection.as_deref(), Some("second-art-2"));
        document
            .edit(&[json!({"op":"edit_symbol","id":"panel","changes":[
                {"op":"set","id":"base","fill":"#911919"}
            ]})])
            .unwrap();
        assert_eq!(
            document
                .layers
                .iter()
                .find(|layer| layer.id == "second-art-1-1")
                .unwrap()
                .fill,
            "#348b83"
        );
        assert_ne!(
            document
                .at_frame(3)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            expected
        );
    }

    #[test]
    fn unsupported_symbol_conditions_refuse_atomically() {
        for edits in [
            vec![json!({"op":"set","id":"second","locked":true})],
            vec![json!({"op":"set","id":"second","visible":false})],
            vec![json!({"op":"set_symbol","id":"panel","frames":2})],
            vec![json!({"op":"set_span","id":"second","start":1,"end":4})],
            vec![json!({"op":"group","id":"parent","members":["first","second"]})],
            vec![json!({"op":"edit_symbol","id":"panel","changes":[
                {"op":"group","id":"pair","members":["base","rivets"]}
            ]})],
            vec![
                json!({"op":"add_symbol","id":"nested","name":"Nested","width":10,"height":10,"frames":1}),
                json!({"op":"edit_symbol","id":"panel","changes":[
                    {"op":"place_symbol","id":"nested-instance","symbol":"nested","x":1,"y":1}
                ]}),
            ],
        ] {
            let mut document = stage();
            document.edit(&edits).unwrap();
            let baseline = serde_json::to_vec(&document).unwrap();
            assert!(document.preview_detach_symbol("second").is_err());
            assert!(
                document
                    .edit(&[json!({"op":"detach_symbol","id":"second"})])
                    .is_err()
            );
            assert_eq!(serde_json::to_vec(&document).unwrap(), baseline);
        }
    }
}
