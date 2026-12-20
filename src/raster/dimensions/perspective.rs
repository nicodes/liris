//! Checked projective mapping from an upright output rectangle to a Photo raster.

use serde::{Deserialize, Serialize};

use super::{PhotoResolution, PrintDensity};
use crate::raster::{pixel_count, validate_dimensions};

/// Largest absolute document-pixel coordinate accepted for a corner.
pub const PHOTO_PERSPECTIVE_MAX_COORDINATE: f64 = 65_536.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoInterpolation {
    Nearest,
    Bilinear,
    #[default]
    Bicubic,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoPerspectiveCrop {
    pub corners: [[f64; 2]; 4],
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub interpolation: PhotoInterpolation,
    #[serde(default)]
    pub resolution: Option<PhotoResolution>,
}

#[derive(Serialize)]
pub struct PhotoPerspectiveReport {
    pub corners: [[f64; 2]; 4],
    pub source: [u32; 2],
    pub width: u32,
    pub height: u32,
    pub interpolation: PhotoInterpolation,
    pub mirrored: bool,
    pub outside_source: bool,
    pub density: Option<PrintDensity>,
}

pub(super) struct Plan {
    pub report: PhotoPerspectiveReport,
    projection: Projection,
}

struct Projection {
    origin: [f64; 2],
    horizontal: [f64; 2],
    vertical: [f64; 2],
    perspective: [f64; 2],
}

fn difference(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn length(edge: [f64; 2]) -> f64 {
    edge[0].hypot(edge[1])
}

impl Plan {
    pub(super) fn new(
        source: [u32; 2],
        density: Option<PrintDensity>,
        crop: &PhotoPerspectiveCrop,
    ) -> Result<Self, String> {
        let corners = crop.corners;
        if corners.iter().flatten().any(|&coordinate| {
            !(-PHOTO_PERSPECTIVE_MAX_COORDINATE..=PHOTO_PERSPECTIVE_MAX_COORDINATE)
                .contains(&coordinate)
        }) {
            return Err("Perspective corners must be finite and within ±65,536 pixels".into());
        }

        let edges: [[f64; 2]; 4] =
            std::array::from_fn(|index| difference(corners[(index + 1) % 4], corners[index]));
        let turns: [f64; 4] =
            std::array::from_fn(|index| cross(edges[index], edges[(index + 1) % 4]));
        let clockwise = turns.iter().all(|&turn| turn > 1e-8);
        let mirrored = turns.iter().all(|&turn| turn < -1e-8);
        let diagonal = difference(corners[2], corners[0]);
        let area =
            (cross(edges[0], diagonal) + cross(diagonal, difference(corners[3], corners[0]))).abs()
                / 2.0;
        if !(clockwise || mirrored) || area < 1.0 {
            return Err("Perspective corners must form a convex quadrilateral of at least 1 square pixel in top-left, top-right, bottom-right, bottom-left order".into());
        }

        let horizontal = length(edges[0]).max(length(edges[2]));
        let vertical = length(edges[1]).max(length(edges[3]));
        let [width, height] = match (crop.width, crop.height) {
            (None, None) => [
                horizontal.round().max(1.0) as u32,
                vertical.round().max(1.0) as u32,
            ],
            (Some(width), None) => [
                width,
                (f64::from(width) * vertical / horizontal).round().max(1.0) as u32,
            ],
            (None, Some(height)) => [
                (f64::from(height) * horizontal / vertical).round().max(1.0) as u32,
                height,
            ],
            (Some(width), Some(height)) => [width, height],
        };
        validate_dimensions(width, height)?;

        let [p0, p1, p2, p3] = corners;
        let right = difference(p1, p2);
        let bottom = difference(p3, p2);
        let discrepancy = difference(difference(p0, p1), difference(p3, p2));
        let determinant = cross(right, bottom);
        let perspective = [
            cross(discrepancy, bottom) / determinant,
            cross(right, discrepancy) / determinant,
        ];
        let [u, v] = perspective;
        // The projective denominator is affine, so checking its rectangle
        // corners bounds it everywhere we sample.
        if ![1.0 + u, 1.0 + v, 1.0 + u + v]
            .into_iter()
            .all(|value| value.is_finite() && value > 1e-8)
        {
            return Err("Perspective corners are too close to a projective singularity".into());
        }
        let projection = Projection {
            origin: p0,
            horizontal: std::array::from_fn(|axis| (1.0 + u) * p1[axis] - p0[axis]),
            vertical: std::array::from_fn(|axis| (1.0 + v) * p3[axis] - p0[axis]),
            perspective,
        };
        let report = PhotoPerspectiveReport {
            corners,
            source,
            width,
            height,
            interpolation: crop.interpolation,
            mirrored,
            outside_source: corners.iter().any(|&[x, y]| {
                x < 0.0 || y < 0.0 || x > f64::from(source[0]) || y > f64::from(source[1])
            }),
            density: crop
                .resolution
                .map(PhotoResolution::density)
                .transpose()?
                .or(density),
        };
        Ok(Self { report, projection })
    }

    pub(super) fn pixels(&self, pixels: &[u8]) -> Result<Vec<u8>, String> {
        let [source_width, source_height] = self.report.source;
        let PhotoPerspectiveReport {
            width,
            height,
            interpolation,
            ..
        } = self.report;
        let source = Raster {
            pixels,
            width: source_width as i32,
            height: source_height as i32,
        };
        let [dx, dy] = self.projection.center_axes();
        let scale = if matches!(interpolation, PhotoInterpolation::Bicubic) {
            (f64::from(width) * f64::from(height) / cross(dx, dy).abs())
                .sqrt()
                .min(1.0)
        } else {
            1.0
        };
        let reduced;
        let raster = if scale < 1.0 {
            let width = (f64::from(source_width) * scale).ceil() as i32;
            let height = (f64::from(source_height) * scale).ceil() as i32;
            reduced = source.reduce(width, height, scale)?;
            Raster {
                pixels: &reduced,
                width,
                height,
            }
        } else {
            source
        };
        let footprint = std::array::from_fn(|axis| {
            scale * (dx[axis].abs() / f64::from(width) + dy[axis].abs() / f64::from(height))
        });
        let output_size = [f64::from(width), f64::from(height)];
        let clipped_bilinear = self.report.outside_source
            && matches!(interpolation, PhotoInterpolation::Bilinear)
            && footprint.into_iter().any(|span| span > 2.0);
        let mut output = Vec::new();
        output
            .try_reserve_exact(4 * pixel_count(width, height) as usize)
            .map_err(|error| format!("cannot allocate perspective crop output: {error}"))?;
        for row in 0..height {
            let v = (f64::from(row) + 0.5) / f64::from(height);
            for column in 0..width {
                let u = (f64::from(column) + 0.5) / f64::from(width);
                let point = self.projection.point(u, v);
                let [x, y] = point;
                let pixel = if clipped_bilinear {
                    let cell = self.projection.pixel_cell(u, v, output_size);
                    let coverage = raster.bilinear_boundary(point, footprint, cell);
                    raster.sample_covered(point, interpolation, coverage)
                } else if !matches!(interpolation, PhotoInterpolation::Nearest) {
                    let sample = [x * scale, y * scale];
                    raster.sample_covered(
                        sample,
                        interpolation,
                        raster.edge_coverage(sample, footprint),
                    )
                } else if x >= 0.0
                    && y >= 0.0
                    && x < f64::from(source_width)
                    && y < f64::from(source_height)
                {
                    raster.sample(point, interpolation)
                } else {
                    [0; 4]
                };
                output.extend_from_slice(&pixel);
            }
        }
        Ok(output)
    }
}

impl Projection {
    fn point(&self, u: f64, v: f64) -> [f64; 2] {
        let denominator = 1.0 + self.perspective[0] * u + self.perspective[1] * v;
        std::array::from_fn(|axis| {
            (self.origin[axis] + self.horizontal[axis] * u + self.vertical[axis] * v) / denominator
        })
    }

    fn pixel_cell(&self, u: f64, v: f64, [width, height]: [f64; 2]) -> [[f64; 2]; 4] {
        let [dx, dy] = [0.5 / width, 0.5 / height];
        [
            self.point(u - dx, v - dy),
            self.point(u + dx, v - dy),
            self.point(u + dx, v + dy),
            self.point(u - dx, v + dy),
        ]
    }

    fn center_axes(&self) -> [[f64; 2]; 2] {
        let [g, h] = self.perspective;
        let denominator = 1.0 + (g + h) * 0.5;
        let center: [f64; 2] = std::array::from_fn(|axis| {
            (self.origin[axis] + (self.horizontal[axis] + self.vertical[axis]) * 0.5) / denominator
        });
        [
            std::array::from_fn(|axis| (self.horizontal[axis] - g * center[axis]) / denominator),
            std::array::from_fn(|axis| (self.vertical[axis] - h * center[axis]) / denominator),
        ]
    }
}

struct Raster<'a> {
    pixels: &'a [u8],
    width: i32,
    height: i32,
}

impl Raster<'_> {
    fn edge_coverage(&self, [x, y]: [f64; 2], [dx, dy]: [f64; 2]) -> f64 {
        let coverage = |distance: f64, span: f64| (0.5 + distance / span).clamp(0.0, 1.0);
        coverage(x.min(f64::from(self.width) - x), dx)
            * coverage(y.min(f64::from(self.height) - y), dy)
    }

    fn bilinear_boundary(&self, [x, y]: [f64; 2], footprint: [f64; 2], cell: [[f64; 2]; 4]) -> f64 {
        let bounds = [f64::from(self.width), f64::from(self.height)];
        let mut minima = [f64::INFINITY; 2];
        let mut maxima = [f64::NEG_INFINITY; 2];
        for point in cell {
            for axis in 0..2 {
                minima[axis] = minima[axis].min(point[axis]);
                maxima[axis] = maxima[axis].max(point[axis]);
            }
        }
        if (0..2).any(|axis| maxima[axis] <= 0.0 || minima[axis] >= bounds[axis]) {
            return 0.0;
        }
        if (0..2).any(|axis| maxima[axis] - minima[axis] > 2.0 + 1e-10) {
            if (0..2).all(|axis| minima[axis] >= 0.0 && maxima[axis] <= bounds[axis]) {
                return 1.0;
            }
            return clipped_area(cell, bounds);
        }
        if x < -0.5 || y < -0.5 || x > bounds[0] + 0.5 || y > bounds[1] + 0.5 {
            return 0.0;
        }
        self.edge_coverage([x, y], footprint.map(|span| span.max(2.0)))
    }

    fn sample_covered(
        &self,
        point: [f64; 2],
        interpolation: PhotoInterpolation,
        alpha: f64,
    ) -> [u8; 4] {
        if alpha == 0.0 {
            return [0; 4];
        }
        let [r, g, b, opacity] = self.sample(point, interpolation);
        let opacity = (f64::from(opacity) * alpha).round() as u8;
        if opacity == 0 {
            [0; 4]
        } else {
            [r, g, b, opacity]
        }
    }

    fn reduce(&self, width: i32, height: i32, scale: f64) -> Result<Vec<u8>, String> {
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(4 * width as usize * height as usize)
            .map_err(|error| format!("cannot allocate perspective crop prefilter: {error}"))?;
        let horizontal: Vec<_> = (0..width)
            .map(|column| reduction_weights(column, self.width, scale))
            .collect();
        let mut row = vec![[0.0; 4]; self.width as usize];
        for target_row in 0..height {
            row.fill([0.0; 4]);
            let (start, weights) = reduction_weights(target_row, self.height, scale);
            for (offset, weight) in weights.into_iter().enumerate() {
                let y = start + offset as i32;
                for (x, sample) in row.iter_mut().enumerate() {
                    add_pixel(sample, self.pixel(x as i32, y), weight);
                }
            }
            for (start, weights) in &horizontal {
                let mut value = [0.0; 4];
                for (sample, weight) in row[*start as usize..].iter().zip(weights) {
                    for (output, channel) in value.iter_mut().zip(sample) {
                        *output += channel * weight;
                    }
                }
                pixels.extend_from_slice(&finish_pixel(value));
            }
        }
        Ok(pixels)
    }

    fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let x = x.clamp(0, self.width - 1);
        let y = y.clamp(0, self.height - 1);
        let start = 4 * (y * self.width + x) as usize;
        self.pixels[start..start + 4]
            .try_into()
            .expect("four channels")
    }

    fn sample(&self, [x, y]: [f64; 2], interpolation: PhotoInterpolation) -> [u8; 4] {
        if matches!(interpolation, PhotoInterpolation::Nearest) {
            let pixel = self.pixel(x as i32, y as i32);
            return if pixel[3] == 0 { [0; 4] } else { pixel };
        }

        let x = x - 0.5;
        let y = y - 0.5;
        let [ix, iy] = [x.floor() as i32, y.floor() as i32];
        let [dx, dy] = [x - f64::from(ix), y - f64::from(iy)];
        match interpolation {
            PhotoInterpolation::Bilinear => self.filter(ix, iy, [1.0 - dx, dx], [1.0 - dy, dy]),
            PhotoInterpolation::Bicubic => self.filter(ix - 1, iy - 1, cubic(dx), cubic(dy)),
            PhotoInterpolation::Nearest => unreachable!("nearest handled before filtering"),
        }
    }

    fn filter<const N: usize>(&self, x: i32, y: i32, wx: [f64; N], wy: [f64; N]) -> [u8; 4] {
        let mut value = [0.0; 4];
        for (row, vertical) in wy.into_iter().enumerate() {
            for (column, horizontal) in wx.into_iter().enumerate() {
                add_pixel(
                    &mut value,
                    self.pixel(x + column as i32, y + row as i32),
                    horizontal * vertical,
                );
            }
        }
        finish_pixel(value)
    }
}

