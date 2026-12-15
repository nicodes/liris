//! Editable shape keys and deterministic closed-contour correspondence.

use std::{
    fmt::Write,
    sync::{Arc, OnceLock},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use crate::{Layer, Shape, path::PathData, present};

use super::{KeyProperty, Keyframe};

mod contours;
mod hints;
pub(crate) use hints::{Hint, HintEdit, HintSide};
pub(super) use hints::{protect_hinted_endpoints, validate_hints};

const MAX_PATH_BYTES: usize = 16 * 1024;
const MAX_SEGMENTS: usize = 128;
const MAX_CONTOURS: usize = 16;
const MAX_COORD: f64 = u32::MAX as f64;
pub(super) const MAX_SHAPE_KEYS: usize = 1024;
pub(super) const MAX_SHAPE_SEGMENTS: usize = 8192;

type Point = [f64; 2];
type Cubic = [Point; 4];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Rectangle,
    Ellipse,
    Path,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    kind: Kind,
    width: f64,
    height: f64,
    fill: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    d: Option<String>,
}

#[derive(Debug)]
struct Data {
    wire: Wire,
    rgb: [u8; 3],
    path: Option<PathData>,
    outlines: Vec<Vec<Cubic>>,
}

#[derive(Clone, Debug)]
pub(crate) struct ShapeKey(Arc<Data>);

impl<'de> Deserialize<'de> for ShapeKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_new(Wire::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl Serialize for ShapeKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.wire.serialize(serializer)
    }
}

impl PartialEq for ShapeKey {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || {
            let (a, b) = (&self.0, &other.0);
            a.wire.kind == b.wire.kind
                && a.wire.width == b.wire.width
                && a.wire.height == b.wire.height
                && a.rgb == b.rgb
                && a.wire.d == b.wire.d
        }
    }
}

impl ShapeKey {
    fn try_new(wire: Wire) -> Result<Self, String> {
        if [wire.width, wire.height]
            .into_iter()
            .any(|value| !(value > 0.0 && value <= MAX_COORD))
        {
            return Err(
                "shape key width and height must be positive and at most 4294967295".into(),
            );
        }
        if wire.kind == Kind::Ellipse && (wire.width * 0.5 == 0.0 || wire.height * 0.5 == 0.0) {
            return Err("ellipse shape key radii must be representable as positive values".into());
        }
        let hex = wire
            .fill
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or("shape key fill must be #RRGGBB")?;
        let rgb = u32::from_str_radix(hex, 16).map_err(|_| "shape key fill must be #RRGGBB")?;
        let rgb = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
        let (path, outlines) = match (wire.kind, wire.d.as_deref()) {
            (Kind::Path, Some(d)) if d.len() <= MAX_PATH_BYTES => {
                let path = PathData::try_from(d.to_owned())?;
                let outlines = path_outlines(&path)?;
                (Some(path), outlines)
            }
            (Kind::Path, Some(_)) => {
                return Err(format!("shape key path exceeds {MAX_PATH_BYTES} bytes"));
            }
            (Kind::Path, None) => return Err("a path shape key requires d".into()),
            (_, None) => (None, Vec::new()),
            (_, Some(_)) => return Err("only path shape keys accept d".into()),
        };
        Ok(Self(Arc::new(Data {
            wire,
            rgb,
            path,
            outlines,
        })))
    }

    pub(super) fn cost(&self) -> usize {
        self.0.outlines.iter().map(Vec::len).sum::<usize>().max(8)
    }

    pub(super) fn is_compound(&self) -> bool {
        self.0.outlines.len() > 1
    }

