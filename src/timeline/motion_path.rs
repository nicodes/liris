//! Arc-length motion paths attached to the first key of each interval.

use std::sync::{Arc, OnceLock};

use kurbo::{CubicBez, Line, ParamCurve, ParamCurveDeriv, PathSeg, Point, QuadBez, Vec2};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use super::{Keyframe, Timeline, TimingCurve};
use crate::{Document, Layer, Matrix, Shape, groups::Hierarchy, path::PathData, present};
use std::{collections::BTreeMap, fmt::Write};

const MAX_PATH_BYTES: usize = 16 * 1024;
const MAX_PATH_SEGMENTS: usize = 128;
const MAX_TOTAL_SEGMENTS: usize = 8_192;
const MAX_TOTAL_FRAMES: usize = 65_536;
const MAX_COORD: f64 = u32::MAX as f64;
const CURVE_STEPS: usize = 64;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MotionPin {
    anchor: usize,
    frame: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RelativePin {
    anchor: usize,
    offset: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    duration: u32,
    d: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guide: Option<String>,
    #[serde(default)]
    orient: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    ease: Option<TimingCurve>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pins: Vec<RelativePin>,
}

#[derive(Clone, Debug)]
pub(crate) struct MotionPath(Arc<Data>);

#[derive(Debug)]
struct Data {
    wire: Wire,
    segments: Vec<PathSeg>,
    validation: OnceLock<Result<(), String>>,
    samples: OnceLock<Result<Vec<[f64; 3]>, String>>,
}

impl<'de> Deserialize<'de> for MotionPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(Wire::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl Serialize for MotionPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.wire.serialize(serializer)
    }
}

impl MotionPath {
    fn new(wire: Wire) -> Result<Self, String> {
        if !(1..MAX_TOTAL_FRAMES as u32).contains(&wire.duration) {
            return Err(
                "motion path needs a positive duration within the sampled frame budget".into(),
            );
        }
        if matches!(wire.ease.as_ref(), Some(TimingCurve::Points(_))) {
            return Err("Intermediate easing points are only available on position keys".into());
        }
        if wire
            .ease
            .as_ref()
            .and_then(TimingCurve::controls)
            .is_some_and(|controls| controls.iter().any(|c| !(0.0..=1.0).contains(c)))
        {
            return Err("motion path ease controls must be finite and between 0 and 1".into());
        }
        if wire.d.len() > MAX_PATH_BYTES {
            return Err("motion path exceeds 16384 bytes".into());
        }
        let path = PathData::try_from(wire.d.clone())?;
        let mut segments = Vec::new();
        let mut current = Point::ZERO;
        let mut first = Point::ZERO;
        let mut closed = false;
        for (i, segment) in path.segments().into_iter().enumerate() {
            if closed || i > 0 && segment.command == b'M' {
                return Err("motion path must be a single continuous contour".into());
            }
            if segment
                .coordinates
                .iter()
                .any(|coordinate| coordinate.value.abs() > MAX_COORD)
            {
                return Err("motion path coordinates exceed the local geometry limit".into());
            }
            let at = |i: usize| {
                Point::new(
                    segment.coordinates[2 * i].value,
                    segment.coordinates[2 * i + 1].value,
                )
            };
            let piece: PathSeg = match segment.command {
                b'M' => {
                    current = at(0);
                    first = current;
                    continue;
                }
                b'L' => Line::new(current, at(0)).into(),
                b'Q' => QuadBez::new(current, at(0), at(1)).into(),
                b'C' => CubicBez::new(current, at(0), at(1), at(2)).into(),
                b'Z' => {
                    closed = true;
                    if current == first {
                        continue;
                    }
                    Line::new(current, first).into()
                }
                _ => unreachable!("validated path segment"),
            };
            current = piece.end();
            segments.push(piece);
            if segments.len() > MAX_PATH_SEGMENTS {
                return Err(format!("motion path exceeds {MAX_PATH_SEGMENTS} segments"));
            }
        }
        if segments.is_empty() {
            return Err("motion path requires drawable geometry".into());
        }
        let mut previous = (0, 0);
        for pin in &wire.pins {
            if pin.anchor <= previous.0
                || pin.anchor >= segments.len()
                || pin.offset <= previous.1
                || pin.offset >= wire.duration
            {
                return Err(
                    "motion path pins must have strictly increasing interior anchors and frames"
                        .into(),
                );
            }
            previous = (pin.anchor, pin.offset);
        }
        Ok(Self(Arc::new(Data {
            wire,
            segments,
            validation: OnceLock::new(),
            samples: OnceLock::new(),
        })))
    }

