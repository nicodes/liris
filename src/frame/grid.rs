//! Row-major Canvas grid tracks and cell placement.

use super::{
    Align, Child, Frame, Justify, MAX_DIMENSION, MAX_WORK, Placement, cross_offset, filled,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

const MAX_TRACKS: u16 = 128;

pub(super) fn default_count() -> u16 {
    2
}

pub(super) fn is_default_count(value: &u16) -> bool {
    *value == default_count()
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Track {
    Fixed(f64),
    Auto,
    Fraction(f64),
}

impl<'de> Deserialize<'de> for Track {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Spec {
            Pixels(f64),
            Text(String),
        }

        match Spec::deserialize(deserializer)? {
            Spec::Pixels(pixels) if pixels > 0.0 && pixels <= MAX_DIMENSION => {
                Ok(Self::Fixed(pixels))
            }
            Spec::Text(text) if text == "auto" => Ok(Self::Auto),
            Spec::Text(text) => {
                let weight = text
                    .strip_suffix("fr")
                    .and_then(|value| value.parse::<f64>().ok())
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .ok_or_else(|| {
                        de::Error::custom(
                            "grid fractional track must use a positive finite fr weight",
                        )
                    })?;
                Ok(Self::Fraction(weight))
            }
            _ => Err(de::Error::custom(
                "grid fixed track must be a positive finite pixel size",
            )),
        }
    }
}

impl Serialize for Track {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Fixed(pixels) => serializer.serialize_f64(pixels),
            Self::Auto => serializer.serialize_str("auto"),
            Self::Fraction(weight) => serializer.collect_str(&format_args!("{weight}fr")),
        }
    }
}

pub(super) fn validate(frame: &Frame) -> Result<(), String> {
    for (count, tracks) in [
        (frame.columns, &frame.column_tracks),
        (frame.rows, &frame.row_tracks),
    ] {
        if !(1..=MAX_TRACKS).contains(&count) {
            return Err(format!(
                "grid columns and rows must be from 1 to {MAX_TRACKS}"
            ));
        }
        if !tracks.is_empty() && tracks.len() != usize::from(count) {
            return Err(
                "grid track array length must match the corresponding column or row count".into(),
            );
        }
    }
    Ok(())
}

pub(super) fn sizes(
    frame: &Frame,
    children: &[Child],
    work: &mut usize,
) -> Result<[Vec<f64>; 2], String> {
    let columns = usize::from(frame.columns);
    let rows = usize::from(frame.rows).max(children.len().div_ceil(columns));
    *work += columns + rows + children.len();
    if *work > MAX_WORK {
        return Err("frame layout exceeds its geometry work budget".into());
    }
    let mut intrinsic = [vec![0.0_f64; columns], vec![0.0_f64; rows]];
    for (index, child) in children.iter().enumerate() {
        for (axis, track) in [index % columns, index / columns].into_iter().enumerate() {
            let size = if child.rule.fill(axis) {
                child.rule.limits(axis).0
            } else {
                child.dimensions[axis]
            };
            intrinsic[axis][track] = intrinsic[axis][track].max(size);
        }
    }
    let (_, available) = frame.space();
    for (axis, axis_sizes) in intrinsic.iter_mut().enumerate() {
        let tracks = if axis == 0 {
            &frame.column_tracks
        } else {
            &frame.row_tracks
        };
        let hug = frame.hug(axis);
        let gap = if axis == 0 { frame.gap } else { frame.line_gap };
        let track_at = |index| tracks.get(index).copied().unwrap_or(Track::Fraction(1.0));
        let mut max_weight = 0.0_f64;
        let mut occupied = 0.0;
        for (index, size) in axis_sizes.iter_mut().enumerate() {
            match track_at(index) {
                Track::Fixed(px) => *size = px,
                Track::Auto => {}
                Track::Fraction(weight) if !hug => {
                    *size = 0.0;
                    max_weight = max_weight.max(weight);
                }
                Track::Fraction(_) => {}
            }
            occupied += *size;
        }
        if max_weight > 0.0 {
            let weight = |index| match track_at(index) {
                Track::Fraction(weight) => weight / max_weight,
                _ => 0.0,
            };
            let total = (0..axis_sizes.len()).map(weight).sum::<f64>();
            let remaining =
                (available[axis] - occupied - gap * axis_sizes.len().saturating_sub(1) as f64)
                    .max(0.0);
            for (index, size) in axis_sizes.iter_mut().enumerate() {
                if matches!(track_at(index), Track::Fraction(_)) {
                    *size = remaining * (weight(index) / total);
                }
            }
        }
    }
    Ok(intrinsic)
}

pub(super) fn gap_sum(frame: &Frame, axis: usize, tracks: usize) -> f64 {
    let gap = if axis == 0 { frame.gap } else { frame.line_gap };
    gap * tracks.saturating_sub(1) as f64
}

pub(super) fn plan(
    frame: &Frame,
    children: &[Child],
    work: &mut usize,
) -> Result<Vec<Placement>, String> {
    let sizes = sizes(frame, children, work)?;
    let (origin, _) = frame.space();
    let horizontal = match frame.justify {
        Justify::Center => Align::Center,
        Justify::End => Align::End,
        _ => Align::Start,
    };
    let offsets = std::array::from_fn::<_, 2, _>(|axis| {
        let mut cursor = origin[axis];
        let gap = if axis == 0 { frame.gap } else { frame.line_gap };
        sizes[axis]
            .iter()
            .map(|size| {
                let start = cursor;
                cursor += *size + gap;
                start
            })
            .collect::<Vec<_>>()
    });
    let columns = usize::from(frame.columns);
    children
        .iter()
        .enumerate()
        .map(|(index, child)| {
            let indices = [index % columns, index / columns];
            let mut dimensions = child.dimensions;
            let mut min = [0.0; 2];
            for (axis, align) in [horizontal, frame.align].into_iter().enumerate() {
                let track = indices[axis];
                let size = sizes[axis][track];
                if child.rule.fill(axis) {
                    dimensions[axis] = filled(size, child.rule.limits(axis))?;
                }
                min[axis] = offsets[axis][track] + cross_offset(align, size - dimensions[axis]);
            }
            let target = super::target_extent(min, dimensions)?;
            Ok(Placement {
                node: child.node,
                extent: child.extent,
                target,
                dimensions,
                rule: child.rule,
            })
        })
        .collect()
}
