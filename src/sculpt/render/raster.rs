use std::ops::Range;

use super::{Config, Sampler, View};
use crate::sculpt::{Point, bake::TangentFrame, dot, normalize};

const BAND_HEIGHT: u32 = 32;
const MAX_BAND_REFERENCES: usize = 2_000_000;
const MAX_SCANLINES: usize = 12_000_000;
const MAX_SAMPLES: usize = 128_000_000;
const MAX_MATERIAL_SAMPLES: usize = 48_000_000;
pub(super) const SAMPLES_PER_PIXEL: usize = 4;
const SUBPIXEL: [f64; 2] = [0.25, 0.75];
const UV_HALF_WIDTH: f64 = 0.5;
const LIGHTS: [(Point, f64); 3] = [
    ([0.436, 0.873, 0.218], 0.54),
    ([-0.845, 0.507, 0.169], 0.19),
    ([0.183, 0.365, -0.913], 0.17),
];

pub(super) type ScreenPoint = [f64; 2];

#[derive(Clone, Copy)]
pub(super) struct ScreenVertex {
    pub(super) point: ScreenPoint,
    pub(super) depth: f64,
    pub(super) weighted_normal: Point,
    pub(super) weighted_uv: ScreenPoint,
    pub(super) inverse_distance: f64,
}

pub(super) trait RasterPrimitive {
    fn bounds(&self) -> (ScreenPoint, ScreenPoint);
    fn span(&self, y: f64) -> Option<(f64, f64)>;
    fn paint(&self, point: ScreenPoint, view: View, textures: &Sampler, sample: &mut Sample);
}

fn point_bounds<const N: usize>(points: [ScreenPoint; N]) -> (ScreenPoint, ScreenPoint) {
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for point in points {
        for (axis, coordinate) in point.into_iter().enumerate() {
            min[axis] = min[axis].min(coordinate);
            max[axis] = max[axis].max(coordinate);
        }
    }
    (min, max)
}

struct Edge {
    point: ScreenPoint,
    dx: f64,
    dy: f64,
}

impl Edge {
    fn new(a: ScreenPoint, b: ScreenPoint) -> Self {
        Self {
            point: a,
            dx: b[0] - a[0],
            dy: b[1] - a[1],
        }
    }

    fn value(&self, [x, y]: ScreenPoint) -> f64 {
        self.dx * (y - self.point[1]) - self.dy * (x - self.point[0])
    }

    fn x_at(&self, y: f64) -> Option<f64> {
        if self.dy == 0.0 {
            return None;
        }
        let t = (y - self.point[1]) / self.dy;
        (0.0..=1.0)
            .contains(&t)
            .then(|| self.point[0] + t * self.dx)
    }
}

pub(super) struct Triangle {
    vertices: [ScreenVertex; 3],
    edges: [Edge; 3],
    inverse_area: f64,
    facing: f64,
    edge_scale: [f64; 3],
    color: Point,
    material: usize,
    pub(super) tangents: Option<TangentFrame>,
    /// The place of the object in the scene, from one. Only ink lines use it.
    pub(super) object: u8,
}

pub(super) fn has_triangle_area([a, b, c]: [ScreenPoint; 3]) -> bool {
    valid_area(Edge::new(a, b).value(c))
}

fn valid_area(area: f64) -> bool {
    area.abs() > 1e-12 && area.is_finite()
}

impl Triangle {
    pub(super) fn new(vertices: [ScreenVertex; 3], color: Point, material: usize) -> Option<Self> {
        let [a, b, c] = vertices.map(|vertex| vertex.point);
        let edges = [Edge::new(b, c), Edge::new(c, a), Edge::new(a, b)];
        let area = edges[2].value(c);
        if !valid_area(area) {
            return None;
        }
        let inverse_area = area.recip();
        let edge_scale = std::array::from_fn(|index| {
            let edge = &edges[index];
            (1.35 * (edge.dx.abs() + edge.dy.abs()) * inverse_area.abs()).recip()
        });
        // Screen coordinates increase downwards. Counterclockwise model faces project with negative area.
        let facing = -area.signum();
        Some(Self {
            vertices,
            edges,
            inverse_area,
            facing,
            edge_scale,
            color,
            material,
            tangents: None,
            object: 0,
        })
    }
    fn coverage(&self, point: ScreenPoint) -> Option<(f64, Point)> {
        let weights = self
            .edges
            .each_ref()
            .map(|edge| edge.value(point) * self.inverse_area);
        if weights.iter().any(|&weight| weight < -1e-10) {
            return None;
        }
        let depth: f64 = weights
            .into_iter()
            .zip(self.vertices)
            .map(|(weight, vertex)| weight * vertex.depth)
            .sum();
        Some((depth, weights))
    }

