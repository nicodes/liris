use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, valid_layer_id};

use super::{MAX_POSITION, coordinate};

pub(crate) const MAX_MASK_SHAPES: usize = 8;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Shape {
    Rectangle,
    Ellipse,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    Add,
    Subtract,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item {
    id: String,
    pub(super) shape: Shape,
    pub(super) mode: Mode,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

pub(super) fn validate(items: &[Item]) -> Result<(), String> {
    if items.len() > MAX_MASK_SHAPES {
        return Err(format!(
            "A layer mask stack supports at most {MAX_MASK_SHAPES} shapes"
        ));
    }
    let mut ids = HashSet::new();
    for item in items {
        if !valid_layer_id(&item.id) || !ids.insert(item.id.as_str()) {
            return Err("Layer mask shapes require distinct valid IDs".into());
        }
        if !coordinate(item.x)
            || !coordinate(item.y)
            || !(0.0..=MAX_POSITION).contains(&item.width)
            || !(0.0..=MAX_POSITION).contains(&item.height)
            || item.width == 0.0
            || item.height == 0.0
        {
            return Err(format!(
                "Layer mask {:?} needs finite local coordinates and positive dimensions up to {MAX_POSITION} px",
                item.id
            ));
        }
    }
    Ok(())
}

impl Document {
    /// Reads static editable mask shapes in their compositing order.
    pub fn read_layer_masks(&self, layer: &str) -> Result<Value, String> {
        self.require_timeline()?;
        self.require_picture(layer, "motion effects")?;
        let effects = self
            .motion_scene
            .as_deref()
            .and_then(|scene| scene.layers.get(layer));
        Ok(json!({
            "layer":layer,"shapes":effects.map_or(&[][..],|effects|effects.shape_masks.as_slice()),
            "keyed_mask":effects.is_some_and(|effects|!effects.mask.is_empty()),
            "matte":effects.is_some_and(|effects|effects.matte.is_some()),
            "coordinate_space":"pixels from the top left of a layer, or from the origin of a group or composition",
            "initial_coverage":"Add first starts transparent. Subtract first starts with the whole picture.",
        }))
    }

    /// Renders a draft shape stack at a frame without changing the saved document.
    pub fn preview_layer_masks(
        &self,
        layer: &str,
        shapes: Value,
        frame: u32,
    ) -> Result<Vec<u8>, String> {
        let shapes: Vec<Item> = serde_json::from_value(shapes)
            .map_err(|error| format!("Invalid layer mask shapes: {error}"))?;
        validate(&shapes)?;
        self.require_timeline()?;
        self.require_picture(layer, "motion effects")?;
        let saved = self
            .motion_scene
            .as_deref()
            .and_then(|scene| scene.layers.get(layer))
            .map_or(&[][..], |effects| effects.shape_masks.as_slice());
        let mut trial = self.clone();
        if saved != shapes {
            trial.edit(&[json!({"op":"edit_motion","edit":{"kind":"set_mask_stack","layer":layer,"shapes":shapes}})])?;
        }
        trial.at_frame(frame)?.render_png(None, 1, None)
    }
}