    fn exact(&self, layer: &mut Layer) {
        let data = &self.0;
        let kind = match data.wire.kind {
            Kind::Rectangle => Shape::Rectangle,
            Kind::Ellipse => Shape::Ellipse,
            Kind::Path => Shape::Path,
        };
        set_pose(
            layer,
            kind,
            data.wire.width,
            data.wire.height,
            data.wire.fill.clone(),
            data.path.clone(),
        );
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ShapeCache(OnceLock<Result<Arc<Track>, String>>);

#[derive(Debug)]
struct Track {
    indices: Vec<usize>,
    pairs: Vec<Option<Pair>>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Pair {
    Single(ContourPair),
    Compound { contours: Vec<ContourPair> },
}

#[derive(Debug, Serialize)]
struct ContourPair {
    a: Vec<f64>,
    b: Vec<f64>,
}

#[derive(Serialize)]
pub(crate) struct ShapeSegment<'a> {
    from: u32,
    to: u32,
    #[serde(flatten)]
    pair: &'a Pair,
}

impl ShapeCache {
    pub(super) fn clear(&mut self) {
        self.0.take();
    }
    fn get(&self, keys: &[Keyframe]) -> Result<&Track, String> {
        self.0
            .get_or_init(|| {
                let indices = keys
                    .iter()
                    .enumerate()
                    .filter_map(|(i, key)| key.shape.as_ref().map(|_| i))
                    .collect::<Vec<_>>();
                let pairs = indices
                    .windows(2)
                    .map(|pair| {
                        let a = keys[pair[0]].shape.as_ref().expect("shape key");
                        let b = keys[pair[1]].shape.as_ref().expect("shape key");
                        let hints = &keys[pair[0]].hints;
                        if !hints.is_empty()
                            && let Some(pair) = hints::correspondence(a, b, hints)?
                        {
                            return Ok(Some(pair));
                        }
                        Ok(Pair::new(a, b))
                    })
                    .collect::<Result<_, String>>()?;
                Ok(Arc::new(Track { indices, pairs }))
            })
            .as_deref()
            .map_err(Clone::clone)
    }
}

impl Layer {
    pub(crate) fn has_shape_keys(&self) -> bool {
        self.keyframes.iter().any(|key| key.shape.is_some())
    }

    pub(super) fn prepare_shape_keys(&self) -> Result<(), String> {
        if self.has_shape_keys() {
            self.shape_cache.get(&self.keyframes)?;
        }
        Ok(())
    }

    pub(crate) fn shape_segments(&self) -> Vec<ShapeSegment<'_>> {
        if !self.has_shape_keys() {
            return Vec::new();
        }
        let Ok(track) = self.shape_cache.get(&self.keyframes) else {
            return Vec::new();
        };
        track
            .indices
            .windows(2)
            .zip(&track.pairs)
            .filter_map(|(indices, pair)| {
                let pair = pair.as_ref()?;
                Some(ShapeSegment {
                    from: self.keyframes[indices[0]].frame,
                    to: self.keyframes[indices[1]].frame,
                    pair,
                })
            })
            .collect()
    }

    pub(crate) fn apply_shape_key(&mut self, frame: u32) -> Result<(), String> {
        if !self.has_shape_keys() {
            return Ok(());
        }
        let track = self.shape_cache.get(&self.keyframes)?;
        let split = track
            .indices
            .partition_point(|&i| self.keyframes[i].frame <= frame);
        let previous = split
            .checked_sub(1)
            .map(|i| &self.keyframes[track.indices[i]]);
        let next = track.indices.get(split).map(|&i| &self.keyframes[i]);
        let (Some(previous), Some(next)) = (previous, next) else {
            let exact = previous
                .or(next)
                .and_then(|key| key.shape.clone())
                .expect("shape key");
            exact.exact(self);
            return Ok(());
        };
        let a = previous.shape.clone().expect("shape key");
        let b = next.shape.as_ref().expect("shape key");
        let curve = KeyProperty::Shape.easing(previous);
        if frame == previous.frame || curve.is_some_and(|curve| curve.is_hold()) {
            a.exact(self);
            return Ok(());
        }
        let t = f64::from(frame - previous.frame) / f64::from(next.frame - previous.frame);
        let t = curve.and_then(|curve| curve.eased(t)).unwrap_or(t);
        let width = mix(a.0.wire.width, b.0.wire.width, t);
        let height = mix(a.0.wire.height, b.0.wire.height, t);
        let [r, g, b_channel] = std::array::from_fn::<_, 3, _>(|i| {
            mix(f64::from(a.0.rgb[i]), f64::from(b.0.rgb[i]), t).round() as u8
        });
        let fill = format!("#{r:02x}{g:02x}{b_channel:02x}");
        let (kind, d) = if let Some(pair) = &track.pairs[split - 1] {
            (Shape::Path, Some(pair.at(t)?))
        } else {
            (
                if a.0.wire.kind == Kind::Rectangle {
                    Shape::Rectangle
                } else {
                    Shape::Ellipse
                },
                None,
            )
        };
        set_pose(self, kind, width, height, fill, d);
        Ok(())
    }
}

fn set_pose(
    layer: &mut Layer,
    kind: Shape,
    width: f64,
    height: f64,
    fill: String,
    d: Option<PathData>,
) {
    layer.kind = kind;
    layer.width = width;
    layer.height = height;
    layer.fill = fill;
    layer.fill_token = None;
    layer.view_width = d.as_ref().map(|_| width);
    layer.view_height = d.as_ref().map(|_| height);
    layer.d = d;
}

impl Pair {
    fn new(a: &ShapeKey, b: &ShapeKey) -> Option<Self> {
        if a.is_compound() || b.is_compound() {
            return Some(Self::Compound {
                contours: contours::match_outlines(a, b),
            });
        }
        let ka = a.0.wire.kind;
        let kb = b.0.wire.kind;
        if ka == kb && ka != Kind::Path {
            return None;
        }
        let contact = ka != Kind::Path && kb != Kind::Path;
        let first = contour(a, contact);
        let second = contour(b, contact);
        if !contact {
            return Some(Self::Single(ContourPair::aligned(first, second)));
        }
        Some(Self::from_contours(&first, &second))
    }

