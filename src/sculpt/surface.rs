//! Settings of one Sculpt material that hold for its whole surface.
use serde::{Deserialize, Serialize};

use super::Sculpt;

/// What a texture shows outside its 0–1 square.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureWrap {
    Repeat,
    Mirror,
    Clamp,
}

impl TextureWrap {
    pub(super) fn apply(self, value: f64) -> f64 {
        // The largest value below one keeps a coordinate inside the tile.
        const LAST: f64 = 1.0 - f64::EPSILON;
        match self {
            Self::Repeat => value.rem_euclid(1.0),
            Self::Mirror => 1.0 - (value.rem_euclid(2.0) - 1.0).abs(),
            Self::Clamp => value,
        }
        .clamp(0.0, LAST)
    }
}

/// Every field is optional. A missing field keeps the default of Sculpt.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialSurface {
    /// Used where no texture channel gives a roughness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    /// Used where no texture channel gives a metallic value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f64>,
    /// Color texture pixels with a lower alpha are holes in the surface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutout: Option<f64>,
    /// Continues the texture of tile 1001 outside its square, for U and V.
    /// Without it, texture coordinates select UDIM tiles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<[TextureWrap; 2]>,
    /// Hides the back of each triangle.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub single_sided: bool,
}

impl MaterialSurface {
    /// Roughness and metallic where nothing sets them.
    pub(super) const SCALARS: [f64; 2] = [0.5, 0.0];

    pub(super) fn scalars(self) -> [f64; 2] {
        let [roughness, metallic] = Self::SCALARS;
        [
            self.roughness.unwrap_or(roughness),
            self.metallic.unwrap_or(metallic),
        ]
    }

    fn validate(self) -> Result<(), String> {
        for (name, value) in [
            ("roughness", self.roughness),
            ("metallic", self.metallic),
            ("cutout", self.cutout),
        ] {
            if value.is_some_and(|value| !(0.0..=1.0).contains(&value)) {
                return Err(format!("material {name} must be from 0 to 1"));
            }
        }
        Ok(())
    }
}

impl Sculpt {
    pub(super) fn surface(&self, material: &str) -> MaterialSurface {
        self.surfaces.get(material).copied().unwrap_or_default()
    }

    pub(super) fn validate_surfaces(&self) -> Result<(), String> {
        for (material, surface) in &self.surfaces {
            if !self.summary.materials.contains(material) {
                return Err(format!("unknown Sculpt material {material:?}"));
            }
            surface
                .validate()
                .map_err(|error| format!("{material:?}: {error}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_coordinates_into_one_tile() {
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} {b}");
        for (value, repeat, mirror, clamp) in [
            (0.25, 0.25, 0.25, 0.25),
            (1.25, 0.25, 0.75, 1.0),
            (-0.25, 0.75, 0.25, 0.0),
            (2.25, 0.25, 0.25, 1.0),
        ] {
            near(TextureWrap::Repeat.apply(value), repeat);
            near(TextureWrap::Mirror.apply(value), mirror);
            near(TextureWrap::Clamp.apply(value), clamp);
        }
        assert!(TextureWrap::Clamp.apply(3.0) < 1.0);
    }
}
