use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Serialize};

pub use super::render::{SculptOfflineWork, SculptPathOptions, SculptPathReport, ToneMapping};
use super::{Document, Point, bounded, dot, sub};
use crate::raster::{Assets, Image, digest, normalize_texture_png_checked, valid_digest};

mod sequence;
mod tiles;
pub use sequence::{SculptFrameRange, SculptSequenceReport, inspect_sculpt_path_sequence};
pub use tiles::{SculptTileProgress, inspect_sculpt_path_tiles};
pub(crate) use tiles::{TILE_HEIGHT, TILE_WIDTH, TileCheckpoint, TileWork};

const MAX_SETUPS: usize = 16;
const MAX_LAMPS: usize = 8;
const MAX_ENVIRONMENT_WIDTH: u32 = 2_048;
const MAX_ENVIRONMENT_PIXELS: u64 = 4_194_304;
const MAX_LIGHT_COORDINATE: f64 = 1.0e9;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lighting {
    setups: Vec<LightSetup>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightSetup {
    pub id: String,
    pub name: String,
    pub ambient: [f64; 3],
    #[serde(default)]
    pub lamps: Vec<Lamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Environment>,
    #[serde(default)]
    pub environment_strength: f64,
    #[serde(default)]
    pub environment_yaw: f64,
    #[serde(default)]
    pub environment_background: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub asset: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lamp {
    pub id: String,
    pub name: String,
    /// Linear RGB multipliers.
    pub color: [f64; 3],
    pub intensity: f64,
    pub source: LampSource,
    #[serde(default = "cast_shadows")]
    pub shadows: bool,
}

fn cast_shadows() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LampSource {
    Point {
        position: [f64; 3],
    },
    Directional {
        position: [f64; 3],
        target: [f64; 3],
    },
    Spot {
        position: [f64; 3],
        target: [f64; 3],
        cone_degrees: f64,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LightingEdit {
    pub operations: Vec<LightingOperation>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum LightingOperation {
    Create {
        id: String,
        name: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Remove {
        id: String,
    },
    SetLamp {
        setup: String,
        lamp: Lamp,
    },
    RemoveLamp {
        setup: String,
        lamp: String,
    },
    SetEnvironment {
        setup: String,
        ambient: [f64; 3],
        strength: f64,
        yaw: f64,
        background: bool,
    },
    ClearEnvironment {
        setup: String,
    },
}

/// Normalized equirectangular image prepared for a revision-guarded edit.
pub struct EnvironmentPlacement {
    pub(crate) setup: String,
    environment: Environment,
    image: Image,
}

impl EnvironmentPlacement {
    pub(crate) fn new(setup: &str, png: &[u8]) -> Result<Self, String> {
        valid_id(setup)?;
        let image = normalize_texture_png_checked(png, valid_dimensions)?;
        let environment = Environment {
            asset: digest(&image.png),
            width: image.width,
            height: image.height,
        };
        Ok(Self {
            setup: setup.to_owned(),
            image,
            environment,
        })
    }
}

fn valid_dimensions(width: u32, height: u32) -> Result<(), String> {
    if !(4..=MAX_ENVIRONMENT_WIDTH).contains(&width) || width != 2 * height {
        return Err(
            "Sculpt environment must be a 2:1 equirectangular PNG, 4–2048 pixels wide".into(),
        );
    }
    Ok(())
}

fn valid_id(id: &str) -> Result<(), String> {
    if id.len() > 64 || !crate::valid_layer_id(id) {
        return Err(format!("invalid Sculpt lighting ID {id:?}"));
    }
    Ok(())
}

fn valid_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err("Sculpt lighting names must contain 1–128 non-control bytes".into());
    }
    Ok(())
}

impl Lamp {
    fn validate(&self) -> Result<(), String> {
        valid_id(&self.id)?;
        valid_name(&self.name)?;
        if !self.color.into_iter().all(|v| (0.0..=1.0).contains(&v))
            || !(0.0..=100_000.0).contains(&self.intensity)
        {
            return Err("Sculpt lamp requires linear RGB 0–1 and intensity 0–100000".into());
        }
        let check_position = |position| {
            if bounded(position, MAX_LIGHT_COORDINATE) {
                Ok(())
            } else {
                Err("Sculpt lamp coordinates must be finite and within 10⁹ meters")
            }
        };
        let check_aim = |position, target| {
            check_position(position)?;
            check_position(target)?;
            let direction = sub(target, position);
            if dot(direction, direction) < 1e-18 {
                return Err("Sculpt lamp target must differ from its position");
            }
            Ok(())
        };
        match self.source {
            LampSource::Point { position } => check_position(position)?,
            LampSource::Directional { position, target } => check_aim(position, target)?,
            LampSource::Spot {
                position,
                target,
                cone_degrees,
            } => {
                check_aim(position, target)?;
                if !(1.0..=170.0).contains(&cone_degrees) {
                    return Err("Sculpt spot cone angle must be between 1 and 170 degrees".into());
                }
            }
        }
        Ok(())
    }
}

impl LightSetup {
    fn blank(id: String, name: String) -> Self {
        Self {
            id,
            name,
            ambient: [0.025; 3],
            lamps: Vec::new(),
            environment: None,
            environment_strength: 1.0,
            environment_yaw: 0.0,
            environment_background: false,
        }
    }

    pub(super) fn path_default() -> Self {
        let mut setup = Self::blank("studio".into(), "Studio".into());
        setup.lamps = vec![
            Lamp {
                id: "key".into(),
                name: "Key".into(),
                color: [1.0; 3],
                intensity: 3.0,
                source: LampSource::Directional {
                    position: [-2.0, 3.0, 2.0],
                    target: [0.0; 3],
                },
                shadows: true,
            },
            Lamp {
                id: "fill".into(),
                name: "Fill".into(),
                color: [0.75, 0.85, 1.0],
                intensity: 0.8,
                source: LampSource::Directional {
                    position: [2.0, 1.0, 0.0],
                    target: [0.0; 3],
                },
                shadows: true,
            },
        ];
        setup
    }

    fn validate(&self) -> Result<(), String> {
        valid_id(&self.id)?;
        valid_name(&self.name)?;
        if !self.ambient.into_iter().all(|n| (0.0..=32.0).contains(&n))
            || !(0.0..=32.0).contains(&self.environment_strength)
            || !(-36000.0..=36000.0).contains(&self.environment_yaw)
            || self.lamps.len() > MAX_LAMPS
        {
            return Err("Sculpt lighting setup exceeds ambient, environment or lamp limits".into());
        }
        if let Some(image) = &self.environment {
            valid_dimensions(image.width, image.height)?;
            if !valid_digest(&image.asset) {
                return Err("invalid Sculpt environment image digest".into());
            }
        }
        let mut ids = BTreeSet::new();
        for lamp in &self.lamps {
            lamp.validate()?;
            if !ids.insert(lamp.id.as_str()) {
                return Err(format!("duplicate Sculpt lamp {:?}", lamp.id));
            }
        }
        Ok(())
    }
}

impl Lighting {
    pub(crate) fn references(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.setups
            .iter()
            .filter_map(|setup| setup.environment.as_ref())
            .map(|env| (env.asset.as_str(), env.width, env.height))
    }

    pub(crate) fn validate(&self, assets: &Assets) -> Result<(), String> {
        if self.setups.len() > MAX_SETUPS {
            return Err("Sculpt supports at most 16 named lighting setups".into());
        }
        let mut ids = BTreeSet::new();
        for setup in &self.setups {
            setup.validate()?;
            if !ids.insert(setup.id.as_str()) {
                return Err(format!("duplicate Sculpt lighting setup {:?}", setup.id));
            }
        }
        let mut images = BTreeSet::new();
        let mut pixels = 0;
        for (asset, width, height) in self.references() {
            if images.insert(asset) {
                pixels += u64::from(width) * u64::from(height);
            }
            let image = assets
                .image(asset)
                .ok_or("missing Sculpt environment image")?;
            if (image.width, image.height) != (width, height) {
                return Err("Sculpt environment dimensions do not match its image".into());
            }
        }
        if pixels > MAX_ENVIRONMENT_PIXELS {
            return Err("Sculpt environments exceed the combined decoded pixel budget".into());
        }
        Ok(())
    }

    fn get_mut(&mut self, id: &str) -> Result<&mut LightSetup, String> {
        self.setups
            .iter_mut()
            .find(|setup| setup.id == id)
            .ok_or_else(|| format!("unknown Sculpt lighting setup {id:?}"))
    }

    fn apply(&mut self, operation: LightingOperation) -> Result<(), String> {
        match operation {
            LightingOperation::Create { id, name } => self.setups.push(LightSetup::blank(id, name)),
            LightingOperation::Rename { id, name } => self.get_mut(&id)?.name = name,
            LightingOperation::Remove { id } => {
                self.get_mut(&id)?;
                self.setups.retain(|setup| setup.id != id);
            }
            LightingOperation::SetLamp { setup, lamp } => {
                let lamps = &mut self.get_mut(&setup)?.lamps;
                if let Some(previous) = lamps.iter_mut().find(|previous| previous.id == lamp.id) {
                    *previous = lamp;
                } else {
                    lamps.push(lamp);
                }
            }
            LightingOperation::RemoveLamp { setup, lamp } => {
                let lamps = &mut self.get_mut(&setup)?.lamps;
                let before = lamps.len();
                lamps.retain(|existing| existing.id != lamp);
                if lamps.len() == before {
                    return Err(format!("unknown Sculpt lamp {lamp:?}"));
                }
            }
            LightingOperation::SetEnvironment {
                setup,
                ambient,
                strength,
                yaw,
                background,
            } => {
                let setup = self.get_mut(&setup)?;
                setup.ambient = ambient;
                setup.environment_strength = strength;
                setup.environment_yaw = yaw;
                setup.environment_background = background;
            }
            LightingOperation::ClearEnvironment { setup } => {
                self.get_mut(&setup)?.environment = None
            }
        }
        Ok(())
    }
}

impl Document {
    pub fn sculpt_lighting(&self) -> &[LightSetup] {
        self.sculpt_lighting
            .as_ref()
            .map_or(&[], |lighting| lighting.setups.as_slice())
    }

    pub fn sculpt_light_setup(&self, id: &str) -> Result<&LightSetup, String> {
        self.sculpt_lighting()
            .iter()
            .find(|setup| setup.id == id)
            .ok_or_else(|| format!("unknown Sculpt lighting setup {id:?}"))
    }

    pub(crate) fn validate_sculpt_lighting(&self) -> Result<(), String> {
        if let Some(lighting) = &self.sculpt_lighting {
            lighting.validate(&self.assets)?;
        }
        Ok(())
    }

    pub(crate) fn sculpt_raster_references(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.sculpt_states()
            .flat_map(super::Sculpt::texture_assets)
            .chain(
                self.sculpt_lighting
                    .iter()
                    .flat_map(|lighting| lighting.references()),
            )
    }

    pub(crate) fn edit_sculpt_lighting(&mut self, edit: LightingEdit) -> Result<(), String> {
        if !(1..=64).contains(&edit.operations.len()) {
            return Err("Sculpt lighting batch must contain between 1 and 64 operations".into());
        }
        let mut lighting = self.sculpt_lighting.as_deref().cloned().unwrap_or_default();
        for operation in edit.operations {
            lighting.apply(operation)?;
            lighting.validate(&self.assets)?;
        }
        self.sculpt_lighting = (!lighting.setups.is_empty()).then(|| Arc::new(lighting));
        Ok(())
    }

    pub(crate) fn set_sculpt_environment(
        &mut self,
        placement: EnvironmentPlacement,
    ) -> Result<(), String> {
        let EnvironmentPlacement {
            setup,
            environment,
            image,
        } = placement;
        let mut candidate = self.clone();
        let lighting = candidate
            .sculpt_lighting
            .as_mut()
            .ok_or("create a Sculpt lighting setup first")?;
        Arc::make_mut(lighting).get_mut(&setup)?.environment = Some(environment.clone());
        candidate.assets.insert(environment.asset, image);
        candidate.validate_sculpt_lighting()?;
        candidate.refresh_texture_assets()?;
        *self = candidate;
        Ok(())
    }
}

/// Equirectangular coordinates for a unit direction. Y is up.
pub(super) fn environment_uv([x, y, z]: Point, yaw: f64) -> [f64; 2] {
    let u = (z.atan2(x) / std::f64::consts::TAU + 0.5 - yaw / 360.0).rem_euclid(1.0);
    let v = y.clamp(-1.0, 1.0).acos() / std::f64::consts::PI;
    [u, v]
}