    pub(crate) fn duration(&self) -> u32 {
        self.0.wire.duration
    }

    fn samples(&self) -> Result<&[[f64; 3]], String> {
        self.0
            .samples
            .get_or_init(|| self.build_samples())
            .as_deref()
            .map_err(Clone::clone)
    }

    fn build_samples(&self) -> Result<Vec<[f64; 3]>, String> {
        let wire = &self.0.wire;
        let path = ArcTrack::new(&self.0.segments, wire.orient)?;
        let mut output = Vec::with_capacity(wire.duration as usize + 1);
        let mut previous = RelativePin {
            anchor: 0,
            offset: 0,
        };
        let end = RelativePin {
            anchor: self.0.segments.len(),
            offset: wire.duration,
        };
        for pin in wire.pins.iter().copied().chain([end]) {
            let start = path.anchor(previous.anchor);
            let finish = path.anchor(pin.anchor);
            for frame in previous.offset..pin.offset {
                let time =
                    f64::from(frame - previous.offset) / f64::from(pin.offset - previous.offset);
                let amount = if wire.ease.as_ref().is_some_and(TimingCurve::is_hold) {
                    0.0
                } else {
                    wire.ease
                        .as_ref()
                        .and_then(|ease| ease.eased(time))
                        .unwrap_or(time)
                };
                output.push(path.sample(start + (finish - start) * amount));
            }
            previous = pin;
        }
        output.push(path.sample(path.anchor(end.anchor)));
        Ok(output)
    }
}

// Draw uses the same bounded arc-length sampler as motion paths, without easing.
pub(crate) fn sample_blend_spine(d: &str, steps: u8) -> Result<Vec<[f64; 2]>, String> {
    let path = MotionPath::new(Wire {
        d: d.to_owned(),
        duration: u32::from(steps) + 1,
        guide: None,
        orient: false,
        ease: None,
        pins: Vec::new(),
    })?;
    let mut samples = path
        .samples()?
        .iter()
        .map(|&[x, y, _]| [x, y])
        .collect::<Vec<_>>();
    let start = path.0.segments.first().expect("validated spine").start();
    let end = path.0.segments.last().expect("validated spine").end();
    samples[0] = [start.x, start.y];
    *samples.last_mut().expect("spine includes both ends") = [end.x, end.y];
    Ok(samples)
}

#[derive(Serialize)]
pub(crate) struct InspectedPath<'a> {
    from: u32,
    to: u32,
    samples: &'a [[f64; 3]],
    #[serde(skip_serializing_if = "Option::is_none")]
    guide: Option<&'a str>,
}

