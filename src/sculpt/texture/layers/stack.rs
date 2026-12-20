//! One atomic edit to a material tile's bottom-to-top texture layer stack.
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Document, Layer, SCULPT_TEXTURE_MAX_LAYERS, layer_limit, validate_id, validate_new};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextureStackEdit {
    material: String,
    tile: u32,
    layers: Vec<String>,
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Visibility { visible: bool },
    Move { index: usize },
    Duplicate { new_ids: Vec<String> },
    Remove,
}

struct Plan {
    index: usize,
    before: Vec<String>,
    stack: Vec<Layer>,
    selected: Vec<String>,
}

impl TextureStackEdit {
    fn plan(&self, doc: &Document) -> Result<Plan, String> {
        let index = doc.texture_slot_index(&self.material, self.tile)?;
        let mut stack = doc.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let before: Vec<_> = stack.iter().map(|layer| layer.id.clone()).collect();
        if self.layers.is_empty() || self.layers.len() > stack.len() {
            return Err("Select one or more existing texture layers".into());
        }
        let mut ids = BTreeSet::new();
        for id in &self.layers {
            validate_id(id)?;
            if !ids.insert(id.as_str()) {
                return Err(format!("Texture layer {id:?} was selected twice"));
            }
            if !before.contains(id) {
                return Err(format!("Unknown texture layer {id:?}"));
            }
        }
        let positions: Vec<_> = stack
            .iter()
            .enumerate()
            .filter_map(|(i, layer)| ids.contains(layer.id.as_str()).then_some(i))
            .collect();
        let mut selected: Vec<_> = positions.iter().map(|&i| before[i].clone()).collect();
        match &self.action {
            Action::Visibility { visible } => {
                if positions.iter().all(|&i| stack[i].visible == *visible) {
                    return Err("Selected texture layers already have that visibility".into());
                }
                for i in positions {
                    stack[i].visible = *visible;
                }
            }
            Action::Move { index } => {
                let start = positions[0];
                let end = start + positions.len();
                if positions.last() != Some(&(end - 1)) {
                    return Err("Moving a block requires consecutive texture layers".into());
                }
                if *index > stack.len() - positions.len() {
                    return Err("Destination is outside the final texture stack".into());
                }
                if *index == start {
                    return Err("The selected block is already at that position".into());
                }
                let block = stack.drain(start..end).collect::<Vec<_>>();
                stack.splice(*index..*index, block);
            }
            Action::Duplicate { new_ids } => {
                if new_ids.len() != positions.len() {
                    return Err("Provide one new texture layer ID per selected layer".into());
                }
                if stack.len() + new_ids.len() > SCULPT_TEXTURE_MAX_LAYERS {
                    return Err(layer_limit());
                }
                let names: BTreeMap<_, _> = self
                    .layers
                    .iter()
                    .map(String::as_str)
                    .zip(new_ids)
                    .collect();
                let mut seen = BTreeSet::new();
                let mut copies = Vec::with_capacity(positions.len());
                for &i in &positions {
                    let mut copy = stack[i].clone();
                    let name: String = copy.name.chars().take(123).chain(" copy".chars()).collect();
                    let id = names[copy.id.as_str()];
                    validate_new(&stack, id, &name)?;
                    if !seen.insert(id) {
                        return Err(format!("Duplicate new texture layer ID {id:?}"));
                    }
                    copy.id.clone_from(id);
                    copy.name = name;
                    copies.push(copy);
                }
                selected = copies.iter().map(|layer| layer.id.clone()).collect();
                let insert = positions[positions.len() - 1] + 1;
                stack.splice(insert..insert, copies);
            }
            Action::Remove => {
                if positions.len() == stack.len() {
                    return Err(
                        "Cannot remove every layer; the texture must retain at least one layer"
                            .into(),
                    );
                }
                let first = positions[0];
                stack.retain(|layer| !ids.contains(layer.id.as_str()));
                selected = vec![stack[first.min(stack.len() - 1)].id.clone()];
            }
        }
        Ok(Plan {
            index,
            before,
            stack,
            selected,
        })
    }
}

