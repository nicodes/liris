use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Layer, MAX_LAYERS, checked_color, checked_id, checked_name};

const MAX_STATES: usize = 32;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct LayerStates(BTreeMap<String, SavedState>);

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedState {
    name: String,
    layers: Vec<CapturedLayer>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CapturedLayer {
    id: String,
    name: String,
    appearance: Appearance,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removed: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Appearance {
    visible: bool,
    locked: bool,
    color: String,
}

impl From<&Layer> for Appearance {
    fn from(layer: &Layer) -> Self {
        Self {
            visible: layer.visible,
            locked: layer.locked,
            color: layer.color.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum LayerStateEdit {
    Save {
        id: String,
        name: String,
        #[serde(default)]
        replace: bool,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    Restore {
        id: String,
    },
}

struct RestorePlan {
    changes: Vec<(usize, Appearance)>,
    report: Value,
}

impl LayerStates {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn summary(&self) -> Value {
        let rows = self
            .0
            .iter()
            .map(|(id, state)| {
                json!({
                    "id":id,"name":state.name,"layers":state.layers.len(),
                    "removed":state.layers.iter().filter(|layer| layer.removed).count(),
                })
            })
            .collect::<Vec<_>>();
        json!({"maximum":MAX_STATES,"states":rows})
    }

    fn get(&self, id: &str) -> Result<&SavedState, String> {
        self.0
            .get(id)
            .ok_or_else(|| format!("Unknown sketch layer state {id:?}"))
    }

    fn name_key(name: &str) -> String {
        name.trim().to_lowercase()
    }

    fn available_name(&self, id: &str, name: &str) -> Result<(), String> {
        checked_name(name)?;
        if self.0.iter().any(|(other, state)| {
            other != id && Self::name_key(&state.name) == Self::name_key(name)
        }) {
            return Err(format!(
                "A sketch layer state already uses the name {name:?}"
            ));
        }
        Ok(())
    }

    pub(super) fn validate(&self, current: &[Layer]) -> Result<(), String> {
        if self.0.len() > MAX_STATES {
            return Err(format!(
                "A sketch supports at most {MAX_STATES} saved layer states"
            ));
        }
        let live_ids: BTreeSet<_> = current.iter().map(|layer| layer.id.as_str()).collect();
        let mut names = BTreeSet::new();
        for (id, state) in &self.0 {
            checked_id(id)?;
            checked_name(&state.name)?;
            if !names.insert(Self::name_key(&state.name))
                || state.layers.is_empty()
                || state.layers.len() > MAX_LAYERS
            {
                return Err("Invalid layer state name or layer count".into());
            }
            let mut ids = BTreeSet::new();
            for item in &state.layers {
                checked_id(&item.id)?;
                checked_name(&item.name)?;
                checked_color(&item.appearance.color)?;
                if !ids.insert(item.id.as_str())
                    || !item.removed && !live_ids.contains(item.id.as_str())
                {
                    return Err(
                        "A sketch layer state contains a duplicated or untracked layer ID".into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn removed(&mut self, id: &str) {
        for state in self.0.values_mut() {
            if let Some(layer) = state.layers.iter_mut().find(|layer| layer.id == id) {
                layer.removed = true;
            }
        }
    }

    fn plan(&self, id: &str, current: &[Layer]) -> Result<RestorePlan, String> {
        let state = self.get(id)?;
        let live: BTreeMap<_, _> = state
            .layers
            .iter()
            .filter(|layer| !layer.removed)
            .map(|layer| (layer.id.as_str(), layer))
            .collect();
        let mut changes = Vec::new();
        let mut touched = Vec::new();
        let mut new = Vec::new();
        for (index, layer) in current.iter().enumerate() {
            if let Some(saved) = live.get(layer.id.as_str()) {
                let before = Appearance::from(layer);
                if before != saved.appearance {
                    touched.push(json!({"id":layer.id,"name":layer.name,"before":before,"after":saved.appearance}));
                    changes.push((index, saved.appearance.clone()));
                }
            } else {
                new.push(json!({"id":layer.id,"name":layer.name}));
            }
        }
        let missing: Vec<_> = state
            .layers
            .iter()
            .filter(|layer| layer.removed)
            .map(|layer| json!({"id":layer.id,"name":layer.name}))
            .collect();
        Ok(RestorePlan {
            report: json!({
                "id":id,"name":state.name,"changed":!changes.is_empty(),
                "changes":touched,"missing":missing,"new":new,"matched":live.len(),
            }),
            changes,
        })
    }

    pub(super) fn edit(
        &mut self,
        current: &mut [Layer],
        edit: LayerStateEdit,
    ) -> Result<(), String> {
        match edit {
            LayerStateEdit::Save { id, name, replace } => {
                checked_id(&id)?;
                self.available_name(&id, &name)?;
                if self.0.contains_key(&id) {
                    if !replace {
                        return Err("That sketch layer state ID is already saved. Use explicit replacement to update it".into());
                    }
                } else if replace {
                    return Err("Choose an existing sketch layer state to replace".into());
                } else if self.0.len() == MAX_STATES {
                    return Err(format!(
                        "A sketch supports at most {MAX_STATES} saved layer states"
                    ));
                }
                let state = SavedState {
                    name: name.trim().into(),
                    layers: current
                        .iter()
                        .map(|layer| CapturedLayer {
                            id: layer.id.clone(),
                            name: layer.name.clone(),
                            appearance: Appearance::from(layer),
                            removed: false,
                        })
                        .collect(),
                };
                if self.0.get(&id) == Some(&state) {
                    return Err("The sketch layer state already matches this capture".into());
                }
                self.0.insert(id, state);
            }
            LayerStateEdit::Rename { id, name } => {
                self.available_name(&id, &name)?;
                let state = self.0.get_mut(&id).ok_or("Unknown sketch layer state")?;
                if state.name == name.trim() {
                    return Err("The sketch layer state already uses this name".into());
                }
                state.name = name.trim().into();
            }
            LayerStateEdit::Delete { id } => {
                if self.0.remove(&id).is_none() {
                    return Err("Unknown sketch layer state".into());
                }
            }
            LayerStateEdit::Restore { id } => {
                let plan = self.plan(&id, current)?;
                if plan.changes.is_empty() {
                    return Err("The available sketch layers already match this state".into());
                }
                for (index, saved) in plan.changes {
                    let layer = &mut current[index];
                    layer.visible = saved.visible;
                    layer.locked = saved.locked;
                    layer.color = saved.color;
                }
            }
        }
        Ok(())
    }
}

impl Document {
    pub fn read_sketch_layer_states(&self) -> Result<Value, String> {
        let states = &self.sketch()?.layer_states;
        Ok(
            json!({"maximum":MAX_STATES,"states":states.0.iter().map(|(id,state)| {
            json!({"id":id,"name":state.name,"layers":state.layers})
        }).collect::<Vec<_>>() }),
        )
    }

    pub fn preview_sketch_layer_state(&self, id: &str) -> Result<Value, String> {
        let sketch = self.sketch()?;
        sketch
            .layer_states
            .plan(id, &sketch.layers)
            .map(|plan| plan.report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SketchUnit;

    fn sketch(edit: Value) -> Value {
        json!({"op":"edit_sketch","edit":edit})
    }

    fn state(edit: Value) -> Value {
        sketch(json!({"action":"layer_state","edit":edit}))
    }

    #[test]
    fn restore_keeps_geometry_and_distinguishes_a_recreated_layer() {
        let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
        doc.edit(&[
            sketch(json!({"action":"add_layer","id":"guides","name":"Guides","color":"#278761"})),
            sketch(json!({"action":"add_layer","id":"empty","name":"Original empty layer"})),
            sketch(
                json!({"action":"add_entity","id":"part","layer":"drawing","geometry":{
                    "kind":"rectangle","origin":[1,2],"width":27,"height":12
                }}),
            ),
            sketch(
                json!({"action":"add_entity","id":"guide","layer":"guides","geometry":{
                    "kind":"line","from":[-5,4],"to":[35,4]
                }}),
            ),
            sketch(json!({"action":"set_layer","id":"drawing","locked":true})),
            sketch(json!({"action":"set_layer","id":"guides","visible":false})),
            sketch(json!({"action":"detail","edit":{"action":"set_plot","spec":{"paper":"a4","scale":2}}})),
            state(json!({"action":"save","id":"issue","name":"Issue drawing"})),
        ])
        .unwrap();
        let appearance = doc.export_sketch_plot_svg().unwrap();
        let geometry = doc.sketch_state().unwrap()["entities"].clone();
        doc.edit(&[
            sketch(json!({"action":"set_layer","id":"drawing","name":"Renamed drawing","color":"#d72235","locked":false})),
            sketch(json!({"action":"set_layer","id":"guides","visible":true})),
            sketch(json!({"action":"remove","kind":"layer","id":"empty"})),
            sketch(json!({"action":"add_layer","id":"empty","name":"New empty layer","color":"#e79413"})),
            state(json!({"action":"rename","id":"issue","name":"Final issue"})),
        ]).unwrap();
        let review = state(json!({"action":"restore","id":"issue"}));
        let before = serde_json::to_vec(&doc).unwrap();
        let proposed = doc.preview_edit(review.clone()).unwrap();
        assert_eq!(proposed["name"], "Final issue");
        assert_eq!(proposed["matched"], 2);
        assert_eq!(proposed["changes"].as_array().unwrap().len(), 2);
        assert_eq!(
            proposed["missing"],
            json!([{"id":"empty","name":"Original empty layer"}])
        );
        assert_eq!(
            proposed["new"],
            json!([{"id":"empty","name":"New empty layer"}])
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
        assert_eq!(
            serde_json::from_slice::<Document>(&before)
                .unwrap()
                .preview_edit(review.clone())
                .unwrap(),
            proposed
        );
        assert_ne!(doc.export_sketch_plot_svg().unwrap(), appearance);
        doc.edit(&[review]).unwrap();
        let restored = doc.sketch_state().unwrap();
        assert_eq!(restored["layers"][0]["name"], "Renamed drawing");
        assert_eq!(restored["layers"][2]["color"], "#e79413");
        assert_eq!(restored["entities"], geometry);
        assert_eq!(doc.export_sketch_plot_svg().unwrap(), appearance);
        assert!(
            doc.edit(&[sketch(
                json!({"action":"set_entity","id":"part","geometry":{
                    "kind":"rectangle","origin":[10,12],"width":27,"height":12
                }})
            )])
            .unwrap_err()
            .contains("locked")
        );
    }

    #[test]
    fn state_management_is_atomic_and_does_not_change_layer_appearance() {
        let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
        let before = doc.sketch_state().unwrap()["layers"].clone();
        let saved = state(json!({"action":"save","id":"working","name":"Working"}));
        doc.edit(std::slice::from_ref(&saved)).unwrap();
        let current = serde_json::to_vec(&doc).unwrap();
        for rejected in [
            saved,
            state(json!({"action":"save","id":"another","name":" working "})),
            state(json!({"action":"save","id":"typo","name":"Typo","replace":true})),
            state(json!({"action":"restore","id":"working"})),
        ] {
            assert!(doc.edit(&[rejected]).is_err());
            assert_eq!(serde_json::to_vec(&doc).unwrap(), current);
        }
        doc.edit(&[state(json!({"action":"delete","id":"working"}))])
            .unwrap();
        assert_eq!(doc.read_sketch_layer_states().unwrap()["states"], json!([]));
        assert_eq!(doc.sketch_state().unwrap()["layers"], before);
        assert!(doc.sketch_state().unwrap().get("layer_states").is_none());
    }
}
