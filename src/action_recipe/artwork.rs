//! Typed, inert version-two artwork recipes. These never execute host actions.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, ProjectError, Shape, valid_hex_paint};

use super::{checked_symbol, invalid, numbered};

pub(super) const VERSION: u32 = 2;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    target: String,
    enabled: bool,
    edit: Edit,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Move { dx: f64, dy: f64 },
    Opacity { value: f64 },
    Fill { color: String },
    Stroke { color: String },
}

impl Step {
    pub(super) fn read_all(values: &[Value]) -> Result<Vec<Self>, ProjectError> {
        values.iter().enumerate().map(|(index, value)| {
            let step: Self = serde_json::from_value(value.clone()).map_err(|error| numbered(index,error))?;
            checked_symbol(&step.target).map_err(|error| numbered(index,error))?;
            let valid = match &step.edit {
                Edit::Move { dx,dy } => [dx,dy].into_iter().all(|n| n.is_finite() && n.abs() <= 100_000.0),
                Edit::Opacity { value } => (0.0..=1.0).contains(value),
                Edit::Fill { color } | Edit::Stroke { color } => color=="none" || valid_hex_paint(color),
            };
            if !valid {
                return Err(numbered(index,"use finite shifts within ±100,000 px, opacity from 0 to 1, or RGB hex/none paint"));
            }
            Ok(step)
        }).collect()
    }

    pub(super) fn targets(steps: &[Self]) -> Vec<String> {
        steps
            .iter()
            .filter(|step| step.enabled)
            .map(|step| step.target.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(super) fn operation(&self) -> String {
        let op = match self.edit {
            Edit::Move { .. } => "move",
            Edit::Opacity { .. } => "opacity",
            Edit::Fill { .. } => "fill",
            Edit::Stroke { .. } => "stroke",
        };
        if self.enabled {
            op.into()
        } else {
            format!("{op} (disabled)")
        }
    }

    pub(super) fn changes(
        steps: &[Self],
        document: &Document,
        targets: &BTreeMap<String, String>,
    ) -> Result<Vec<Value>, ProjectError> {
        if document.publication.is_some()
            || document.timeline.is_some()
            || document.tracks.is_some()
        {
            return Err(invalid(
                "Artwork recipes support ordinary static Draw and Canvas projects",
            ));
        }
        if targets.is_empty() {
            return Err(invalid(
                "Enable at least one recipe step to preview or replay",
            ));
        }
        let mut positions = BTreeMap::new();
        steps
            .iter()
            .enumerate()
            .filter(|(_, step)| step.enabled)
            .map(|(index, step)| {
                let id = &targets[&step.target];
                let mut row = || -> Result<Value, String> {
                    document.require_root_layer(id, "apply an artwork recipe to")?;
                    let layer = &document.layers[document.unlocked_index(id)?];
                    if !layer.visible
                        || layer.guide
                        || matches!(layer.kind, Shape::Raster)
                        || layer.typography.is_some()
                        || layer.instance.is_some()
                        || layer.envelope.is_some()
                        || layer.adjustment.is_some()
                        || !layer.effects.is_empty()
                        || layer.span.is_some()
                        || !layer.keyframes.is_empty()
                        || document.compounds.contains_key(id)
                        || document.components.clipboard_member(id)
                        || document.expressions.contains_key(id)
                        || document.motion_controlled_layer(id)
                        || document
                            .interactions
                            .iter()
                            .any(|interaction| interaction.id == *id)
                        || document.has_linked_audio(id)
                        || document.level_controls.contains_key(id)
                    {
                        return Err(format!(
                            "Target {id:?} must be a visible ordinary static vector layer"
                        ));
                    }
                    Ok(match &step.edit {
                        Edit::Move { dx, dy } => {
                            if layer.transform.is_some() {
                                return Err(format!(
                                    "Relative move requires an untransformed layer: {id:?}"
                                ));
                            }
                            let (x, y) = positions.entry(id).or_insert((layer.x, layer.y));
                            *x += dx;
                            *y += dy;
                            json!({"op":"move","id":id,"x":x,"y":y})
                        }
                        Edit::Opacity { value } => json!({"op":"set","id":id,"opacity":value}),
                        Edit::Fill { color } => {
                            if layer.gradient.is_some()
                                || layer.pattern.is_some()
                                || layer.fill_token.is_some()
                            {
                                return Err(format!(
                                    "Target {id:?} has a gradient, pattern or linked fill"
                                ));
                            }
                            json!({"op":"set","id":id,"fill":color})
                        }
                        Edit::Stroke { color } => {
                            if layer.stroke_token.is_some() {
                                return Err(format!("Target {id:?} has a linked stroke"));
                            }
                            json!({"op":"set","id":id,"stroke":color})
                        }
                    })
                };
                row().map_err(|error| numbered(index, error))
            })
            .collect()
    }
}
