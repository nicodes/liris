use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::{Layer, Shape, groups::Matrix};

use super::MAX_PATH_COMMANDS;

const MAX_COORD: f64 = 1_000_000.0;
const MAX_SPINE_BYTES: usize = 4096;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Spine {
    d: String,
    #[serde(default, skip_serializing_if = "is_false")]
    reversed: bool,
}

impl Spine {
    pub(super) fn from_layer(layer: &Layer) -> Result<Self, String> {
        if !matches!(layer.kind, Shape::Path)
            || !layer.visible
            || layer.locked
            || layer.track_locked
            || layer.guide
            || layer.typography.is_some()
            || layer.envelope.is_some()
            || layer.gradient.is_some()
            || layer.pattern.is_some()
            || layer.fill_token.is_some()
            || layer.stroke_token.is_some()
            || layer.instance.is_some()
            || !layer.keyframes.is_empty()
            || layer.span.is_some()
            || !layer.effects.is_empty()
        {
            return Err(
                "Choose an ordinary visible, editable, ungrouped path for the spine".into(),
            );
        }
        let matrix = layer
            .transform
            .unwrap_or(Matrix::IDENTITY)
            .compose(Matrix([
                layer.width / layer.view_width.ok_or("Missing spine view width")?,
                0.0,
                0.0,
                layer.height / layer.view_height.ok_or("Missing spine view height")?,
                layer.x,
                layer.y,
            ]))?;
        let [a, b, c, d, x, y] = matrix.0;
        let path = layer.d.as_ref().ok_or("Missing spine path")?;
        let segments = path
            .bounded_segments(MAX_PATH_COMMANDS)
            .map_err(|_| format!("A blend spine supports up to {MAX_PATH_COMMANDS} commands"))?;
        let mut normalized = String::new();
        for (index, segment) in segments.iter().enumerate() {
            if (index != 0 && segment.command == b'M') || segment.command == b'Z' {
                return Err("A blend spine requires a single open M/L/Q/C contour".into());
            }
            normalized.push(char::from(segment.command));
            for pair in segment.coordinates.chunks_exact(2) {
                let [u, v] = [pair[0].value, pair[1].value];
                let [px, py] = [a * u + c * v + x, b * u + d * v + y];
                if ![px, py].iter().all(|value| value.abs() <= MAX_COORD) {
                    return Err(
                        "Blend spine coordinates must be finite and within ±1000000 px".into(),
                    );
                }
                write!(&mut normalized, " {px} {py}").expect("write to string");
            }
            normalized.push(' ');
        }
        Ok(Self {
            d: normalized,
            reversed: false,
        })
    }

    pub(super) fn reverse(&mut self) {
        self.reversed = !self.reversed;
    }

    pub(super) fn samples(&self, steps: u8) -> Result<Vec<[f64; 2]>, String> {
        if self.d.len() > MAX_SPINE_BYTES {
            return Err("Blend spine exceeds 4096 bytes".into());
        }
        let path = crate::PathData::try_from(self.d.clone())?;
        let segments = path
            .bounded_segments(MAX_PATH_COMMANDS)
            .map_err(|_| format!("A blend spine supports up to {MAX_PATH_COMMANDS} commands"))?;
        if segments.iter().enumerate().any(|(i, segment)| {
            (i != 0 && segment.command == b'M')
                || segment.command == b'Z'
                || segment
                    .coordinates
                    .iter()
                    .any(|c| c.value.abs() > MAX_COORD)
        }) {
            return Err(
                "A blend spine requires a single open M/L/Q/C contour within ±1000000 px".into(),
            );
        }
        let mut points = crate::timeline::sample_blend_spine(&self.d, steps)
            .map_err(|error| format!("Invalid blend spine: {error}"))?;
        if self.reversed {
            points.reverse();
        }
        if points.first() == points.last() {
            return Err("Blend spine endpoints must be distinct".into());
        }
        Ok(points)
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}