    /// Whether the camera sees the back of the triangle.
    pub(super) fn faces_away(&self) -> bool {
        self.facing < 0.0
    }

    pub(super) fn surface_hit(&self, point: ScreenPoint) -> Option<(f64, Point, ScreenPoint)> {
        let (depth, weights) = self.coverage(point)?;
        Some((depth, weights, interpolated_uv(self.vertices, weights)))
    }
}

impl RasterPrimitive for Triangle {
    fn bounds(&self) -> (ScreenPoint, ScreenPoint) {
        point_bounds(self.vertices.map(|vertex| vertex.point))
    }

    fn span(&self, y: f64) -> Option<(f64, f64)> {
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for x in self.edges.iter().filter_map(|edge| edge.x_at(y)) {
            low = low.min(x);
            high = high.max(x);
        }
        (low <= high).then_some((low, high))
    }

    fn paint(&self, point: ScreenPoint, view: View, textures: &Sampler, sample: &mut Sample) {
        let Some((depth, weights)) = self.coverage(point) else {
            return;
        };
        if view == View::Wire {
            // Coplanar triangles can yield last-bit differences in interpolated depth.
            const SAME_DEPTH: f64 = 1e-10;
            if depth < sample.depth - SAME_DEPTH {
                return;
            }
            let edge = weights
                .into_iter()
                .zip(self.edge_scale)
                .map(|(weight, scale)| weight * scale)
                .fold(f64::INFINITY, f64::min)
                .clamp(0.0, 1.0);
            let strength = 1.0 - edge * edge * (3.0 - 2.0 * edge);
            let alpha = if strength < 0.05 { 0 } else { byte(strength) };
            // Occlusion uses the surface depth even where the wire is transparent.
            // Coplanar surfaces retain the strongest contour at that sample.
            if depth > sample.depth + SAME_DEPTH || alpha > sample.color[3] {
                sample.color = [byte(0.62), byte(0.85), byte(0.94), alpha];
            }
            sample.depth = sample.depth.max(depth);
        } else if depth >= sample.depth {
            let uv = if textures.has_material(self.material) {
                interpolated_uv(self.vertices, weights)
            } else {
                [-1.0; 2]
            };
            if textures.is_hole(self.material, uv) {
                return;
            }
            let mut normal = [0; 3];
            let rgb = match view {
                View::Ink => {
                    let direction = interpolated_normal(self.vertices, weights, self.facing);
                    normal = direction.map(|axis| (axis * 127.0).round() as i8);
                    let base = textures.color(self.material, uv, self.color);
                    let shade = textures.ink.expect("ink settings").shade(direction);
                    std::array::from_fn(|channel| base[channel] * shade[channel])
                }
                View::Roughness | View::Metallic => [textures.scalar(self.material, uv, view); 3],
                View::Material => {
                    let material = textures.material(self.material, uv, self.color);
                    let normal = interpolated_normal(self.vertices, weights, self.facing);
                    let normal = if let Some((frame, mapped)) =
                        self.tangents.as_ref().zip(material.normal)
                    {
                        frame.perturb(normal, mapped)
                    } else {
                        normal
                    };
                    textures
                        .lighting
                        .as_ref()
                        .expect("material lighting")
                        .shade(point, normal, material.color, material.scalars, material.ao)
                }
                _ => {
                    let base = textures.color(self.material, uv, self.color);
                    let light = if view == View::Shaded {
                        let normal = interpolated_normal(self.vertices, weights, self.facing);
                        LIGHTS.iter().fold(0.32, |light, &(direction, strength)| {
                            light + dot(normal, direction).max(0.0) * strength
                        })
                    } else {
                        1.0
                    };
                    base.map(|channel| channel * light)
                }
            };
            let [r, g, b] = rgb.map(byte);
            *sample = Sample {
                depth,
                color: [r, g, b, 255],
                normal,
                object: self.object,
            };
        }
    }
}

fn interpolated_uv(vertices: [ScreenVertex; 3], weights: Point) -> ScreenPoint {
    let reciprocal = (0..3)
        .map(|index| vertices[index].inverse_distance * weights[index])
        .sum::<f64>();
    std::array::from_fn(|axis| {
        (0..3)
            .map(|index| vertices[index].weighted_uv[axis] * weights[index])
            .sum::<f64>()
            / reciprocal
    })
}