fn clipped_area(cell: [[f64; 2]; 4], bounds: [f64; 2]) -> f64 {
    fn area(points: &[[f64; 2]]) -> f64 {
        let Some(&origin) = points.first() else {
            return 0.0;
        };
        points[1..]
            .windows(2)
            .map(|edge| cross(difference(edge[0], origin), difference(edge[1], origin)))
            .sum::<f64>()
            .abs()
    }

    // A quadrilateral gains at most one vertex from each of the four clip edges.
    let mut points = [[0.0; 2]; 8];
    points[..4].copy_from_slice(&cell);
    let mut count = 4;
    for (axis, limit) in bounds.into_iter().enumerate() {
        for (edge, sign) in [(0.0, 1.0), (limit, -1.0)] {
            let mut next = [[0.0; 2]; 8];
            let mut next_count = 0;
            let mut previous = points[count - 1];
            let mut previous_distance = sign * (previous[axis] - edge);
            for &point in &points[..count] {
                let distance = sign * (point[axis] - edge);
                if (distance >= 0.0) != (previous_distance >= 0.0) {
                    let t = previous_distance / (previous_distance - distance);
                    next[next_count] =
                        std::array::from_fn(|i| previous[i] + t * (point[i] - previous[i]));
                    next_count += 1;
                }
                if distance >= 0.0 {
                    next[next_count] = point;
                    next_count += 1;
                }
                previous = point;
                previous_distance = distance;
            }
            if next_count == 0 {
                return 0.0;
            }
            points = next;
            count = next_count;
        }
    }
    (area(&points[..count]) / area(&cell)).clamp(0.0, 1.0)
}