impl Layer {
    pub(crate) fn motion_paths(&self) -> Vec<InspectedPath<'_>> {
        self.keyframes
            .iter()
            .filter_map(|key| {
                let path = key.motion_path.as_ref()?;
                Some(InspectedPath {
                    from: key.frame,
                    to: key.frame + path.duration(),
                    samples: path.samples().ok()?,
                    guide: path.0.wire.guide.as_deref(),
                })
            })
            .collect()
    }

    pub(in crate::timeline) fn motion_path_sample(
        before: &[Keyframe],
        frame: u32,
    ) -> Option<[f64; 3]> {
        let key = before.iter().rev().find(|key| key.motion_path.is_some())?;
        let path = key.motion_path.as_ref()?;
        let offset = frame - key.frame;
        if offset > path.duration() {
            return None;
        }
        path.samples().ok()?.get(offset as usize).copied()
    }

    pub(in crate::timeline) fn keyframe_extent(&self) -> Option<(u32, u32)> {
        let motion = self
            .keyframes
            .first()
            .zip(self.keyframes.last())
            .map(|(first, last)| {
                let end = self
                    .keyframes
                    .iter()
                    .rev()
                    .find_map(|key| {
                        key.motion_path
                            .as_ref()
                            .map(|path| key.frame + path.duration())
                    })
                    .unwrap_or(last.frame);
                (first.frame, last.frame.max(end))
            });
        match (motion, self.title_key_extent()) {
            (Some((a, b)), Some((c, d))) => Some((a.min(c), b.max(d))),
            (motion, None) | (None, motion) => motion,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MotionPathEdit {
    pub(crate) id: String,
    from: u32,
    to: u32,
    #[serde(default, deserialize_with = "present")]
    d: Option<String>,
    #[serde(default, deserialize_with = "present")]
    guide: Option<String>,
    #[serde(default)]
    orient: bool,
    #[serde(default, deserialize_with = "present")]
    ease: Option<TimingCurve>,
    #[serde(default)]
    pins: Vec<MotionPin>,
}

impl Document {
    pub(crate) fn set_motion_path(&mut self, edit: MotionPathEdit) -> Result<(), String> {
        let index = self.unlocked_index(&edit.id)?;
        let timeline = self.require_timeline()?;
        timeline.require_frame(edit.from)?;
        timeline.require_frame(edit.to)?;
        let duration = edit
            .to
            .checked_sub(edit.from)
            .filter(|duration| *duration > 0)
            .ok_or("motion path requires from < to")?;
        let pins = edit
            .pins
            .into_iter()
            .map(|pin| {
                let offset = pin
                    .frame
                    .checked_sub(edit.from)
                    .ok_or("motion path pin is before its first frame")?;
                Ok(RelativePin {
                    anchor: pin.anchor,
                    offset,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let d = match (&edit.guide, edit.d) {
            (Some(id), None) => self.guide_geometry(id)?,
            (None, Some(d)) => d,
            _ => return Err("a motion path requires exactly one of d or guide".into()),
        };
        let path = MotionPath::new(Wire {
            duration,
            d,
            guide: edit.guide,
            orient: edit.orient,
            ease: edit.ease,
            pins,
        })?;
        let layer = &mut self.layers[index];
        match layer
            .keyframes
            .binary_search_by_key(&edit.from, |key| key.frame)
        {
            Ok(i) => layer.keyframes[i].motion_path = Some(path),
            Err(i) => layer.keyframes.insert(
                i,
                Keyframe {
                    frame: edit.from,
                    motion_path: Some(path),
                    ..Default::default()
                },
            ),
        }
        layer.shape_cache.clear();
        Ok(())
    }

    pub(crate) fn clear_motion_path(&mut self, id: &str, from: u32) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let layer = &mut self.layers[index];
        let i = layer
            .keyframes
            .binary_search_by_key(&from, |key| key.frame)
            .map_err(|_| "no motion path starts at that frame")?;
        if layer.keyframes[i].motion_path.take().is_none() {
            return Err("no motion path starts at that frame".into());
        }
        if layer.keyframes[i].is_empty() {
            layer.keyframes.remove(i);
        }
        layer.shape_cache.clear();
        Ok(())
    }
}

impl Document {
    pub(crate) fn set_guide(&mut self, id: &str, guide: bool) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        self.layers[index].guide = guide;
        Ok(())
    }

    pub(crate) fn detach_motion_guide(&mut self, id: &str, from: u32) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let keys = &self.layers[index].keyframes;
        let key = keys
            .binary_search_by_key(&from, |key| key.frame)
            .map_err(|_| "no linked motion guide starts at that frame")?;
        let mut wire = keys[key]
            .motion_path
            .as_ref()
            .filter(|path| path.0.wire.guide.is_some())
            .ok_or("no linked motion guide starts at that frame")?
            .0
            .wire
            .clone();
        let guide = wire.guide.take().expect("linked motion guide");
        wire.d = self.guide_geometry(&guide)?;
        self.layers[index].keyframes[key].motion_path = Some(MotionPath::new(wire)?);
        Ok(())
    }

    fn guide_geometry(&self, id: &str) -> Result<String, String> {
        let layer = &self.layers[self.layer_index(id)?];
        if !layer.guide {
            return Err(format!("layer {id:?} is not a motion guide"));
        }
        guide_path(layer)
    }

    fn motion_guide_geometry(&self) -> Result<BTreeMap<String, String>, String> {
        if !self.layers.iter().any(|layer| {
            layer.guide
                || layer.keyframes.iter().any(|key| {
                    key.motion_path
                        .as_ref()
                        .is_some_and(|path| path.0.wire.guide.is_some())
                })
        }) {
            return Ok(BTreeMap::new());
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut guides = BTreeMap::new();
        for layer in &self.layers {
            let follows = layer.keyframes.iter().any(|key| {
                key.motion_path
                    .as_ref()
                    .is_some_and(|path| path.0.wire.guide.is_some())
            });
            if layer.guide || follows {
                if hierarchy.parents.contains_key(layer.id.as_str()) {
                    return Err("motion guides and their followers must be top-level layers within their timeline".into());
                }
                if follows
                    && (layer.guide || self.symbol_frame.is_none() && layer.transform.is_some())
                {
                    return Err(
                        "motion guides require a follower without a static affine transform".into(),
                    );
                }
            }
            if layer.guide {
                let d = guide_path(layer)?;
                let _ = MotionPath::new(Wire {
                    duration: 1,
                    d: d.clone(),
                    guide: None,
                    orient: false,
                    ease: None,
                    pins: vec![],
                })?;
                guides.insert(layer.id.clone(), d);
                if guides.len() > 256 {
                    return Err("a timeline supports at most 256 motion guides".into());
                }
            }
        }
        Ok(guides)
    }

    pub(crate) fn refresh_motion_guides(&mut self) -> Result<(), String> {
        let guides = self.motion_guide_geometry()?;
        for layer in &mut self.layers {
            for key in &mut layer.keyframes {
                if let Some(path) = &mut key.motion_path
                    && let Some(guide) = &path.0.wire.guide
                {
                    let d = guides.get(guide).ok_or_else(|| {
                        format!("motion guide {guide:?} is missing; detach its followers first")
                    })?;
                    if *d != path.0.wire.d {
                        let mut wire = path.0.wire.clone();
                        wire.d.clone_from(d);
                        *path = MotionPath::new(wire)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn validate_motion_guides(&self) -> Result<(), String> {
        let guides = self.motion_guide_geometry()?;
        for path in self
            .layers
            .iter()
            .flat_map(|layer| &layer.keyframes)
            .filter_map(|key| key.motion_path.as_ref())
        {
            if let Some(guide) = &path.0.wire.guide
                && guides.get(guide) != Some(&path.0.wire.d)
            {
                return Err(format!(
                    "motion guide {guide:?} is missing or its path is inconsistent"
                ));
            }
        }
        Ok(())
    }
}

fn guide_path(layer: &Layer) -> Result<String, String> {
    if !matches!(layer.kind, Shape::Path)
        || !layer.keyframes.is_empty()
        || layer.span.is_some()
        || layer.typography.is_some()
        || layer.instance.is_some()
        || layer.gradient.is_some()
        || layer.pattern.is_some()
        || !layer.effects.is_empty()
    {
        return Err("a motion guide requires an ordinary static Draw path".into());
    }
    let transform = layer
        .transform
        .unwrap_or(Matrix::IDENTITY)
        .compose(Matrix([
            layer.width / layer.view_width.ok_or("missing guide view width")?,
            0.0,
            0.0,
            layer.height / layer.view_height.ok_or("missing guide view height")?,
            layer.x,
            layer.y,
        ]))?;
    let [a, b, c, d, e, f] = transform.0;
    let mut output = String::new();
    for segment in layer
        .d
        .as_ref()
        .ok_or("motion guide geometry is missing")?
        .segments()
    {
        output.push(char::from(segment.command));
        for xy in segment.coordinates.chunks_exact(2) {
            let (x, y) = (xy[0].value, xy[1].value);
            write!(output, "{} {} ", a * x + c * y + e, b * x + d * y + f).unwrap();
        }
    }
    Ok(output)
}

pub(in crate::timeline) fn validate(layers: &[Layer], timeline: Timeline) -> Result<(), String> {
    let mut total_frames = 0;
    let mut total_segments = 0;
    for layer in layers {
        let mut earlier_end = None;
        for key in &layer.keyframes {
            if let Some(path) = &key.motion_path {
                let end = key
                    .frame
                    .checked_add(path.duration())
                    .ok_or("motion path frame range overflows")?;
                timeline.require_frame(end)?;
                if earlier_end.is_some_and(|end| key.frame <= end) {
                    return Err(format!(
                        "motion paths on layer {:?} cannot share frames",
                        layer.id
                    ));
                }
                earlier_end = Some(end);
                total_frames += path.duration() as usize + 1;
                total_segments += path.0.segments.len();
                if total_frames > MAX_TOTAL_FRAMES || total_segments > MAX_TOTAL_SEGMENTS {
                    return Err(
                        "document exceeds the total motion path geometry or sampled frame budget"
                            .into(),
                    );
                }
            }
        }
    }
    for path in layers
        .iter()
        .flat_map(|layer| &layer.keyframes)
        .filter_map(|key| key.motion_path.as_ref())
    {
        path.0
            .validation
            .get_or_init(|| ArcTrack::new(&path.0.segments, false).map(|_| ()))
            .as_ref()
            .map_err(Clone::clone)?;
    }
    Ok(())
}

struct ArcNode {
    distance: f64,
    turn: f64,
}

struct ArcPiece {
    curve: PathSeg,
    nodes: Vec<ArcNode>,
}

struct ArcTrack {
    pieces: Vec<ArcPiece>,
    orient: bool,
    initial_angle: f64,
}

impl ArcTrack {
    fn new(segments: &[PathSeg], orient: bool) -> Result<Self, String> {
        let mut pieces = Vec::with_capacity(segments.len());
        let mut distance = 0.0;
        let mut angle = None;
        let mut initial_angle = 0.0;
        for &curve in segments {
            let steps = if matches!(curve, PathSeg::Line(_)) {
                1
            } else {
                CURVE_STEPS
            };
            let start = distance;
            let mut nodes = Vec::with_capacity(steps + 1);
            let mut previous = curve.start();
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let point = curve.eval(t);
                distance += (point - previous).length();
                previous = point;
                if orient && let Some(next) = tangent(curve, t) {
                    let unwrapped = if let Some(last) = angle {
                        unwrap_from(last, next)
                    } else {
                        initial_angle = next;
                        next
                    };
                    angle = Some(unwrapped);
                }
                nodes.push(ArcNode {
                    distance,
                    turn: angle.unwrap_or(initial_angle),
                });
            }
            if start == distance {
                return Err("motion path segments must have positive, representable length".into());
            }
            pieces.push(ArcPiece { curve, nodes });
        }
        Ok(Self {
            pieces,
            orient,
            initial_angle,
        })
    }

    fn anchor(&self, index: usize) -> f64 {
        if index == 0 {
            0.0
        } else {
            self.pieces[index - 1]
                .nodes
                .last()
                .expect("arc samples")
                .distance
        }
    }

    fn sample(&self, distance: f64) -> [f64; 3] {
        let index = self
            .pieces
            .partition_point(|piece| piece.nodes.last().expect("arc samples").distance < distance);
        let piece = &self.pieces[index.min(self.pieces.len() - 1)];
        let high = piece
            .nodes
            .partition_point(|node| node.distance < distance)
            .clamp(1, piece.nodes.len() - 1);
        let (a, b) = (&piece.nodes[high - 1], &piece.nodes[high]);
        let fraction = if distance >= b.distance {
            1.0
        } else if distance <= a.distance {
            0.0
        } else {
            (distance - a.distance) / (b.distance - a.distance)
        };
        let t = (high as f64 - 1.0 + fraction) / (piece.nodes.len() - 1) as f64;
        let Point { x, y } = piece.curve.eval(t);
        let turn = if self.orient {
            let nearest = if fraction < 0.5 { a.turn } else { b.turn };
            tangent(piece.curve, t).map_or(nearest, |angle| unwrap_from(nearest, angle))
                - self.initial_angle
        } else {
            0.0
        };
        [x, y, turn]
    }
}

fn tangent(curve: PathSeg, t: f64) -> Option<f64> {
    let vector = match curve {
        PathSeg::Line(line) => line.p1 - line.p0,
        PathSeg::Quad(quad) => quad.deriv().eval(t).to_vec2(),
        PathSeg::Cubic(cubic) => cubic.deriv().eval(t).to_vec2(),
    };
    let vector = if vector == Vec2::ZERO {
        // At an interior cusp use the incoming branch, and at the start use outgoing.
        let point = curve.eval(t);
        if t == 0.0 {
            curve.eval(1e-6) - point
        } else {
            point - curve.eval((t - 1e-6).max(0.0))
        }
    } else {
        vector
    };
    (vector != Vec2::ZERO).then(|| vector.y.atan2(vector.x).to_degrees())
}

fn unwrap_from(previous: f64, angle: f64) -> f64 {
    let difference = (angle - previous).rem_euclid(360.0);
    previous
        + if difference > 180.0 {
            difference - 360.0
        } else {
            difference
        }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn scene() -> Document {
        let mut doc = Document::new(48, 36).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":17}),
            json!({"op":"create","id":"mark","kind":"rectangle","x":2,"y":4,"width":4,"height":6,"fill":"#27a070"}),
            json!({"op":"select","id":"mark"}),
        ]).unwrap();
        doc
    }

    fn position(doc: &Document, frame: u32) -> Value {
        doc.sample_frame(frame).unwrap()["layers"][0].clone()
    }

    #[test]
    fn motion_path_preserves_independent_keys_and_incoming_pin_tangent() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_key","id":"mark","frame":2,"x":15,"y":14,"rotation":12,"anchor_x":1}),
            json!({"op":"set_key","id":"mark","frame":10,"x":23,"y":14,"rotation":20}),
            json!({"op":"set_motion_path","id":"@selection","from":2,"to":10,"d":"M2 4 L10 4 L10 12","orient":true,"pins":[{"anchor":1,"frame":6}]}),
        ]).unwrap();
        let layers = doc.inspect()["layers"].clone();
        let track = &layers[0]["motion_paths"][0];
        assert_eq!(track["samples"][0], json!([2.0, 4.0, 0.0]));
        assert_eq!(track["samples"][4], json!([10.0, 4.0, 0.0]));
        assert_eq!(track["samples"][5], json!([10.0, 6.0, 90.0]));
        assert_eq!(track["samples"][8], json!([10.0, 12.0, 90.0]));
        assert_eq!(position(&doc, 1)["x"], 15.0);
        assert_eq!(position(&doc, 6)["x"], 9.0);
        assert_eq!(position(&doc, 6)["y"], 1.0);
        assert_eq!(position(&doc, 6)["motion"]["rotation"], 16.0);
        assert_eq!(position(&doc, 7)["motion"]["rotation"], 107.0);
        assert_eq!(position(&doc, 11)["x"], 23.0);
        assert_eq!(
            layers[0]["keyframes"][0]["motion_path"]["pins"],
            json!([{"anchor":1,"offset":4}])
        );
        let json = serde_json::to_value(&doc).unwrap();
        assert!(json["layers"][0].get("motion_paths").is_none());
        let mut reopened: Document = serde_json::from_value(json).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        reopened
            .edit(&[json!({"op":"set_key","id":"mark","frame":2,"opacity":0.5})])
            .unwrap();
        assert_eq!(
            reopened.inspect()["layers"][0]["motion_paths"][0],
            track.clone()
        );
        reopened
            .edit(&[json!({"op":"clear_motion_path","id":"mark","from":2})])
            .unwrap();
        assert_eq!(position(&reopened, 6)["x"], 19.0);
        assert_eq!(position(&reopened, 6)["opacity"], 0.5);
    }

    #[test]
    fn motion_path_unwraps_closed_turns_and_eases_each_pinned_leg() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_motion_path","id":"mark","from":0,"to":16,"orient":true,"d":"M6 6 L14 6 L14 14 L6 14 Z","pins":[{"anchor":1,"frame":4},{"anchor":2,"frame":8},{"anchor":3,"frame":12}],"ease":"ease-in-out"}),
        ]).unwrap();
        let samples = doc.inspect()["layers"][0]["motion_paths"][0]["samples"].clone();
        assert!((samples[1][0].as_f64().unwrap() - 7.25).abs() < 1e-12);
        assert_eq!(samples[1][1], 6.0);
        assert_eq!(samples[1][2], 0.0);
        assert_eq!(samples[4], json!([14.0, 6.0, 0.0]));
        assert_eq!(samples[5][0], 14.0);
        assert!((samples[5][1].as_f64().unwrap() - 7.25).abs() < 1e-12);
        assert_eq!(samples[5][2], 90.0);
        assert_eq!(samples[12], json!([6.0, 14.0, 180.0]));
        assert_eq!(samples[16], json!([6.0, 6.0, 270.0]));
        doc.edit(&[
            json!({"op":"set_motion_path","id":"mark","from":0,"to":16,"d":"M6 6 Q20 6 20 20 C20 26 26 26 32 20","ease":"hold","pins":[{"anchor":1,"frame":8}]}),
        ]).unwrap();
        let samples = doc.inspect()["layers"][0]["motion_paths"][0]["samples"].clone();
        assert_eq!(samples[7], json!([6.0, 6.0, 0.0]));
        assert_eq!(samples[8], json!([20.0, 20.0, 0.0]));
        assert_eq!(samples[15], samples[8]);
        assert_eq!(samples[16], json!([32.0, 20.0, 0.0]));
    }

    #[test]
    fn motion_path_samples_eased_arc_length_and_limits_aggregate_frames() {
        let mut doc = scene();
        let curve = "M20 78 Q58 -40 138 70";
        doc.edit(&[
            json!({"op":"set_motion_path","id":"mark","from":0,"to":8,"d":curve,"orient":true}),
        ])
        .unwrap();
        let linear = doc.inspect()["layers"][0]["motion_paths"][0]["samples"].clone();
        let center = &linear[4];
        assert!((center[0].as_f64().unwrap() - 72.6391).abs() < 0.1);
        assert!((center[1].as_f64().unwrap() - 16.9965).abs() < 0.1);
        doc.edit(&[
            json!({"op":"set_motion_path","id":"mark","from":0,"to":8,"d":curve,"orient":true,"ease":[0.3333333333333333,0,0.6666666666666666,0.3333333333333333]}),
        ]).unwrap();
        let eased = doc.inspect()["layers"][0]["motion_paths"][0]["samples"].clone();
        for i in 0..3 {
            assert!((eased[4][i].as_f64().unwrap() - linear[2][i].as_f64().unwrap()).abs() < 1e-10);
        }
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":65537}),
            json!({"op":"set_motion_path","id":"mark","from":0,"to":32767,"d":curve}),
            json!({"op":"set_motion_path","id":"mark","from":32768,"to":65535,"d":curve}),
        ])
        .unwrap();
        let original = serde_json::to_value(&doc).unwrap();
        assert!(
            doc.edit(&[
                json!({"op":"set_motion_path","id":"mark","from":32768,"to":65536,"d":curve}),
            ])
            .unwrap_err()
            .contains("sampled frame budget")
        );
        assert_eq!(serde_json::to_value(&doc).unwrap(), original);
    }

    #[test]
    fn motion_path_validation_protects_keys_and_shift_preview() {
        let mut doc = scene();
        let path = json!({"op":"set_motion_path","id":"mark","from":3,"to":13,"d":"M6 6 L28 6"});
        doc.edit(&[json!({"op":"set_span","id":"mark","start":2,"end":7}), path])
            .unwrap();
        let before = doc.inspect();
        for invalid in [
            json!({"op":"set_motion_path","id":"mark","from":0,"to":3,"d":"M1 1 L2 2"}),
            json!({"op":"set_motion_path","id":"mark","from":3,"to":3,"d":"M1 1 L2 2"}),
            json!({"op":"set_motion_path","id":"mark","from":3,"to":13,"d":"M1 1 L2 2 M3 3 L4 4"}),
            json!({"op":"set_motion_path","id":"mark","from":3,"to":13,"d":"M1 1 L2 2","pins":[{"anchor":1,"frame":8}]}),
            json!({"op":"set_motion_path","id":"mark","from":3,"to":13,"d":"M1 1 L2 2","ease":[0,2,1,1]}),
            json!({"op":"set_timeline","fps":12,"frames":13}),
            json!({"op":"move_span","id":"mark","start":6}),
        ] {
            assert!(
                doc.edit(std::slice::from_ref(&invalid)).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), before);
        }
        assert!(
            doc.preview_edit(json!({"op":"move_span","id":"mark","start":6}))
                .is_err()
        );
        doc.edit(&[json!({"op":"move_span","id":"mark","start":4})])
            .unwrap();
        assert_eq!(doc.inspect()["layers"][0]["motion_paths"][0]["from"], 5);
        assert_eq!(doc.inspect()["layers"][0]["motion_paths"][0]["to"], 15);
        assert_eq!(
            doc.inspect()["layers"][0]["motion_paths"][0]["samples"],
            before["layers"][0]["motion_paths"][0]["samples"]
        );
        doc.edit(&[json!({"op":"split_layer","id":"mark","new_id":"right","frame":7})])
            .unwrap();
        assert_eq!(
            doc.inspect()["layers"][1]["motion_paths"],
            doc.inspect()["layers"][0]["motion_paths"]
        );
        doc.edit(&[json!({"op":"remove_key","id":"right","frame":5})])
            .unwrap();
        assert!(doc.inspect()["layers"][1].get("motion_paths").is_none());
        let mut malformed = serde_json::to_value(&doc).unwrap();
        malformed["layers"][0]["keyframes"][0]["motion_path"]["duration"] = json!(15);
        assert!(serde_json::from_value::<Document>(malformed).is_err());
    }

    #[test]
    fn motion_path_uses_sampled_shape_pivot_in_apng_and_lottie() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":7}),
            json!({"op":"set_key","id":"mark","frame":2,"shape":{"kind":"rectangle","width":4,"height":6,"fill":"#27a070"}}),
            json!({"op":"set_key","id":"mark","frame":4,"shape":{"kind":"rectangle","width":8,"height":6,"fill":"#27a070"}}),
            json!({"op":"set_motion_path","id":"mark","from":2,"to":4,"d":"M10 12 L24 12"}),
        ]).unwrap();
        assert_eq!(position(&doc, 3)["x"], 14.0);
        assert_eq!(position(&doc, 3)["motion"]["anchor_x"], 3.0);
        let bytes = doc.render_apng(Default::default(), 0).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 5);
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        for frame in [0, 2, 3, 4, 5] {
            reader.next_frame(&mut rgba).unwrap();
            let still = doc
                .at_frame(frame)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap();
            let mut expected = png::Decoder::new(std::io::Cursor::new(still))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; expected.output_buffer_size().unwrap()];
            expected.next_frame(&mut pixels).unwrap();
            assert_eq!(pixels, rgba);
        }
        let bytes = doc
            .render_lottie(Default::default(), crate::LottieMode::Vector)
            .unwrap();
        let lottie: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(lottie["layers"][0]["ks"]["p"]["a"], 1);
        assert_eq!(lottie["layers"][0]["ks"]["a"]["a"], 1);
    }
}