fn interpolated_normal(vertices: [ScreenVertex; 3], weights: Point, facing: f64) -> Point {
    // Vertex normals are already multiplied by reciprocal camera distance.
    // Normalization removes the shared perspective interpolation divisor.
    let normal = std::array::from_fn(|axis| {
        (vertices[0].weighted_normal[axis] * weights[0]
            + vertices[1].weighted_normal[axis] * weights[1]
            + vertices[2].weighted_normal[axis] * weights[2])
            * facing
    });
    normalize(normal).unwrap_or([0.0; 3])
}

pub(super) struct Segment {
    start: ScreenPoint,
    end: ScreenPoint,
    delta: ScreenPoint,
    length_squared: f64,
}

impl Segment {
    pub(super) fn new(start: ScreenPoint, end: ScreenPoint) -> Option<Self> {
        let delta = [end[0] - start[0], end[1] - start[1]];
        let length_squared = delta[0] * delta[0] + delta[1] * delta[1];
        (length_squared > 1e-20 && length_squared.is_finite()).then_some(Self {
            start,
            end,
            delta,
            length_squared,
        })
    }
}

impl RasterPrimitive for Segment {
    fn bounds(&self) -> (ScreenPoint, ScreenPoint) {
        let (min, max) = point_bounds([self.start, self.end]);
        (
            min.map(|value| value - UV_HALF_WIDTH),
            max.map(|value| value + UV_HALF_WIDTH),
        )
    }

    fn span(&self, y: f64) -> Option<(f64, f64)> {
        let [dx, dy] = self.delta;
        if dy == 0.0 {
            return ((y - self.start[1]).abs() <= UV_HALF_WIDTH).then_some((
                self.start[0].min(self.end[0]) - UV_HALF_WIDTH,
                self.start[0].max(self.end[0]) + UV_HALF_WIDTH,
            ));
        }
        let t0 = (y - UV_HALF_WIDTH - self.start[1]) / dy;
        let t1 = (y + UV_HALF_WIDTH - self.start[1]) / dy;
        let low = t0.min(t1).max(0.0);
        let high = t0.max(t1).min(1.0);
        if low > high {
            return None;
        }
        let a = self.start[0] + dx * low;
        let b = self.start[0] + dx * high;
        Some((a.min(b) - UV_HALF_WIDTH, a.max(b) + UV_HALF_WIDTH))
    }

