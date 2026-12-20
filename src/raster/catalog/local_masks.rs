use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};

use super::bounded_list;

pub const PHOTO_MAX_LOCAL_MASKS: usize = 8;
pub const PHOTO_MAX_MASK_COMPONENTS: usize = 8;
pub const PHOTO_MAX_LOCAL_COMPONENTS: usize = 16;
pub const PHOTO_MAX_MASK_WORK: u64 = 144_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Operation {
    #[default]
    Add,
    Subtract,
    Intersect,
}

impl Operation {
    fn is_add(&self) -> bool {
        *self == Self::Add
    }

    fn combine(self, prior: f64, weight: f64) -> f64 {
        match self {
            Self::Add => prior.max(weight),
            Self::Subtract => prior * (1.0 - weight),
            Self::Intersect => prior * weight,
        }
    }
}

fn enabled() -> bool {
    true
}

fn is_enabled(value: &bool) -> bool {
    *value
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Component {
    Linear {
        #[serde(default, skip_serializing_if = "Operation::is_add")]
        op: Operation,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        invert: bool,
        start: [f64; 2],
        end: [f64; 2],
    },
    Radial {
        #[serde(default, skip_serializing_if = "Operation::is_add")]
        op: Operation,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        invert: bool,
        center: [f64; 2],
        rx: f64,
        ry: f64,
        #[serde(default, skip_serializing_if = "is_zero")]
        angle: f64,
        #[serde(default, skip_serializing_if = "is_zero")]
        feather: f64,
    },
}

impl Component {
    fn op(&self) -> Operation {
        match *self {
            Self::Linear { op, .. } | Self::Radial { op, .. } => op,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let point = |point: [f64; 2]| point.into_iter().all(|n| (0.0..=1.0).contains(&n));
        match *self {
            Self::Linear { start, end, .. } if !point(start) || !point(end) || start == end => {
                Err("linear photo mask requires distinct endpoints inside the photo".into())
            }
            Self::Radial {
                center,
                rx,
                ry,
                angle,
                feather,
                ..
            } if !(point(center)
                && 0.0 < rx
                && rx <= 2.0
                && 0.0 < ry
                && ry <= 2.0
                && (-360.0..=360.0).contains(&angle)
                && (0.0..=100.0).contains(&feather)) =>
            {
                Err("radial photo mask has invalid center, radii, angle or feather".into())
            }
            _ => Ok(()),
        }
    }
}

/// An editable local development mask, with ordered linear and radial components.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoLocalMask {
    pub(super) id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) exposure: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) saturation: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) shadows: f64,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    visible: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    invert: bool,
    #[serde(deserialize_with = "deserialize_components")]
    components: Vec<Component>,
}

fn deserialize_components<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Component>, D::Error> {
    bounded_list::<D, Component, PHOTO_MAX_MASK_COMPONENTS>(d)
}

pub(super) fn deserialize_masks<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<PhotoLocalMask>, D::Error> {
    bounded_list::<D, PhotoLocalMask, PHOTO_MAX_LOCAL_MASKS>(d)
}

pub(super) fn optional_masks<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<PhotoLocalMask>>, D::Error> {
    deserialize_masks(d).map(Some)
}

pub(super) fn validate_masks(masks: &[PhotoLocalMask]) -> Result<(), String> {
    if masks.len() > PHOTO_MAX_LOCAL_MASKS
        || masks.iter().map(|m| m.components.len()).sum::<usize>() > PHOTO_MAX_LOCAL_COMPONENTS
    {
        return Err("photo development exceeds the mask or total component limit".into());
    }
    let mut ids = HashSet::new();
    for mask in masks {
        if mask.id.len() > 255 || !crate::valid_layer_id(&mask.id) || !ids.insert(&mask.id) {
            return Err("invalid or duplicate photo mask ID".into());
        }
        if mask.name.trim().is_empty()
            || mask.name.len() > 80 * 4
            || mask.name.chars().count() > 80
            || mask
                .name
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
        {
            return Err("photo mask name must contain 1 to 80 printable characters".into());
        }
        if !(-5.0..=5.0).contains(&mask.exposure) {
            return Err("photo mask exposure must be between -5 and 5 EV".into());
        }
        if !(-100.0..=100.0).contains(&mask.saturation) || !(-100.0..=100.0).contains(&mask.shadows)
        {
            return Err("Photo mask saturation and shadows must be between -100 and 100".into());
        }
        if mask.components.len() > PHOTO_MAX_MASK_COMPONENTS
            || mask
                .components
                .first()
                .is_none_or(|component| !component.op().is_add())
        {
            return Err("photo mask requires 1 to 8 components starting with add".into());
        }
        for component in &mask.components {
            component.validate()?;
        }
    }
    Ok(())
}

enum Geometry {
    Linear {
        start: [f64; 2],
        unit: [f64; 2],
        length: f64,
    },
    Radial {
        center: [f64; 2],
        radii: [f64; 2],
        sin: f64,
        cos: f64,
        feather: f64,
    },
}

