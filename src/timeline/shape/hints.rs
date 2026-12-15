use kurbo::{CubicBez, ParamCurve, ParamCurveNearest};
use serde::{Deserialize, Serialize};

use super::{Cubic, Layer, Pair, Point, ShapeKey, area, contour, present};
use crate::Document;
use crate::timeline::Keyframe;

const MAX_HINTS: usize = 26;
const MAX_HINT_WORK: usize = 32_768;
const ARC_STEPS: usize = 32;
const POSITION_EPSILON: f64 = 1e-10;

fn require_single_contours(a: &ShapeKey, b: &ShapeKey) -> Result<(), String> {
    if a.is_compound() || b.is_compound() {
        return Err("shape hints require single-contour shapes at both endpoints".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hint {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    start: Option<Point>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    end: Option<Point>,
}

impl Hint {
    pub(crate) fn is_complete(&self) -> bool {
        self.start.is_some() && self.end.is_some()
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum HintSide {
    Start,
    End,
}

pub(crate) enum HintEdit {
    Add {
        start: Option<Point>,
        end: Option<Point>,
    },
    Move {
        hint: String,
        side: HintSide,
        point: Point,
    },
    Remove(String),
    Clear,
}

impl Document {
    pub(crate) fn edit_hints(
        &mut self,
        id: &str,
        frame: u32,
        edit: HintEdit,
    ) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        self.require_timeline()?.require_frame(frame)?;
        let layer = &mut self.layers[index];
        let i = layer
            .keyframes
            .binary_search_by_key(&frame, |key| key.frame)
            .map_err(|_| "shape hints require an outgoing shape key")?;
        let (keys, right) = layer.keyframes.split_at_mut(i + 1);
        let key = &mut keys[i];
        let a = key
            .shape
            .as_ref()
            .ok_or("shape hints require an outgoing shape key")?;
        let b = right
            .iter()
            .find_map(|key| key.shape.as_ref())
            .ok_or("shape hints require a following shape key")?;
        require_single_contours(a, b)?;
        let snap = |shape: &ShapeKey, point| {
            let outline = Outline::new(contour(shape, false))?;
            Ok::<_, String>(outline.nearest(point)?.point)
        };
        match edit {
            HintEdit::Add { start, end } => {
                if key.hints.len() == MAX_HINTS {
                    return Err("a shape key supports at most 26 hints".into());
                }
                key.hints.push(Hint {
                    start: start.map(|point| snap(a, point)).transpose()?,
                    end: end.map(|point| snap(b, point)).transpose()?,
                });
            }
            HintEdit::Move { hint, side, point } => {
                let index = letter(&hint, key.hints.len())?;
                let h = &mut key.hints[index];
                match side {
                    HintSide::Start => h.start = Some(snap(a, point)?),
                    HintSide::End => h.end = Some(snap(b, point)?),
                }
            }
            HintEdit::Remove(hint) => {
                key.hints.remove(letter(&hint, key.hints.len())?);
            }
            HintEdit::Clear => key.hints.clear(),
        }
        layer.shape_cache.clear();
        Ok(())
    }
}

fn letter(name: &str, len: usize) -> Result<usize, String> {
    match name.as_bytes() {
        [letter @ b'a'..=b'z'] if usize::from(letter - b'a') < len => {
            Ok(usize::from(letter - b'a'))
        }
        _ => Err(format!("unknown shape hint {name:?}")),
    }
}

pub(in crate::timeline) fn protect_hinted_endpoints(
    keys: &[Keyframe],
    frame: u32,
    replacement: Option<&ShapeKey>,
) -> Result<(), String> {
    let index = keys.partition_point(|key| key.frame < frame);
    let previous = keys[..index].iter().rev().find(|key| key.shape.is_some());
    let current = keys.get(index).filter(|key| key.frame == frame);
    if let (Some(current), Some(replacement)) =
        (current.and_then(|key| key.shape.as_ref()), replacement)
    {
        let (a, b) = (&current.0.wire, &replacement.0.wire);
        if a.kind == b.kind && a.width == b.width && a.height == b.height && a.d == b.d {
            return Ok(());
        }
    }
    if previous.is_some_and(|key| !key.hints.is_empty())
        || current.is_some_and(|key| !key.hints.is_empty())
    {
        return Err("clear_hints before changing the endpoints of a hinted shape tween".into());
    }
    Ok(())
}

pub(in crate::timeline) fn validate_hints(layers: &[Layer]) -> Result<(), String> {
    let mut work = 0usize;
    for layer in layers {
        let mut next = None::<&ShapeKey>;
        let mut hinted = false;
        for key in layer.keyframes.iter().rev() {
            if !key.hints.is_empty() {
                hinted = true;
                let a = key
                    .shape
                    .as_ref()
                    .ok_or("shape hints require an outgoing shape key")?;
                let b = next.ok_or("shape hints require a following shape key")?;
                if key.hints.len() > MAX_HINTS {
                    return Err("a shape key supports at most 26 hints".into());
                }
                work += key.hints.len() * (a.cost() + b.cost());
                if work > MAX_HINT_WORK {
                    return Err("document exceeds the shape hint geometry budget".into());
                }
            }
            if key.shape.is_some() {
                next = key.shape.as_ref();
            }
        }
        if hinted {
            layer
                .prepare_shape_keys()
                .map_err(|err| format!("shape hints on layer {:?}: {err}", layer.id))?;
        }
    }
    Ok(())
}

struct Piece {
    curve: CubicBez,
    start: f64,
    arc: [f64; ARC_STEPS + 1],
}

impl Piece {
    fn distance(&self, t: f64) -> f64 {
        let scaled = t * ARC_STEPS as f64;
        let i = (scaled as usize).min(ARC_STEPS - 1);
        self.start + super::mix(self.arc[i], self.arc[i + 1], scaled - i as f64)
    }

    fn param(&self, distance: f64) -> f64 {
        let local = (distance - self.start).clamp(0.0, self.arc[ARC_STEPS]);
        let i = self
            .arc
            .partition_point(|&sample| sample <= local)
            .saturating_sub(1)
            .min(ARC_STEPS - 1);
        let step = self.arc[i + 1] - self.arc[i];
        let offset = if step > 0.0 {
            (local - self.arc[i]) / step
        } else {
            0.0
        };
        (i as f64 + offset) / ARC_STEPS as f64
    }
}

struct Outline {
    pieces: Vec<Piece>,
    length: f64,
}

struct Anchor {
    point: Point,
    distance: f64,
}

impl Outline {
    fn new(cubics: Vec<Cubic>) -> Result<Self, String> {
        let mut length = 0.0;
        let mut pieces = Vec::with_capacity(cubics.len());
        for [a, b, c, d] in cubics {
            let curve = CubicBez::new((a[0], a[1]), (b[0], b[1]), (c[0], c[1]), (d[0], d[1]));
            let mut point = curve.p0;
            let mut arc = [0.0; ARC_STEPS + 1];
            let mut span = 0.0;
            for (i, distance) in arc.iter_mut().enumerate().skip(1) {
                let next = curve.eval(i as f64 / ARC_STEPS as f64);
                span += point.distance(next);
                *distance = span;
                point = next;
            }
            if length + span > length {
                pieces.push(Piece {
                    curve,
                    start: length,
                    arc,
                });
                length += span;
            } else if span > 0.0 {
                return Err("shape hint contour exceeds the arc-length precision limit".into());
            }
        }
        if pieces.is_empty() {
            return Err("shape hints require a nonzero contour length".into());
        }
        Ok(Self { pieces, length })
    }

    fn nearest(&self, point: Point) -> Result<Anchor, String> {
        if point
            .iter()
            .any(|v| !v.is_finite() || v.abs() > super::MAX_COORD)
        {
            return Err("shape hint coordinates exceed the local geometry limit".into());
        }
        let p = kurbo::Point::new(point[0], point[1]);
        let (piece, nearest) = self
            .pieces
            .iter()
            .map(|piece| (piece, piece.curve.nearest(p, 1e-9)))
            .min_by(|a, b| a.1.distance_sq.total_cmp(&b.1.distance_sq))
            .expect("nonzero contour");
        let t = nearest.t.clamp(0.0, 1.0);
        let snapped = piece.curve.eval(t);
        Ok(Anchor {
            point: [snapped.x, snapped.y],
            distance: piece.distance(t).rem_euclid(self.length),
        })
    }

    fn validated_anchor(&self, point: Point) -> Result<f64, String> {
        let nearest = self.nearest(point)?;
        let tolerance = 2e-7 + point[0].abs().max(point[1].abs()) * (64.0 * f64::EPSILON);
        if (nearest.point[0] - point[0]).hypot(nearest.point[1] - point[1]) > tolerance {
            return Err("stored shape hint must lie on its contour".into());
        }
        Ok(nearest.distance)
    }

    fn breaks(&self, start: f64, length: f64) -> impl Iterator<Item = f64> + '_ {
        self.pieces.iter().filter_map(move |piece| {
            let distance = (piece.start - start).rem_euclid(self.length);
            (distance > self.length * POSITION_EPSILON
                && length - distance > self.length * POSITION_EPSILON)
                .then_some(distance / length)
        })
    }

    fn section(&self, start: f64, length: f64, a: f64, b: f64) -> Cubic {
        let lo = start + length * a;
        let hi = start + length * b;
        let wrap = ((lo + hi) * 0.5 / self.length).floor() * self.length;
        let center = (lo + hi) * 0.5 - wrap;
        let index = self
            .pieces
            .partition_point(|piece| piece.start <= center)
            .saturating_sub(1);
        let piece = &self.pieces[index];
        let curve = piece
            .curve
            .subsegment(piece.param(lo - wrap)..piece.param(hi - wrap));
        [curve.p0, curve.p1, curve.p2, curve.p3].map(|p| [p.x, p.y])
    }
}

/// Return optional correspondence. Pending hints still undergo persistence validation.
pub(super) fn correspondence(
    a: &ShapeKey,
    b: &ShapeKey,
    hints: &[Hint],
) -> Result<Option<Pair>, String> {
    require_single_contours(a, b)?;
    let first = contour(a, false);
    let mut second = contour(b, false);
    if area(&first) * area(&second) < 0.0 {
        second.reverse();
        for curve in &mut second {
            curve.reverse();
        }
    }
    let a = Outline::new(first)?;
    let b = Outline::new(second)?;
    let mut pairs = Vec::new();
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for hint in hints {
        let start = hint
            .start
            .map(|point| a.validated_anchor(point))
            .transpose()?;
        let end = hint
            .end
            .map(|point| b.validated_anchor(point))
            .transpose()?;
        starts.extend(start);
        ends.extend(end);
        if let (Some(start), Some(end)) = (start, end) {
            pairs.push((start, end));
        }
    }
    let check_unique = |mut positions: Vec<f64>, length: f64| {
        positions.sort_by(f64::total_cmp);
        let resolution = length * POSITION_EPSILON;
        let adjacent = positions
            .windows(2)
            .any(|pair| pair[1] - pair[0] <= resolution);
        let wraps = positions.len() > 1
            && length - positions[positions.len() - 1] + positions[0] <= resolution;
        if adjacent || wraps {
            Err("shape hints have duplicate contour positions")
        } else {
            Ok(())
        }
    };
    check_unique(starts, a.length)?;
    check_unique(ends, b.length)?;
    if pairs.is_empty() {
        return Ok(None);
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut a_walk = 0.0;
    let mut b_walk = 0.0;
    let mut segments = (Vec::new(), Vec::new());
    for (&(start, end), &(next_start, next_end)) in pairs.iter().zip(pairs.iter().cycle().skip(1)) {
        let (a_len, b_len) = if pairs.len() == 1 {
            (a.length, b.length)
        } else {
            (
                (next_start - start).rem_euclid(a.length),
                (next_end - end).rem_euclid(b.length),
            )
        };
        a_walk += a_len;
        b_walk += b_len;
        if a_walk > a.length * (1.0 + POSITION_EPSILON)
            || b_walk > b.length * (1.0 + POSITION_EPSILON)
        {
            return Err("active shape hints conflict with the cyclic contour order".into());
        }
        let mut fractions = vec![0.0, 1.0];
        fractions.extend(a.breaks(start, a_len));
        fractions.extend(b.breaks(end, b_len));
        fractions.sort_by(f64::total_cmp);
        fractions.dedup();
        for window in fractions.windows(2) {
            segments
                .0
                .push(a.section(start, a_len, window[0], window[1]));
            segments.1.push(b.section(end, b_len, window[0], window[1]));
        }
    }
    Ok(Some(Pair::from_contours(&segments.0, &segments.1)))
}