impl Document {
    pub(crate) fn edit_texture_stack(
        &mut self,
        edit: &TextureStackEdit,
        work: &mut u64,
    ) -> Result<(), String> {
        let plan = edit.plan(self)?;
        self.publish_stack(plan.index, plan.stack, work)
    }

    /// Rehearses the full native edit against a private snapshot and reports the resulting order.
    pub fn preview_texture_stack(&self, request: &Value) -> Result<Value, String> {
        let edit: TextureStackEdit = serde_json::from_value(request.clone())
            .map_err(|error| format!("Invalid texture stack edit: {error}"))?;
        let plan = edit.plan(self)?;
        let mut candidate = self.clone();
        let mut work = 0;
        candidate.publish_stack(plan.index, plan.stack, &mut work)?;
        candidate.validate()?;
        let mut report = candidate.texture_stack_state(&edit.material, edit.tile)?;
        report["before_ids"] = json!(plan.before);
        report["selected_after"] = json!(plan.selected);
        Ok(report)
    }

    /// Lists IDs and retained capabilities of one material tile, in composition order.
    pub fn texture_stack_state(&self, material: &str, tile: u32) -> Result<Value, String> {
        let index = self.texture_slot_index(material, tile)?;
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        let stack = texture.stack();
        Ok(json!({
            "material":material, "tile":tile, "order":"bottom_to_top", "composite":texture.asset,
            "after_ids":stack.iter().map(|layer| &layer.id).collect::<Vec<_>>(),
            "layers":stack.iter().map(|layer| json!({
                "id":layer.id, "name":layer.name, "visible":layer.visible, "opacity":layer.opacity,
                "blend":layer.blend, "mask":layer.mask.is_some(), "roughness":layer.roughness.is_some(),
                "metallic":layer.metallic.is_some(), "decal":layer.decal.is_some(), "channel_mix":layer.channel_mix
            })).collect::<Vec<_>>()
        }))
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};

    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::from_obj(
            b"o Test\nusemtl Card\nv -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/4/1\n",
        ).unwrap();
        doc.edit(&[
            json!({"op":"create_texture","material":"Card","tile":1001,"width":8,"height":8,"background":"#a93223"}),
            json!({"op":"add_texture_layer","material":"Card","tile":1001,"layer":"ink","background":"#2050ac"}),
            json!({"op":"add_texture_mask","material":"Card","tile":1001,"layer":"ink","background":"white"}),
            json!({"op":"fill_texture_channel","material":"Card","tile":1001,"layer":"ink","channel":"roughness","value":0.33}),
            json!({"op":"fill_texture_channel","material":"Card","tile":1001,"layer":"ink","channel":"metallic","value":0.15}),
            json!({"op":"add_texture_layer","material":"Card","tile":1001,"layer":"sage","background":"#448e63"}),
            json!({"op":"add_texture_layer","material":"Card","tile":1001,"layer":"sun","background":"#b49344"}),
        ]).unwrap();
        doc
    }

    fn spec(layers: Value, action: Value) -> Value {
        json!({"material":"Card","tile":1001,"layers":layers,"action":action})
    }

    fn apply(doc: &mut Document, edit: Value) {
        let preview = doc.preview_texture_stack(&edit).unwrap();
        doc.edit(&[json!({"op":"edit_texture_stack","edit":edit})])
            .unwrap();
        let saved = doc.texture_stack_state("Card", 1001).unwrap();
        for key in ["after_ids", "layers", "composite"] {
            assert_eq!(saved[key], preview[key], "{key}");
        }
    }

    #[test]
    fn move_duplicate_and_remove_retain_layer_planes_and_mask() {
        let mut doc = fixture();
        let initial = doc.inspect();
        let selected = json!(["sage", "ink"]);
        let action = spec(selected.clone(), json!({"kind":"move","index":2}));
        let reviewed = doc.preview_texture_stack(&action).unwrap();
        assert_eq!(
            reviewed["before_ids"],
            json!(["base", "ink", "sage", "sun"])
        );
        assert_eq!(reviewed["after_ids"], json!(["base", "sun", "ink", "sage"]));
        assert_eq!(initial, doc.inspect());
        apply(&mut doc, action);
        apply(
            &mut doc,
            spec(
                selected.clone(),
                json!({"kind":"visibility","visible":false}),
            ),
        );
        let encoded = doc.texture_png("Card", 1001).unwrap().to_vec();
        apply(
            &mut doc,
            spec(
                selected.clone(),
                json!({"kind":"duplicate","new_ids":["sage-2","ink-2"]}),
            ),
        );
        assert_eq!(doc.texture_png("Card", 1001).unwrap(), encoded);
        let view = doc.inspect();
        let layers = view["sculpt"]["textures"][0]["layers"].as_array().unwrap();
        let original = layers.iter().find(|layer| layer["id"] == "ink").unwrap();
        let duplicate = layers.iter().find(|layer| layer["id"] == "ink-2").unwrap();
        for key in [
            "asset",
            "opacity",
            "blend",
            "mask",
            "roughness",
            "metallic",
            "visible",
        ] {
            assert_eq!(original[key], duplicate[key], "{key}");
        }
        apply(&mut doc, spec(selected, json!({"kind":"remove"})));
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.texture_png("Card", 1001).unwrap(), encoded);
        assert_eq!(
            reopened.texture_stack_state("Card", 1001).unwrap()["after_ids"],
            json!(["base", "sun", "ink-2", "sage-2"])
        );
    }

    #[test]
    fn duplicate_decal_retains_editable_source_and_mask() {
        let mut doc = fixture();
        let image =
            crate::raster::encode_image(2, 1, vec![80, 160, 50, 255, 20, 80, 150, 192]).unwrap();
        doc.edit(&[
            json!({"op":"edit_texture_decal","edit":{"action":"add","layer":"leaf","material":"Card","tile":1001,
                "source_png":STANDARD.encode(&*image.png),
                "projector":{"center":[0.0,0.0,0.0],"normal":[0.0,0.0,1.0],"up":[0.0,1.0,0.0],
                    "size":[1.0,0.8],"roll":0.0,"depth":0.2}}}),
            json!({"op":"add_texture_mask","material":"Card","tile":1001,"layer":"leaf","background":"white"}),
        ]).unwrap();
        let before = doc.sculpt_texture_decals().unwrap()["decals"][0].clone();
        apply(
            &mut doc,
            spec(
                json!(["leaf"]),
                json!({"kind":"duplicate","new_ids":["leaf-2"]}),
            ),
        );
        apply(&mut doc, spec(json!(["leaf"]), json!({"kind":"remove"})));
        let after = doc.sculpt_texture_decals().unwrap()["decals"][0].clone();
        assert_eq!(after["layer"], "leaf-2");
        for key in ["source", "mask", "mesh", "projector", "asset"] {
            assert_eq!(before[key], after[key], "{key}");
        }
    }

    #[test]
    fn bad_edits_fail_before_publishing_any_layer() {
        let mut doc = fixture();
        let before = doc.inspect();
        for edit in [
            spec(json!([]), json!({"kind":"remove"})),
            spec(
                json!(["base", "ink", "sage", "sun"]),
                json!({"kind":"remove"}),
            ),
            spec(json!(["base", "sage"]), json!({"kind":"move","index":1})),
            spec(json!(["ink", "sage"]), json!({"kind":"move","index":3})),
            spec(
                json!(["base", "base"]),
                json!({"kind":"visibility","visible":false}),
            ),
            spec(json!(["base"]), json!({"kind":"visibility","visible":true})),
            spec(
                json!(["base"]),
                json!({"kind":"duplicate","new_ids":["ink"]}),
            ),
            spec(
                json!(["ink", "sage"]),
                json!({"kind":"duplicate","new_ids":["copy","copy"]}),
            ),
        ] {
            assert!(doc.preview_texture_stack(&edit).is_err());
            assert!(
                doc.edit(&[json!({"op":"edit_texture_stack","edit":edit})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        let additions = (4..16).map(|i| json!({
            "op":"add_texture_layer","material":"Card","tile":1001,"layer":format!("extra-{i}"),
        })).collect::<Vec<_>>();
        doc.edit(&additions).unwrap();
        assert!(
            doc.preview_texture_stack(&spec(
                json!(["ink"]),
                json!({
                    "kind":"duplicate","new_ids":["ink-copy"]
                })
            ))
            .unwrap_err()
            .contains("16")
        );
    }
}
