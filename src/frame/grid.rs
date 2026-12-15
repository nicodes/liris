//! Row-major Canvas grid tracks and cell placement.

mod cells;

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

fn charge(work: &mut usize, cost: usize) -> Result<(), String> {
    *work += cost;
    if *work > MAX_WORK {
        return Err("frame layout exceeds its geometry work budget".into());
    }
    Ok(())
}

pub(super) fn sizes(
    frame: &Frame,
    children: &[Child],
    work: &mut usize,
) -> Result<[Vec<f64>; 2], String> {
    let (cells, rows) = cells::place(children, usize::from(frame.columns), work)?;
    track_sizes(frame, children, &cells, rows, work)
}

fn track_sizes(
    frame: &Frame,
    children: &[Child],
    cells: &[cells::Cell],
    rows: usize,
    work: &mut usize,
) -> Result<[Vec<f64>; 2], String> {
    let columns = usize::from(frame.columns);
    let rows = usize::from(frame.rows).max(rows);
    charge(work, columns + rows + children.len())?;
    let mut sizes = [vec![0.0_f64; columns], vec![0.0_f64; rows]];
    let (_, available) = frame.space();
    for (axis, axis_sizes) in sizes.iter_mut().enumerate() {
        let tracks = if axis == 0 {
            &frame.column_tracks
        } else {
            &frame.row_tracks
        };
        let hug = frame.hug(axis);
        let track_at = |index| tracks.get(index).copied().unwrap_or(Track::Fraction(1.0));
        let auto = |index| match track_at(index) {
            Track::Auto => true,
            Track::Fraction(_) => hug,
            Track::Fixed(_) => false,
        };
        let fraction = |index| match track_at(index) {
            Track::Fraction(weight) if !hug => weight,
            _ => 0.0,
        };
        for (index, size) in axis_sizes.iter_mut().enumerate() {
            if let Track::Fixed(px) = track_at(index) {
                *size = px;
            }
        }
        let intrinsic = |child: &Child| {
            if child.rule.fill(axis) {
                child.rule.limits(axis).0
            } else {
                child.dimensions[axis]
            }
        };
        for (child, cell) in children.iter().zip(cells) {
            let range = cell.tracks(axis);
            if range.len() == 1 && auto(range.start) {
                axis_sizes[range.start] = axis_sizes[range.start].max(intrinsic(child));
            }
        }
        for (child, cell) in children.iter().zip(cells) {
            let range = cell.tracks(axis);
            if range.len() <= 1 {
                continue;
            }
            charge(work, range.len())?;
            if range.clone().any(|index| fraction(index) > 0.0) {
                continue;
            }
            let count = range.clone().filter(|&index| auto(index)).count();
            if count == 0 {
                continue;
            }
            let used =
                axis_sizes[range.clone()].iter().sum::<f64>() + gap_sum(frame, axis, range.len());
            let extra = (intrinsic(child) - used).max(0.0) / count as f64;
            for index in range.filter(|&index| auto(index)) {
                axis_sizes[index] += extra;
            }
        }
        let max_weight = (0..axis_sizes.len()).map(fraction).fold(0.0_f64, f64::max);
        if max_weight > 0.0 {
            let weight = |index| fraction(index) / max_weight;
            let total = (0..axis_sizes.len()).map(weight).sum::<f64>();
            let occupied = axis_sizes.iter().sum::<f64>();
            let remaining =
                (available[axis] - occupied - gap_sum(frame, axis, axis_sizes.len())).max(0.0);
            for (index, size) in axis_sizes.iter_mut().enumerate() {
                if fraction(index) > 0.0 {
                    *size = remaining * (weight(index) / total);
                }
            }
        }
    }
    Ok(sizes)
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
    let (cells, rows) = cells::place(children, usize::from(frame.columns), work)?;
    let sizes = track_sizes(frame, children, &cells, rows, work)?;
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
    children
        .iter()
        .zip(cells)
        .map(|(child, cell)| {
            let mut dimensions = child.dimensions;
            let mut min = [0.0; 2];
            let alignment = [
                child.rule.horizontal.unwrap_or(horizontal),
                child.rule.vertical.unwrap_or(frame.align),
            ];
            for (axis, align) in alignment.into_iter().enumerate() {
                let tracks = cell.tracks(axis);
                charge(work, tracks.len())?;
                let track = tracks.start;
                let size =
                    gap_sum(frame, axis, tracks.len()) + sizes[axis][tracks].iter().sum::<f64>();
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
