use serde::Serialize;
use serde_json::{Value, json};

use crate::{FillRule, Layer, Matrix, Shape, path::PathData};

use super::super::{MAX_PATH_BYTES, Range, check, require_numbers, scalar, unsupported};

use super::Work;

const MAX_MASK_SAMPLES: usize = 65_536;

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Contour {
    #[serde(rename = "v")]
    vertices: Vec<[f64; 2]>,
    #[serde(rename = "i")]
    incoming: Vec<[f64; 2]>,
    #[serde(rename = "o")]
    outgoing: Vec<[f64; 2]>,
    #[serde(rename = "c")]
    closed: bool,
}

pub(super) struct ClipGeometry(Contour);

pub(super) struct ClipExport {
    pub(super) mask: Value,
    pub(super) opacity: Value,
}

pub(super) fn check_paint(layer: &Layer) -> Result<(), String> {
    if layer.visible && (layer.fill != "none" || layer.stroke != "none") {
        return Err(unsupported(layer, "painted clipping masks"));
    }
    Ok(())
}

impl ClipGeometry {
    pub(super) fn new(layer: &Layer) -> Result<Self, String> {
        if layer.has_shape_keys() {
            return Err(unsupported(layer, "animated shape keys on a clipping mask"));
        }
        if layer.typography.is_some() || matches!(layer.kind, Shape::Raster) {
            return Err(unsupported(layer, "non-ordinary clip geometry"));
        }
        let (w, h) = (layer.width, layer.height);
        let mut outline = Contour::new();
        match layer.kind {
            Shape::Rectangle => {
                for point in [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]] {
                    outline.point(point, [0.0; 2]);
                }
            }
            Shape::Ellipse => {
                let (rx, ry) = (w * 0.5, h * 0.5);
                let k = 4.0 / 3.0 * (std::f64::consts::SQRT_2 - 1.0);
                for (point, tangent) in [
                    ([w, ry], [0.0, k * ry]),
                    ([rx, h], [-k * rx, 0.0]),
                    ([0.0, ry], [0.0, -k * ry]),
                    ([rx, 0.0], [k * rx, 0.0]),
                ] {
                    outline.point(point, tangent.map(|n| -n));
                    *outline.outgoing.last_mut().unwrap() = tangent;
                }
            }
            Shape::Path => {
                if matches!(layer.fill_rule, FillRule::Evenodd) {
                    return Err(unsupported(layer, "even-odd path clipping rules"));
                }
                let path = layer.d.as_ref().expect("checked path");
                if path.as_str().len() > MAX_PATH_BYTES {
                    return Err(unsupported(layer, "oversized clip path"));
                }
                outline = path_outline(path).map_err(|reason| unsupported(layer, reason))?;
            }
            Shape::Raster => unreachable!("ordinary vector clip"),
        }
        Ok(Self(outline))
    }

    pub(super) fn export(
        &self,
        layer: &Layer,
        range: Range,
        origin: [f64; 2],
        group_opacity: f64,
        work: &mut Work<'_, impl FnMut() -> bool>,
    ) -> Result<ClipExport, String> {
        work.budget.layer(layer, range)?;
        let stop = if layer.keyframes.is_empty() {
            range.start + 1
        } else {
            range.end
        };
        work.mask_samples += self.0.vertices.len() * (stop - range.start) as usize;
        if work.mask_samples > MAX_MASK_SAMPLES {
            return Err(unsupported(
                layer,
                "animated clip geometry exceeding the mask sample budget",
            ));
        }
        let mut values: Vec<Contour> = Vec::new();
        let mut opacity = Vec::new();
        for frame in range.start..stop {
            check(work.cancelled)?;
            let sample = layer.animation_sample(frame);
            let (x, y) = (sample.x, sample.y);
            let mut local = translation(x, y);
            let mut alpha = group_opacity * 100.0;
            if let Some(motion) = sample.motion {
                let (sin, cos) = (motion.rotation % 360.0).to_radians().sin_cos();
                let [a, b, c, d] = [
                    motion.scale_x * cos,
                    motion.scale_x * sin,
                    -motion.scale_y * sin,
                    motion.scale_y * cos,
                ];
                let (ax, ay) = (motion.anchor_x, motion.anchor_y);
                local = [
                    a,
                    b,
                    c,
                    d,
                    (1.0 - a).mul_add(ax, x - c * ay),
                    (1.0 - d).mul_add(ay, y - b * ax),
                ];
                if motion.collapsed() {
                    alpha = 0.0;
                }
            }
            if matches!(layer.kind, Shape::Path) {
                let sx = layer.width / layer.view_width.expect("checked path");
                let sy = layer.height / layer.view_height.expect("checked path");
                local[0] *= sx;
                local[1] *= sx;
                local[2] *= sy;
                local[3] *= sy;
            }
            let mut absolute = compose(layer.transform.unwrap_or(Matrix::IDENTITY).0, local);
            absolute[4] -= origin[0];
            absolute[5] -= origin[1];
            let next = self
                .0
                .transformed(absolute)
                .map_err(|_| unsupported(layer, "extreme clip geometry"))?;
            values.push(next);
            opacity.push([alpha]);
        }
        let time = range.start - range.origin;
        let paths = if values.iter().all(|item| *item == values[0]) {
            json!({"a":0,"k":values[0]})
        } else {
            let keys=values.iter().enumerate().map(|(i,shape)| {
                if let Some(next)=values.get(i+1) {
                    json!({"t":time+i as u32,"s":[shape],"e":[next],"o":{"x":0,"y":0},"i":{"x":1,"y":1}})
                } else {
                    json!({"t":time+i as u32,"s":[shape]})
                }
            }).collect::<Vec<_>>();
            json!({"a":1,"k":keys})
        };
        Ok(ClipExport {
            mask: json!({"inv":false,"mode":"a","pt":paths,"o":{"a":0,"k":100},"x":{"a":0,"k":0},"nm":layer.name.as_deref().unwrap_or(&layer.id)}),
            opacity: scalar(&opacity, time),
        })
    }
}