    fn from_contours(first: &[Cubic], second: &[Cubic]) -> Self {
        Self::Single(ContourPair::new(first, second))
    }

    fn at(&self, t: f64) -> Result<PathData, String> {
        let contours = match self {
            Self::Single(contour) => std::slice::from_ref(contour),
            Self::Compound { contours } => contours.as_slice(),
        };
        let mut d = String::new();
        for contour in contours {
            if !d.is_empty() {
                d.push(' ');
            }
            contour.write_at(&mut d, t);
        }
        PathData::try_from(d)
    }
}

impl ContourPair {
    fn aligned(mut first: Vec<Cubic>, mut second: Vec<Cubic>) -> Self {
        // Keep the authored start anchored when reversing the target winding.
        if area(&first) * area(&second) < 0.0 {
            second.reverse();
            for segment in &mut second {
                segment.reverse();
            }
        }
        let count = first.len().max(second.len());
        subdivide(&mut first, count);
        subdivide(&mut second, count);
        align(&first, &mut second);
        Self::new(&first, &second)
    }

    fn new(first: &[Cubic], second: &[Cubic]) -> Self {
        let flatten = |segments: &[Cubic]| {
            segments[0][0]
                .into_iter()
                .chain(
                    segments
                        .iter()
                        .flat_map(|segment| segment[1..].iter().flatten().copied()),
                )
                .collect()
        };
        Self {
            a: flatten(first),
            b: flatten(second),
        }
    }

