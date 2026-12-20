use kurbo::{Point, Vec2};
use serde::{Deserialize, Serialize};

use super::{bounded, display_point, pair, point};
use crate::{Layer, valid_layer_id};

pub const MAX_ENVELOPE_PINS: usize = 8;
const MIN_SEPARATION: f64 = 0.035;
const FALLOFF: f64 = 0.48;
const MIN_VARIANCE: f64 = 1e-7;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pin {
    pub(super) id: String,
    pub(super) source: [f64; 2],
    pub(super) position: [f64; 2],
}

pub(super) struct PinField<'a> {
    pins: &'a [Pin],
    weights: [Vec2; MAX_ENVELOPE_PINS],
}

impl<'a> PinField<'a> {
    pub(super) fn new(pins: &'a [Pin], base: impl Fn(Point) -> Point) -> Result<Self, String> {
        if pins.len() > MAX_ENVELOPE_PINS {
            return Err(format!(
                "An envelope supports at most {MAX_ENVELOPE_PINS} pins"
            ));
        }
        let mut lower = [[0.0; MAX_ENVELOPE_PINS]; MAX_ENVELOPE_PINS];
        let mut weights = [Vec2::ZERO; MAX_ENVELOPE_PINS];
        for (i, pin) in pins.iter().enumerate() {
            validate_pin_id(&pin.id)?;
            validate_source(pin.source)?;
            let source = point(pin.source);
            if !pin.position.into_iter().all(f64::is_finite) {
                return Err("Envelope pin target requires finite coordinates".into());
            }
            for (j, prior) in pins[..i].iter().enumerate() {
                if prior.id == pin.id {
                    return Err(format!("Duplicate envelope pin {:?}", pin.id));
                }
                let center = point(prior.source);
                if center.distance(source) < MIN_SEPARATION {
                    return Err("Envelope pin sources are too close together".into());
                }
                let previous = (0..j).map(|k| lower[i][k] * lower[j][k]).sum::<f64>();
                lower[i][j] = (kernel(source, center) - previous) / lower[j][j];
            }
            let variance = 1.0 - lower[i][..i].iter().map(|value| value * value).sum::<f64>();
            if !variance.is_finite() || variance < MIN_VARIANCE {
                return Err("Envelope pin positions cannot be solved stably".into());
            }
            lower[i][i] = variance.sqrt();

            // Add each interpolation equation without perturbing earlier
            // weights when the new pin already lies on the evaluated surface.
            let current = base(source) + displacement(&pins[..i], &weights[..i], source);
            let correction = point(pin.position) - current;
            if correction == Vec2::ZERO {
                continue;
            }
            let mut projected = [0.0; MAX_ENVELOPE_PINS];
            for j in (0..i).rev() {
                let previous = (j + 1..i).map(|k| lower[k][j] * projected[k]).sum::<f64>();
                projected[j] = (lower[i][j] - previous) / lower[j][j];
            }
            let weight = correction / variance;
            for j in 0..i {
                weights[j] -= weight * projected[j];
            }
            weights[i] = weight;
        }
        if weights.iter().any(|weight| {
            !weight.x.is_finite()
                || !weight.y.is_finite()
                || weight.x.abs().max(weight.y.abs()) > 64.0
        }) {
            return Err("Envelope pin displacement exceeds the stable interpolation range".into());
        }
        Ok(Self { pins, weights })
    }

    pub(super) fn apply(&self, input: Point, base: Point) -> Point {
        if let Some(pin) = self.pins.iter().find(|pin| pin.source == pair(input)) {
            return point(pin.position);
        }
        let offset = displacement(self.pins, &self.weights, input);
        if offset == Vec2::ZERO {
            base
        } else {
            base + offset
        }
    }
}

fn displacement(pins: &[Pin], weights: &[Vec2], input: Point) -> Vec2 {
    pins.iter()
        .zip(weights)
        .fold(Vec2::ZERO, |sum, (pin, weight)| {
            sum + *weight * kernel(input, point(pin.source))
        })
}

fn kernel(a: Point, b: Point) -> f64 {
    (-((a - b).hypot2()) / (FALLOFF * FALLOFF)).exp()
}

pub(super) fn validate_pin_id(id: &str) -> Result<(), String> {
    if id.len() > 48 || !valid_layer_id(id) {
        return Err(format!("Invalid envelope pin ID {id:?}"));
    }
    Ok(())
}

pub(super) fn validate_source([u, v]: [f64; 2]) -> Result<(), String> {
    if !(u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0) {
        return Err("Envelope pins require interior U and V coordinates between 0 and 1".into());
    }
    Ok(())
}

pub(super) fn validate_target(layer: &Layer, position: Point) -> Result<(), String> {
    if !display_point(layer, position).into_iter().all(bounded) {
        return Err("Envelope pin target exceeds the allowed coordinate range".into());
    }
    Ok(())
}
