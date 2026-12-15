//! Native shape poses mapped to topology-stable editable Lottie contours.

use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    Layer, Shape,
    timeline::{AnimationSample, KeyProperty},
};

use super::{Range, check, require_numbers, unsupported};

pub(super) const MAX_TRACK_VERTICES: usize = 65_536;

type Point = [f64; 2];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct Contour {
    #[serde(rename = "v")]
    pub(super) vertices: Vec<Point>,
    #[serde(rename = "i")]
    pub(super) incoming: Vec<Point>,
    #[serde(rename = "o")]
    pub(super) outgoing: Vec<Point>,
    #[serde(rename = "c")]
    pub(super) closed: bool,
}

pub(super) struct GeometrySample {
    pub(super) frame: u32,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) fill: String,
    pub(super) is_path: bool,
    pub(super) contour: Contour,
    pub(super) motion: AnimationSample,
    pub(super) hold: bool,
}

pub(super) fn sample(
    layer: &Layer,
    range: Range,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<GeometrySample>, String> {
    let frames = (range.end - range.start) as usize;
    let mut scratch = layer.clone();
    let mut output = Vec::with_capacity(frames);
    let mut max = 0;
    for frame in range.start..range.end {
        check(cancelled)?;
        scratch.apply_shape_key(frame)?;
        let contour = Contour::from_layer(&scratch)?;
        max = max.max(contour.vertices.len());
        if max.saturating_mul(frames) > MAX_TRACK_VERTICES {
            return Err(unsupported(
                layer,
                "shape tween geometry exceeding its vertex sample budget",
            ));
        }
        let is_path = matches!(scratch.kind, Shape::Path);
        let (exact, authored_hold) = boundary(layer, frame);
        let pose = GeometrySample {
            frame,
            width: scratch.width,
            height: scratch.height,
            fill: scratch.fill.clone(),
            is_path,
            contour,
            motion: scratch.animation_sample(frame),
            hold: authored_hold,
        };
        require_numbers([pose.width, pose.height])
            .map_err(|_| unsupported(layer, "extreme shape tween dimensions"))?;
        output.push((pose, exact));
    }
    let mut previous = None::<(usize, bool, Contour)>;
    for (sample, exact) in &mut output {
        check(cancelled)?;
        let needed = sample.contour.vertices.len();
        sample.contour.pad(max);
        if let Some((count, previous_exact, earlier)) = &previous {
            sample.hold |= needed != *count
                || ((*exact || *previous_exact) && seam_changed(earlier, &sample.contour));
        }
        previous = Some((needed, *exact, sample.contour.clone()));
    }
    Ok(output.into_iter().map(|(sample, _)| sample).collect())
}

fn boundary(layer: &Layer, frame: u32) -> (bool, bool) {
    let Ok(index) = layer
        .keyframes
        .binary_search_by_key(&frame, |key| key.frame)
    else {
        return (false, false);
    };
    let key = &layer.keyframes[index];
    if key.shape.is_none() {
        return (false, false);
    }
    let previous = layer.keyframes[..index]
        .iter()
        .rev()
        .find(|prior| prior.shape.is_some());
    let held = previous.is_some_and(|prior| {
        prior.shape != key.shape
            && KeyProperty::Shape
                .easing(prior)
                .is_some_and(|curve| curve.is_hold())
    });
    (true, held)
}

pub(super) fn path_property(values: &[(&Contour, bool)], offset: u32) -> Value {
    if values.iter().all(|(shape, _)| *shape == values[0].0) {
        return json!({"a":0,"k":values[0].0});
    }
    let changes = (0..values.len())
        .filter(|&i| {
            i == 0
                || i + 1 == values.len()
                || values[i].0 != values[i - 1].0
                || values[i].0 != values[i + 1].0
        })
        .collect::<Vec<_>>();
    let keys=changes.iter().enumerate().map(|(n,&i)| {
        let time=offset+i as u32;
        let shape=values[i].0;
        match changes.get(n+1) {
            Some(&next) if values[next].1 && shape!=values[next].0=>json!({"t":time,"s":[shape],"h":1}),
            Some(&next)=>json!({"t":time,"s":[shape],"e":[values[next].0],"o":{"x":0,"y":0},"i":{"x":1,"y":1}}),
            None=>json!({"t":time,"s":[shape]}),
        }
    }).collect::<Vec<_>>();
    json!({"a":1,"k":keys})
}

impl Contour {
    pub(super) fn new() -> Self {
        Self {
            vertices: Vec::new(),
            incoming: Vec::new(),
            outgoing: Vec::new(),
            closed: true,
        }
    }

    pub(super) fn point(&mut self, vertex: Point, incoming: Point) {
        self.vertices.push(vertex);
        self.incoming.push(incoming);
        self.outgoing.push([0.0; 2]);
    }

    fn from_layer(layer: &Layer) -> Result<Self, String> {
        let mut contour = Self::new();
        let (width, height) = (layer.width, layer.height);
        match layer.kind {
            Shape::Rectangle => {
                for point in [[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]] {
                    contour.point(point, [0.0; 2]);
                }
            }
            Shape::Ellipse => {
                let (rx, ry) = (width * 0.5, height * 0.5);
                // Four native cubic quadrants, starting at the rightmost
                // point as SVG does for a dashed ellipse.
                let k = 4.0 / 3.0 * (std::f64::consts::SQRT_2 - 1.0);
                for (point, tangent) in [
                    ([width, ry], [0.0, k * ry]),
                    ([rx, height], [-k * rx, 0.0]),
                    ([0.0, ry], [0.0, -k * ry]),
                    ([rx, 0.0], [k * rx, 0.0]),
                ] {
                    contour.point(point, tangent.map(|value| -value));
                    *contour.outgoing.last_mut().expect("ellipse point") = tangent;
                }
            }
            Shape::Path => {
                let path = layer.d.as_ref().expect("sampled path");
                for segment in path.segments() {
                    let at = |i: usize| {
                        [
                            segment.coordinates[2 * i].value,
                            segment.coordinates[2 * i + 1].value,
                        ]
                    };
                    match segment.command {
                        b'M' if !contour.vertices.is_empty() => {
                            return Err(unsupported(layer, "compound shape tween geometry"));
                        }
                        b'M' => contour.point(at(0), [0.0; 2]),
                        b'Z' => {}
                        command => {
                            let previous = *contour.vertices.last().expect("sampled contour start");
                            let (end, incoming, outgoing) = match command {
                                b'L' => (at(0), [0.0; 2], [0.0; 2]),
                                b'Q' => (
                                    at(1),
                                    delta(at(0), at(1), 2.0 / 3.0),
                                    delta(at(0), previous, 2.0 / 3.0),
                                ),
                                b'C' => {
                                    (at(2), delta(at(1), at(2), 1.0), delta(at(0), previous, 1.0))
                                }
                                _ => unreachable!("validated path segment"),
                            };
                            *contour.outgoing.last_mut().expect("sampled contour start") = outgoing;
                            contour.point(end, incoming);
                        }
                    }
                }
                // Explicitly closing cubic curves already carry the incoming
                // handle. Merge their redundant duplicate closing vertex.
                if contour.vertices.len() > 2 && contour.vertices.first() == contour.vertices.last()
                {
                    contour.vertices.pop();
                    contour.outgoing.pop();
                    contour.incoming[0] = contour.incoming.pop().expect("closing tangent");
                }
            }
            Shape::Raster => return Err(unsupported(layer, "raster shape tween geometry")),
        }
        require_numbers(
            contour
                .vertices
                .iter()
                .chain(&contour.incoming)
                .chain(&contour.outgoing)
                .flatten()
                .copied(),
        )
        .map_err(|_| unsupported(layer, "extreme shape tween coordinates"))?;
        Ok(contour)
    }

    pub(super) fn transformed(&self, matrix: [f64; 6]) -> Result<Self, String> {
        let [a, b, c, d, x, y] = matrix;
        let mut path = self.clone();
        for (points, translation) in [
            (&mut path.vertices, [x, y]),
            (&mut path.incoming, [0.0; 2]),
            (&mut path.outgoing, [0.0; 2]),
        ] {
            for point in points {
                let [x, y] = *point;
                *point = [
                    a * x + c * y + translation[0],
                    b * x + d * y + translation[1],
                ];
                require_numbers(*point)?;
            }
        }
        Ok(path)
    }

    fn pad(&mut self, target: usize) {
        while self.vertices.len() < target {
            let count = self.vertices.len();
            let mut best = 0;
            let mut longest = -1.0_f64;
            for i in 0..count {
                let [a, b, c, d] = self.segment(i);
                let length = distance(a, b) + distance(b, c) + distance(c, d);
                if length > longest {
                    best = i;
                    longest = length;
                }
            }
            let end = (best + 1) % count;
            let [a, b, c, d] = self.segment(best);
            let ab = mid(a, b);
            let bc = mid(b, c);
            let cd = mid(c, d);
            let abc = mid(ab, bc);
            let bcd = mid(bc, cd);
            let middle = mid(abc, bcd);
            self.outgoing[best] = delta(ab, a, 1.0);
            self.incoming[end] = delta(cd, d, 1.0);
            self.vertices.insert(best + 1, middle);
            self.incoming.insert(best + 1, delta(abc, middle, 1.0));
            self.outgoing.insert(best + 1, delta(bcd, middle, 1.0));
        }
    }

    fn segment(&self, index: usize) -> [Point; 4] {
        let next = (index + 1) % self.vertices.len();
        let a = self.vertices[index];
        let d = self.vertices[next];
        let o = self.outgoing[index];
        let i = self.incoming[next];
        [a, [a[0] + o[0], a[1] + o[1]], [d[0] + i[0], d[1] + i[1]], d]
    }
}

fn seam_changed(a: &Contour, b: &Contour) -> bool {
    // Keep the authored start for correct dash placement. If arriving at a
    // differently ordered contour, hold the preceding sample instead of
    // tweening across a seam and twisting the silhouette.
    let area = |points: &[Point]| {
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum::<f64>()
    };
    if area(&a.vertices) * area(&b.vertices) < 0.0 {
        return true;
    }
    let normal = |points: &[Point]| {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for point in points {
            for i in 0..2 {
                lo[i] = lo[i].min(point[i]);
                hi[i] = hi[i].max(point[i]);
            }
        }
        points
            .iter()
            .map(|point| {
                std::array::from_fn::<_, 2, _>(|i| {
                    if hi[i] > lo[i] {
                        (point[i] - lo[i]) / (hi[i] - lo[i])
                    } else {
                        0.5
                    }
                })
            })
            .collect::<Vec<_>>()
    };
    let a = normal(&a.vertices);
    let b = normal(&b.vertices);
    let distance = |offset| {
        a.iter()
            .zip(b.iter().cycle().skip(offset))
            .map(|(a, b)| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2))
            .sum::<f64>()
    };
    let authored = distance(0);
    (1..a.len()).any(|offset| distance(offset) < authored - 0.01)
}

fn delta(a: Point, b: Point, scale: f64) -> Point {
    [(a[0] - b[0]) * scale, (a[1] - b[1]) * scale]
}
fn mid(a: Point, b: Point) -> Point {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