    fn write_at(&self, d: &mut String, t: f64) {
        let value = |i: usize| mix(self.a[i], self.b[i], t);
        write!(d, "M{} {}", value(0), value(1)).unwrap();
        for i in (2..self.a.len()).step_by(6) {
            write!(
                d,
                " C{} {} {} {} {} {}",
                value(i),
                value(i + 1),
                value(i + 2),
                value(i + 3),
                value(i + 4),
                value(i + 5)
            )
            .unwrap();
        }
        d.push_str(" Z");
    }
}

// Weighted form keeps positive dimensions positive even at very different scales.
fn mix(a: f64, b: f64, t: f64) -> f64 {
    if a == b { a } else { a * (1.0 - t) + b * t }
}

fn contour(key: &ShapeKey, contact: bool) -> Vec<Cubic> {
    let data = &key.0;
    let (w, h) = (data.wire.width, data.wire.height);
    let (rw, rh) = (w * 0.5, h * 0.5);
    match data.wire.kind {
        Kind::Path => data.outlines[0].clone(),
        Kind::Rectangle => {
            let vertices: &[Point] = if contact {
                &[
                    [rw, 0.0],
                    [w, 0.0],
                    [w, rh],
                    [w, h],
                    [rw, h],
                    [0.0, h],
                    [0.0, rh],
                    [0.0, 0.0],
                ]
            } else {
                &[[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
            };
            vertices
                .iter()
                .copied()
                .zip(vertices.iter().copied().cycle().skip(1))
                .map(|(a, b)| line(a, b))
                .collect()
        }
        Kind::Ellipse => {
            let count = if contact { 8 } else { 4 };
            let delta = std::f64::consts::TAU / f64::from(count);
            let k = 4.0 / 3.0 * (delta / 4.0).tan();
            let edge = |index: i32| {
                let angle = (f64::from(index) * delta) - std::f64::consts::FRAC_PI_2;
                let (sin, cos) = angle.sin_cos();
                let [sin, cos] = [sin, cos].map(|v| if v.abs() < 1e-15 { 0.0 } else { v });
                (
                    [rw * (1.0 + cos), rh * (1.0 + sin)],
                    [-k * rw * sin, k * rh * cos],
                )
            };
            (0..count)
                .map(|i| {
                    let (a, out) = edge(i);
                    let (b, incoming) = edge((i + 1) % count);
                    [
                        a,
                        [a[0] + out[0], a[1] + out[1]],
                        [b[0] - incoming[0], b[1] - incoming[1]],
                        b,
                    ]
                })
                .collect()
        }
    }
}

fn path_outlines(path: &PathData) -> Result<Vec<Vec<Cubic>>, String> {
    const INVALID: &str = "shape key paths require nonempty closed contours, each ending in Z";
    let too_many = || format!("shape key paths support at most {MAX_SEGMENTS} segments in total");
    let mut result = Vec::new();
    let mut outline = Vec::new();
    let (mut start, mut last) = (None, [0.0; 2]);
    let (mut commands, mut edges) = (0, 0);
    for segment in path.segments() {
        if segment
            .coordinates
            .iter()
            .any(|coordinate| coordinate.value.abs() > MAX_COORD)
        {
            return Err("shape key path coordinates exceed the local geometry limit".into());
        }
        let at = |i: usize| {
            [
                segment.coordinates[2 * i].value,
                segment.coordinates[2 * i + 1].value,
            ]
        };
        if segment.command == b'M' {
            if start.is_some() {
                return Err(INVALID.into());
            }
            if result.len() == MAX_CONTOURS {
                return Err(format!(
                    "shape key paths support at most {MAX_CONTOURS} contours"
                ));
            }
            last = at(0);
            start = Some(last);
            continue;
        }
        let origin = start.ok_or(INVALID)?;
        let closed = segment.command == b'Z';
        if !closed {
            commands += 1;
            if commands > MAX_SEGMENTS {
                return Err(too_many());
            }
        }
        let cubic = match segment.command {
            b'Z' => line(last, origin),
            b'L' => line(last, at(0)),
            b'Q' => {
                let c = at(0);
                let end = at(1);
                [
                    last,
                    blend(last, c, 2.0 / 3.0),
                    blend(end, c, 2.0 / 3.0),
                    end,
                ]
            }
            b'C' => [last, at(0), at(1), at(2)],
            _ => unreachable!("checked path command"),
        };
        last = cubic[3];
        if cubic.iter().any(|&point| point != cubic[0]) {
            edges += 1;
            if edges > MAX_SEGMENTS {
                return Err(too_many());
            }
            outline.push(cubic);
        }
        if closed {
            if outline.is_empty() {
                return Err(INVALID.into());
            }
            result.push(std::mem::take(&mut outline));
            start = None;
        }
    }
    if start.is_some() || result.is_empty() {
        return Err(INVALID.into());
    }
    Ok(result)
}

fn line(a: Point, b: Point) -> Cubic {
    [a, blend(a, b, 1.0 / 3.0), blend(a, b, 2.0 / 3.0), b]
}
fn blend(a: Point, b: Point, t: f64) -> Point {
    [mix(a[0], b[0], t), mix(a[1], b[1], t)]
}

fn area(segments: &[Cubic]) -> f64 {
    let mut result = 0.0;
    for &[a, b, c, d] in segments {
        // Exact integral of x dy - y dx for a cubic Bézier.
        let cross = |p: Point, q: Point| p[0] * q[1] - p[1] * q[0];
        result += (6.0 * cross(a, b)
            + 3.0 * cross(a, c)
            + cross(a, d)
            + 3.0 * cross(b, c)
            + 3.0 * cross(b, d)
            + 6.0 * cross(c, d))
            / 10.0;
    }
    result
}

fn subdivide(curves: &mut Vec<Cubic>, count: usize) {
    while curves.len() < count {
        let distance = |a: Point, b: Point| (b[0] - a[0]).hypot(b[1] - a[1]);
        let mut best = 0;
        let mut longest = 0.0;
        for (i, curve) in curves.iter().enumerate() {
            let chord = distance(curve[0], curve[3]);
            let polygon = curve.windows(2).map(|p| distance(p[0], p[1])).sum::<f64>();
            let size = (chord + polygon) * 0.5;
            if size > longest {
                best = i;
                longest = size;
            }
        }
        let [a, b, c, d] = curves[best];
        let ab = blend(a, b, 0.5);
        let bc = blend(b, c, 0.5);
        let cd = blend(c, d, 0.5);
        let abc = blend(ab, bc, 0.5);
        let bcd = blend(bc, cd, 0.5);
        let middle = blend(abc, bcd, 0.5);
        curves[best] = [a, ab, abc, middle];
        curves.insert(best + 1, [middle, bcd, cd, d]);
    }
}

fn align(first: &[Cubic], second: &mut [Cubic]) {
    let normalize = |curves: &[Cubic]| {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for point in curves.iter().flatten() {
            for i in 0..2 {
                min[i] = min[i].min(point[i]);
                max[i] = max[i].max(point[i]);
            }
        }
        let span = [max[0] - min[0], max[1] - min[1]];
        curves
            .iter()
            .map(|curve| {
                std::array::from_fn::<_, 2, _>(|i| {
                    if span[i] > 0.0 {
                        (curve[0][i] - min[i]) / span[i]
                    } else {
                        0.5
                    }
                })
            })
            .collect::<Vec<_>>()
    };
    let a = normalize(first);
    let b = normalize(second);
    let (mut best, mut distance) = (0, f64::INFINITY);
    for offset in 0..a.len() {
        let score = a
            .iter()
            .zip(b.iter().cycle().skip(offset))
            .map(|(a, b)| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2))
            .sum::<f64>();
        if score < distance - 1e-12 {
            best = offset;
            distance = score;
        }
    }
    second.rotate_left(best);
}

#[cfg(test)]
mod tests;