impl Contour {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            incoming: Vec::new(),
            outgoing: Vec::new(),
            closed: true,
        }
    }
    fn point(&mut self, vertex: [f64; 2], incoming: [f64; 2]) {
        self.vertices.push(vertex);
        self.incoming.push(incoming);
        self.outgoing.push([0.0; 2]);
    }
    fn transformed(&self, m: [f64; 6]) -> Result<Self, String> {
        let [a, b, c, d, x, y] = m;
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
}

fn path_outline(path: &PathData) -> Result<Contour, &'static str> {
    let mut outline = Contour::new();
    let mut closed = false;
    let segments = path.segments();
    if segments.len() > 32_768 {
        return Err("oversized clip path");
    }
    for segment in segments {
        if closed || (segment.command == b'M' && !outline.vertices.is_empty()) {
            return Err("compound clip contours");
        }
        let at = |i: usize| {
            [
                segment.coordinates[2 * i].value,
                segment.coordinates[2 * i + 1].value,
            ]
        };
        match segment.command {
            b'M' => outline.point(at(0), [0.0; 2]),
            b'Z' => closed = true,
            command => {
                let previous = *outline.vertices.last().expect("validated path");
                let (end, incoming, outgoing) = match command {
                    b'L' => (at(0), [0.0; 2], [0.0; 2]),
                    b'Q' => (
                        at(1),
                        between(at(0), at(1), 2.0 / 3.0),
                        between(at(0), previous, 2.0 / 3.0),
                    ),
                    b'C' => (
                        at(2),
                        between(at(1), at(2), 1.0),
                        between(at(0), previous, 1.0),
                    ),
                    _ => unreachable!("checked clip path segment"),
                };
                *outline.outgoing.last_mut().expect("clip start") = outgoing;
                outline.point(end, incoming);
            }
        }
    }
    Ok(outline)
}

fn between(a: [f64; 2], b: [f64; 2], scale: f64) -> [f64; 2] {
    [(a[0] - b[0]) * scale, (a[1] - b[1]) * scale]
}
fn translation(x: f64, y: f64) -> [f64; 6] {
    [1.0, 0.0, 0.0, 1.0, x, y]
}
fn compose([a, b, c, d, x, y]: [f64; 6], [e, f, g, h, i, j]: [f64; 6]) -> [f64; 6] {
    [
        a * e + c * f,
        b * e + d * f,
        a * g + c * h,
        b * g + d * h,
        a * i + c * j + x,
        b * i + d * j + y,
    ]
}