pub(super) fn add_pixel(value: &mut [f64; 4], [r, g, b, alpha]: [u8; 4], weight: f64) {
    let opacity = f64::from(alpha) * weight;
    for (output, color) in value[..3].iter_mut().zip([r, g, b]) {
        *output += f64::from(color) * opacity;
    }
    value[3] += opacity;
}

pub(super) fn finish_pixel(value: [f64; 4]) -> [u8; 4] {
    let alpha = value[3].round() as u8;
    if alpha == 0 {
        return [0; 4];
    }
    let rgb = |axis: usize| (value[axis] / value[3]).round() as u8;
    [rgb(0), rgb(1), rgb(2), alpha]
}

fn reduction_weights(index: i32, size: i32, scale: f64) -> (i32, Vec<f64>) {
    // Center the widened filter on the same continuous grid used by the warp.
    let center = (f64::from(index) + 0.5) / scale - 0.5;
    let first = (center - 2.0 / scale).ceil() as i32;
    let last = (center + 2.0 / scale).floor() as i32;
    let start = first.clamp(0, size - 1);
    let end = last.clamp(0, size - 1);
    let mut weights = vec![0.0; (end - start + 1) as usize];
    for tap in first..=last {
        let offset = (tap.clamp(start, end) - start) as usize;
        weights[offset] += cubic_kernel((f64::from(tap) - center) * scale);
    }
    let sum: f64 = weights.iter().sum();
    for weight in &mut weights {
        *weight /= sum;
    }
    (start, weights)
}

fn cubic_kernel(distance: f64) -> f64 {
    let distance = distance.abs();
    if distance < 1.0 {
        (1.25 * distance - 2.25) * distance * distance + 1.0
    } else if distance < 2.0 {
        ((-0.75 * distance + 3.75) * distance - 6.0) * distance + 3.0
    } else {
        0.0
    }
}

fn cubic(fraction: f64) -> [f64; 4] {
    [
        cubic_kernel(fraction + 1.0),
        cubic_kernel(fraction),
        cubic_kernel(1.0 - fraction),
        cubic_kernel(2.0 - fraction),
    ]
}