    fn paint(&self, point: ScreenPoint, _view: View, _textures: &Sampler, sample: &mut Sample) {
        let x = point[0] - self.start[0];
        let y = point[1] - self.start[1];
        let [dx, dy] = self.delta;
        let t = ((x * dx + y * dy) / self.length_squared).clamp(0.0, 1.0);
        let ex = x - dx * t;
        let ey = y - dy * t;
        if ex * ex + ey * ey <= UV_HALF_WIDTH * UV_HALF_WIDTH {
            sample.color = [0x8b, 0xd8, 0xee, 0xcb];
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub(super) depth: f64,
    pub(super) color: [u8; 4],
    /// The direction of the surface from -127 to 127. Only the ink view sets it.
    pub(super) normal: [i8; 3],
    pub(super) object: u8,
}

impl Sample {
    pub(super) const CLEAR: Self = Self {
        depth: f64::NEG_INFINITY,
        color: [0; 4],
        normal: [0; 3],
        object: 0,
    };
}

fn byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn screen_range(min: f64, max: f64, bound: u32) -> Range<u32> {
    (min.floor().clamp(0.0, f64::from(bound)) as u32)
        ..(max.ceil().clamp(0.0, f64::from(bound)) as u32)
}

#[derive(Clone)]
struct BandPrimitive {
    index: usize,
    rows: Range<u32>,
}

fn bin(
    primitives: &[impl RasterPrimitive],
    width: u32,
    height: u32,
    sample_limit: usize,
) -> Result<Vec<Vec<BandPrimitive>>, String> {
    let mut bands = vec![Vec::new(); height.div_ceil(BAND_HEIGHT) as usize];
    let mut references = 0;
    let mut scanlines = 0;
    let mut bounding_samples = 0_u64;
    for (index, primitive) in primitives.iter().enumerate() {
        let (min, max) = primitive.bounds();
        let columns = screen_range(min[0], max[0], width);
        if columns.is_empty() {
            continue;
        }
        let rows = screen_range(min[1], max[1], height);
        if rows.is_empty() {
            continue;
        }
        bounding_samples +=
            (columns.len() as u64 + 2) * (rows.len() as u64) * SAMPLES_PER_PIXEL as u64;
        let first_band = rows.start / BAND_HEIGHT;
        let last_band = (rows.end - 1) / BAND_HEIGHT;
        references += (last_band + 1 - first_band) as usize;
        scanlines += rows.len() * 2;
        if references > MAX_BAND_REFERENCES || scanlines > MAX_SCANLINES {
            return Err("Sculpt PNG exceeds the raster work limit".into());
        }
        for band in first_band..=last_band {
            let start = rows.start.max(band * BAND_HEIGHT);
            let end = rows.end.min((band + 1) * BAND_HEIGHT);
            bands[band as usize].push(BandPrimitive {
                index,
                rows: start..end,
            });
        }
    }
    if bounding_samples > sample_limit as u64 {
        check_sample_work(primitives, &bands, width, sample_limit)?;
    }
    Ok(bands)
}

// A loose bounding-box sum is cheap for normal views. When it exceeds the
// budget, count actual scanline candidates before doing any per-sample shading.
fn check_sample_work(
    primitives: &[impl RasterPrimitive],
    bands: &[Vec<BandPrimitive>],
    width: u32,
    sample_limit: usize,
) -> Result<(), String> {
    let mut work = 0;
    for entry in bands.iter().flatten() {
        let primitive = &primitives[entry.index];
        for y in entry.rows.clone() {
            for offset in SUBPIXEL {
                if let Some((left, right)) = primitive.span(f64::from(y) + offset) {
                    work += screen_range(left, right, width).len() * 2;
                    if work > sample_limit {
                        return Err("Sculpt PNG exceeds the raster work limit".into());
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn rasterize(
    primitives: &[impl RasterPrimitive],
    config: &Config,
) -> Result<Vec<u8>, String> {
    let mut pixels = Vec::with_capacity(config.width as usize * config.height as usize * 4);
    scan(primitives, config, |_, samples| {
        resolve(samples, config.background, &mut pixels);
    })?;
    Ok(pixels)
}

/// Finds the front surface of every sample, and gives them in bands of rows.
pub(super) fn scan(
    primitives: &[impl RasterPrimitive],
    config: &Config,
    mut finish: impl FnMut(usize, &[Sample]),
) -> Result<(), String> {
    let width = config.width as usize;
    let height = config.height as usize;
    let sample_limit = if config.view == View::Material {
        MAX_MATERIAL_SAMPLES
    } else {
        MAX_SAMPLES
    };
    let bands = bin(primitives, config.width, config.height, sample_limit)?;
    let mut samples =
        vec![Sample::CLEAR; width * height.min(BAND_HEIGHT as usize) * SAMPLES_PER_PIXEL];
    for (band, entries) in bands.into_iter().enumerate() {
        let start = band * BAND_HEIGHT as usize;
        let rows = (height - start).min(BAND_HEIGHT as usize);
        let samples = &mut samples[..rows * width * SAMPLES_PER_PIXEL];
        samples.fill(Sample::CLEAR);
        for entry in entries {
            let primitive = &primitives[entry.index];
            for y in entry.rows {
                let row = (y as usize - start) * width * SAMPLES_PER_PIXEL;
                for (sy, offset_y) in SUBPIXEL.into_iter().enumerate() {
                    let y = f64::from(y) + offset_y;
                    let Some((left, right)) = primitive.span(y) else {
                        continue;
                    };
                    let columns = screen_range(left, right, config.width);
                    for x in columns {
                        let index = row + x as usize * SAMPLES_PER_PIXEL + sy * 2;
                        for (sx, offset_x) in SUBPIXEL.into_iter().enumerate() {
                            let x = f64::from(x) + offset_x;
                            if x >= left && x <= right {
                                primitive.paint(
                                    [x, y],
                                    config.view,
                                    &config.textures,
                                    &mut samples[index + sx],
                                );
                            }
                        }
                    }
                }
            }
        }
        finish(start, samples);
    }
    Ok(())
}

pub(super) fn resolve(samples: &[Sample], background: [u8; 4], output: &mut Vec<u8>) {
    for pixel in samples.chunks_exact(SAMPLES_PER_PIXEL) {
        let mut alpha = 0_u32;
        let mut premul = [0_u32; 3];
        for sample in pixel {
            let [red, green, blue, opacity] = sample.color;
            let foreground = u32::from(opacity);
            let behind = if background[3] == 0 {
                0
            } else {
                255 - foreground
            };
            alpha += foreground + behind;
            for (axis, component) in [red, green, blue].into_iter().enumerate() {
                premul[axis] +=
                    u32::from(component) * foreground + u32::from(background[axis]) * behind;
            }
        }
        if alpha == 0 {
            output.extend_from_slice(&[0; 4]);
        } else {
            output.extend(premul.map(|value| ((value + alpha / 2) / alpha) as u8));
            output.push(((alpha + SAMPLES_PER_PIXEL as u32 / 2) / SAMPLES_PER_PIXEL as u32) as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coplanar_wire_keeps_edges_but_nearer_surfaces_occlude_them() {
        let triangle = |points: [ScreenPoint; 3], depth| {
            Triangle::new(
                points.map(|point| ScreenVertex {
                    point,
                    depth,
                    weighted_normal: [0.0, 0.0, 1.0],
                    weighted_uv: [0.0; 2],
                    inverse_distance: 1.0,
                }),
                [1.0; 3],
                0,
            )
            .unwrap()
        };
        let edge = triangle([[0.0, 0.0], [0.0, 10.0], [10.0, 0.0]], 0.0);
        let inside = [[-5.0, -5.0], [-5.0, 20.0], [20.0, -5.0]];
        let point = [0.0, 2.0];
        let mut sample = Sample::CLEAR;
        edge.paint(point, View::Wire, &Sampler::default(), &mut sample);
        assert_eq!(sample.color[3], 255);
        triangle(inside, 0.0).paint(point, View::Wire, &Sampler::default(), &mut sample);
        assert_eq!(sample.color[3], 255);
        triangle(inside, 0.1).paint(point, View::Wire, &Sampler::default(), &mut sample);
        assert_eq!(sample.color[3], 0);
    }

    #[test]
    fn uv_coordinates_interpolate_in_perspective_space() {
        let vertex = |uv: ScreenPoint, inverse_distance| ScreenVertex {
            point: [0.0; 2],
            depth: inverse_distance,
            weighted_normal: [0.0; 3],
            weighted_uv: uv.map(|value| value * inverse_distance),
            inverse_distance,
        };
        let vertices = [
            vertex([0.0, 0.0], 1.0),
            vertex([1.0, 0.0], 0.5),
            vertex([1.0, 1.0], 0.25),
        ];
        assert_eq!(
            interpolated_uv(vertices, [0.5, 0.25, 0.25]),
            [3.0 / 11.0, 1.0 / 11.0]
        );
    }

    #[test]
    fn normals_interpolate_using_reciprocal_depth_weights() {
        let vertex = |point, depth, normal: Point| ScreenVertex {
            point,
            depth,
            weighted_normal: normal.map(|value| value * depth),
            weighted_uv: [0.0; 2],
            inverse_distance: depth,
        };
        let vertices = [
            vertex([0.0, 0.0], 1.0, [1.0, 0.0, 0.0]),
            vertex([1.0, 0.0], 0.5, [0.0, 1.0, 0.0]),
            vertex([0.0, 1.0], 0.25, [0.0, 0.0, 1.0]),
        ];
        let actual = interpolated_normal(vertices, [0.5, 0.25, 0.25], 1.0);
        assert_eq!(actual, normalize([0.5, 0.125, 0.0625]).unwrap());
    }

    #[test]
    fn rejects_excessive_sample_work_before_shading_overlapping_triangles() {
        let vertex = |point| ScreenVertex {
            point,
            depth: 0.0,
            weighted_normal: [0.0, 0.0, 1.0],
            weighted_uv: [0.0; 2],
            inverse_distance: 1.0,
        };
        let vertices = [
            vertex([0.0, 0.0]),
            vertex([0.0, 2048.0]),
            vertex([2048.0, 2048.0]),
        ];
        let primitives: Vec<_> = (0..20)
            .map(|_| Triangle::new(vertices, [1.0; 3], 0).unwrap())
            .collect();
        assert!(bin(&primitives[..7], 2048, 2048, MAX_MATERIAL_SAMPLES).is_err());
        assert!(bin(&primitives[..7], 2048, 2048, MAX_SAMPLES).is_ok());
        assert!(
            bin(&primitives, 2048, 2048, MAX_SAMPLES)
                .err()
                .unwrap()
                .contains("work limit")
        );
    }

    #[test]
    fn rejects_excessive_scanline_work_before_allocating_the_image() {
        let vertex = |point| ScreenVertex {
            point,
            depth: 0.0,
            weighted_normal: [0.0, 0.0, 1.0],
            weighted_uv: [0.0; 2],
            inverse_distance: 1.0,
        };
        let vertices = [
            vertex([0.0, 0.0]),
            vertex([0.0, 4096.0]),
            vertex([1024.0, 4096.0]),
        ];
        let primitives: Vec<_> = (0..1600)
            .map(|_| Triangle::new(vertices, [1.0; 3], 0).unwrap())
            .collect();
        assert!(
            bin(&primitives, 1024, 4096, MAX_SAMPLES)
                .err()
                .unwrap()
                .contains("work limit")
        );
    }
}