impl Geometry {
    fn weight(&self, x: f64, y: f64) -> f64 {
        let t = match *self {
            Self::Linear {
                start: [sx, sy],
                unit: [ux, uy],
                length,
            } => 1.0 - ((x - sx) * ux + (y - sy) * uy) / length,
            Self::Radial {
                center: [cx, cy],
                radii: [rx, ry],
                sin,
                cos,
                feather,
            } => {
                let dx = x - cx;
                let dy = y - cy;
                let local_x = cos * dx + sin * dy;
                let local_y = -sin * dx + cos * dy;
                (1.0 - (local_x / rx).hypot(local_y / ry)) / feather
            }
        }
        .clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

struct Part {
    geometry: Geometry,
    op: Operation,
    invert: bool,
}

struct Mask {
    exposure: f64,
    saturation: f64,
    shadows: f64,
    invert: bool,
    parts: Vec<Part>,
}

#[derive(Default)]
pub(crate) struct LocalExposure(Vec<Mask>);

impl LocalExposure {
    pub(super) fn new(
        width: u32,
        height: u32,
        masks: &[PhotoLocalMask],
        work: &mut u64,
    ) -> Result<Self, String> {
        let active = masks.iter().filter(|mask| {
            mask.visible && (mask.exposure != 0.0 || mask.saturation != 0.0 || mask.shadows != 0.0)
        });
        let count = active
            .clone()
            .map(|mask| mask.components.len() as u64)
            .sum::<u64>();
        let cost = (u64::from(width) * u64::from(height)).saturating_mul(count);
        *work = work.checked_add(cost).filter(|&total| total <= PHOTO_MAX_MASK_WORK)
            .ok_or_else(|| format!("photo development exceeds the {PHOTO_MAX_MASK_WORK} pixel-component batch limit"))?;
        let width = f64::from(width);
        let height = f64::from(height);
        let side = width.max(height);
        let point = |[x, y]: [f64; 2]| [x * width, y * height];
        let masks = active
            .map(|mask| {
                let parts = mask
                    .components
                    .iter()
                    .map(|component| {
                        let (geometry, op, invert) = match *component {
                            Component::Linear {
                                op,
                                invert,
                                start,
                                end,
                            } => {
                                let [dx, dy] = point([end[0] - start[0], end[1] - start[1]]);
                                let length = dx.hypot(dy);
                                (
                                    Geometry::Linear {
                                        start: point(start),
                                        unit: [dx / length, dy / length],
                                        length,
                                    },
                                    op,
                                    invert,
                                )
                            }
                            Component::Radial {
                                op,
                                invert,
                                center,
                                rx,
                                ry,
                                angle,
                                feather,
                            } => {
                                let (sin, cos) = angle.to_radians().sin_cos();
                                (
                                    Geometry::Radial {
                                        center: point(center),
                                        radii: [rx * side, ry * side],
                                        sin,
                                        cos,
                                        feather: (feather / 100.0).max(0.01),
                                    },
                                    op,
                                    invert,
                                )
                            }
                        };
                        Part {
                            geometry,
                            op,
                            invert,
                        }
                    })
                    .collect();
                Mask {
                    exposure: mask.exposure,
                    saturation: mask.saturation,
                    shadows: mask.shadows,
                    invert: mask.invert,
                    parts,
                }
            })
            .collect();
        Ok(Self(masks))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn at(&self, x: u32, y: u32) -> [f64; 3] {
        let x = f64::from(x) + 0.5;
        let y = f64::from(y) + 0.5;
        let mut values = [0.0; 3];
        for mask in &self.0 {
            let coverage = mask.parts.iter().fold(0.0, |prior, part| {
                let weight = part.geometry.weight(x, y);
                part.op
                    .combine(prior, if part.invert { 1.0 - weight } else { weight })
            });
            let weight = if mask.invert {
                1.0 - coverage
            } else {
                coverage
            };
            values[0] += weight * mask.exposure;
            values[1] += weight * mask.saturation;
            values[2] += weight * mask.shadows;
        }
        [
            values[0].clamp(-10.0, 10.0).exp2(),
            values[1].clamp(-100.0, 100.0) / 100.0,
            values[2].clamp(-100.0, 100.0) / 100.0,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn masks(components: Value) -> Vec<PhotoLocalMask> {
        serde_json::from_value(json!([{
            "id":"test","name":"Test","exposure":1.0,"components":components
        }]))
        .unwrap()
    }

    #[test]
    fn radial_rotation_and_boolean_coverage_use_pixel_geometry() {
        let items = masks(json!([
            {"kind":"linear","start":[0.96,0],"end":[1,0]},
            {"kind":"radial","op":"intersect","center":[0.525,0.55],
             "rx":0.2,"ry":0.075,"angle":90}
        ]));
        validate_masks(&items).unwrap();
        let mut work = 0;
        let exposure = LocalExposure::new(20, 10, &items, &mut work).unwrap();
        assert_eq!(work, 400);
        assert_eq!(exposure.at(10, 8)[0], 2.0);
        assert_eq!(exposure.at(13, 5)[0], 1.0);
        let mut exhausted = PHOTO_MAX_MASK_WORK;
        assert!(LocalExposure::new(20, 10, &items, &mut exhausted).is_err());
    }

    #[test]
    fn rejects_invalid_component_order_coordinates_and_unknown_keys() {
        for components in [
            json!([{"kind":"linear","op":"subtract","start":[0,0],"end":[1,1]}]),
            json!([{"kind":"linear","start":[0,0],"end":[0,0]}]),
            json!([{"kind":"radial","center":[0.5,0.5],"rx":0,"ry":1}]),
        ] {
            assert!(validate_masks(&masks(components)).is_err());
        }
        assert!(
            serde_json::from_value::<Component>(json!({
                "kind":"linear","start":[0,0],"end":[1,1],"angle":1
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<Component>(json!({
                "kind":"linear","start":[0,0],"end":[1,1],"invert":null
            }))
            .is_err()
        );
    }
}
