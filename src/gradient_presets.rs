use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Document, Layer, Matrix, Shape, bounds,
    gradient::{Gradient, Spread, Stop, Units},
    presentation, valid_layer_id,
};

pub const MAX_GRADIENT_PRESETS: usize = 32;
pub const GRADIENT_PRESET_MAX_BYTES: usize = 512 * 1024;

fn one() -> u16 {
    1
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Linear,
    Radial,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Paint {
    kind: Kind,
    stops: Vec<Stop>,
    #[serde(default)]
    spread: Spread,
    #[serde(default = "one")]
    repeats: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preset {
    id: String,
    name: String,
    paint: Paint,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresetBundle {
    version: u8,
    presets: Vec<Preset>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum GradientPresetEdit {
    Save {
        id: String,
        name: Option<String>,
        source: Option<String>,
        paint: Option<Value>,
        #[serde(default)]
        replace: bool,
    },
    Apply {
        id: String,
        targets: Vec<String>,
    },
    Remove {
        id: String,
    },
    Import {
        bundle: PresetBundle,
        #[serde(default)]
        replace: bool,
    },
}

impl Paint {
    fn from_gradient(gradient: &Gradient) -> Self {
        let (kind, spread) = match gradient {
            Gradient::Linear { spread, .. } => (Kind::Linear, spread),
            Gradient::Radial { spread, .. } => (Kind::Radial, spread),
        };
        Self {
            kind,
            spread: *spread,
            repeats: gradient.repeats(),
            stops: gradient.stops().to_vec(),
        }
    }

    fn centered(&self, min: [f64; 2], max: [f64; 2], transform: Option<Matrix>) -> Gradient {
        let [cx, cy] = std::array::from_fn(|axis| min[axis] * 0.5 + max[axis] * 0.5);
        let units = Units::UserSpaceOnUse;
        match self.kind {
            Kind::Linear => Gradient::Linear {
                x1: min[0],
                y1: cy,
                x2: max[0],
                y2: cy,
                units,
                spread: self.spread,
                repeats: self.repeats,
                transform,
                stops: self.stops.clone(),
            },
            Kind::Radial => Gradient::Radial {
                cx,
                cy,
                r: (max[0] - min[0]).max(max[1] - min[1]) * 0.5,
                fx: None,
                fy: None,
                units,
                spread: self.spread,
                repeats: self.repeats,
                transform,
                stops: self.stops.clone(),
            },
        }
    }

    fn placed(&self, layer: &Layer) -> Result<Gradient, String> {
        if let Some(mut existing) = layer.gradient.clone() {
            let replacement = match &mut existing {
                Gradient::Linear {
                    spread,
                    repeats,
                    stops,
                    ..
                } if self.kind == Kind::Linear => Some((spread, repeats, stops)),
                Gradient::Radial {
                    spread,
                    repeats,
                    stops,
                    ..
                } if self.kind == Kind::Radial => Some((spread, repeats, stops)),
                _ => None,
            };
            if let Some((spread, repeats, stops)) = replacement {
                *spread = self.spread;
                *repeats = self.repeats;
                stops.clone_from(&self.stops);
                return Ok(existing);
            }
        }

        // Native SVG paths are painted before their intrinsic path viewport
        // scaling. Fit in displayed local units and undo that scale for paint.
        let (extent, transform) = if matches!(layer.kind, Shape::Path) {
            let sx = layer.width / layer.view_width.expect("validated path width");
            let sy = layer.height / layer.view_height.expect("validated path height");
            let scale = Matrix([sx, 0.0, 0.0, sy, 0.0, 0.0]);
            (
                bounds::path_extent(layer, scale)?,
                Some(Matrix([1.0 / sx, 0.0, 0.0, 1.0 / sy, 0.0, 0.0])),
            )
        } else {
            (
                bounds::rectangle_extent(
                    Matrix::IDENTITY,
                    layer.x,
                    layer.y,
                    layer.width,
                    layer.height,
                )?,
                None,
            )
        };
        if (0..2).any(|axis| extent.min[axis] >= extent.max[axis]) {
            return Err(format!(
                "layer {:?} has no area for a gradient preset",
                layer.id
            ));
        }
        let gradient = self.centered(extent.min, extent.max, transform);
        gradient.validate()?;
        Ok(gradient)
    }
}

impl Preset {
    fn validate(&self) -> Result<(), String> {
        if self.id.len() > 64 || !valid_layer_id(&self.id) {
            return Err(format!("invalid gradient preset ID {:?}", self.id));
        }
        presentation::validate_name(&self.name)?;
        self.paint.centered([0.0; 2], [1.0; 2], None).validate()
    }
}

impl Document {
    pub(crate) fn validate_gradient_presets(&self) -> Result<(), String> {
        validate_presets(&self.gradient_presets)
    }

    pub fn gradient_presets(&self) -> Value {
        json!({"presets":self.gradient_presets})
    }

    pub fn export_gradient_presets(&self) -> Result<Vec<u8>, String> {
        let mut bytes =
            serde_json::to_vec_pretty(&json!({"version":1,"presets":self.gradient_presets}))
                .map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        if bytes.len() > GRADIENT_PRESET_MAX_BYTES {
            return Err("gradient preset bundle exceeds 512 KiB".into());
        }
        Ok(bytes)
    }

    pub(crate) fn edit_gradient_presets(&mut self, edit: GradientPresetEdit) -> Result<(), String> {
        match edit {
            GradientPresetEdit::Save {
                id,
                name,
                source,
                paint,
                replace,
            } => {
                let paint = match (source, paint) {
                    (Some(source), None) => {
                        let index = self.layer_index(self.resolve_selection(&source)?)?;
                        let gradient = self.layers[index]
                            .gradient
                            .as_ref()
                            .ok_or("source layer has no gradient fill")?;
                        Paint::from_gradient(gradient)
                    }
                    (None, Some(paint)) => {
                        serde_json::from_value(paint).map_err(|error| error.to_string())?
                    }
                    _ => {
                        return Err(
                            "provide either a gradient source layer or editable paint".into()
                        );
                    }
                };
                let name = name
                    .or_else(|| {
                        self.gradient_presets
                            .iter()
                            .find(|preset| preset.id == id)
                            .map(|preset| preset.name.clone())
                    })
                    .unwrap_or_else(|| id.clone());
                self.insert_preset(Preset { id, name, paint }, replace)?;
            }
            GradientPresetEdit::Remove { id } => {
                let index = self.preset_index(&id)?;
                self.gradient_presets.remove(index);
            }
            GradientPresetEdit::Import { bundle, replace } => {
                if bundle.version != 1 {
                    return Err("unsupported gradient preset bundle version".into());
                }
                validate_presets(&bundle.presets)?;
                for preset in bundle.presets {
                    self.insert_preset(preset, replace)?;
                }
            }
            GradientPresetEdit::Apply { id, targets } => {
                let preset = &self.gradient_presets[self.preset_index(&id)?];
                if targets.is_empty() || targets.len() > 128 {
                    return Err("apply a gradient preset to 1 through 128 layers".into());
                }
                let mut seen = HashSet::new();
                let mut changes = Vec::new();
                for target in &targets {
                    let id = self.resolve_selection(target)?;
                    if !seen.insert(id) {
                        return Err(format!("duplicate gradient preset target {id:?}"));
                    }
                    let index = self.unlocked_index(id)?;
                    let layer = &self.layers[index];
                    if matches!(layer.kind, Shape::Raster) {
                        return Err("raster layers do not have vector gradient fills".into());
                    }
                    changes
                        .push(json!({"op":"set", "id":id,"gradient":preset.paint.placed(layer)?}));
                }
                self.edit(&changes)?;
            }
        }
        self.validate_gradient_presets()
    }

    fn insert_preset(&mut self, preset: Preset, replace: bool) -> Result<(), String> {
        if let Some(index) = self
            .gradient_presets
            .iter()
            .position(|old| old.id == preset.id)
        {
            if !replace {
                return Err(format!(
                    "gradient preset {:?} already exists; explicitly replace it",
                    preset.id
                ));
            }
            self.gradient_presets[index] = preset;
        } else if self.gradient_presets.len() == MAX_GRADIENT_PRESETS {
            return Err(format!(
                "document exceeds {MAX_GRADIENT_PRESETS} gradient presets"
            ));
        } else {
            self.gradient_presets.push(preset);
        }
        Ok(())
    }

    fn preset_index(&self, id: &str) -> Result<usize, String> {
        self.gradient_presets
            .iter()
            .position(|preset| preset.id == id)
            .ok_or_else(|| format!("unknown gradient preset {id:?}"))
    }
}

fn validate_presets(presets: &[Preset]) -> Result<(), String> {
    if presets.len() > MAX_GRADIENT_PRESETS {
        return Err(format!(
            "document exceeds {MAX_GRADIENT_PRESETS} gradient presets"
        ));
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for preset in presets {
        preset.validate()?;
        if !ids.insert(&preset.id) || !names.insert(preset.name.to_lowercase()) {
            return Err(format!(
                "duplicate gradient preset ID or name {:?}",
                preset.id
            ));
        }
    }
    Ok(())
}
