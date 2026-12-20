//! Manual radial correction at the native canvas size.
use serde::{Deserialize, Serialize};

use super::{
    PrintDensity,
    perspective::{add_pixel, finish_pixel},
};
use crate::raster::pixel_count;

/// How to fill source taps beyond the image boundary.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoLensEdge {
    #[default]
    Transparency,
    Extend,
    Black,
    White,
}

/// One manual radial correction. Zero preserves the current raster.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoRadialLens {
    pub distortion: f64,
    #[serde(default)]
    pub edge: PhotoLensEdge,
}

#[derive(Serialize)]
pub struct PhotoLensReport {
    pub width: u32,
    pub height: u32,
    pub center: [f64; 2],
    pub distortion: f64,
    pub edge: PhotoLensEdge,
    pub density: Option<PrintDensity>,
}

impl PhotoLensReport {
    pub(crate) fn new(
        [width, height]: [u32; 2],
        density: Option<PrintDensity>,
        lens: PhotoRadialLens,
    ) -> Result<Self, String> {
        if !(-100.0..=100.0).contains(&lens.distortion) {
            return Err("Lens distortion must be a finite number from -100 to 100".into());
        }
        Ok(Self {
            width,
            height,
            center: [f64::from(width) / 2.0, f64::from(height) / 2.0],
            distortion: lens.distortion,
            edge: lens.edge,
            density,
        })
    }

    pub(crate) fn pixels(&self, rgba: &[u8]) -> Result<Vec<u8>, String> {
        let mut result = Vec::new();
        result
            .try_reserve_exact(4 * pixel_count(self.width, self.height) as usize)
            .map_err(|error| format!("cannot allocate radial lens output: {error}"))?;
        let [cx, cy] = self.center;
        let coefficient = self.distortion / (400.0 * (cx * cx + cy * cy));
        for y in 0..self.height {
            let dy = f64::from(y) + 0.5 - cy;
            for x in 0..self.width {
                let dx = f64::from(x) + 0.5 - cx;
                let scale = 1.0 - coefficient * (dx * dx + dy * dy);
                result.extend_from_slice(
                    &self.sample(rgba, [cx + dx * scale - 0.5, cy + dy * scale - 0.5]),
                );
            }
        }
        Ok(result)
    }

    fn sample(&self, rgba: &[u8], [x, y]: [f64; 2]) -> [u8; 4] {
        let [right, bottom] = [f64::from(self.width - 1), f64::from(self.height - 1)];
        let coverage = |value: f64, limit: f64| (1.0 + value.min(limit - value)).clamp(0.0, 1.0);
        let covered = match self.edge {
            PhotoLensEdge::Extend => 1.0,
            _ => coverage(x, right) * coverage(y, bottom),
        };
        let fill = match self.edge {
            PhotoLensEdge::Black => [0, 0, 0, 255],
            PhotoLensEdge::White => [255; 4],
            _ => [0; 4],
        };
        if covered == 0.0 {
            return fill;
        }
        let [x, y] = [x.clamp(0.0, right), y.clamp(0.0, bottom)];
        let [left, top] = [x.floor() as i32, y.floor() as i32];
        let [horizontal, vertical] = [
            cubic_weights(x - f64::from(left)),
            cubic_weights(y - f64::from(top)),
        ];
        let mut value = [0.0; 4];
        for (row, wy) in vertical.into_iter().enumerate() {
            for (column, wx) in horizontal.into_iter().enumerate() {
                add_pixel(
                    &mut value,
                    self.tap(rgba, left - 1 + column as i32, top - 1 + row as i32),
                    wx * wy,
                );
            }
        }
        // Keep the one-pixel edge transition independent of the cubic taps.
        // Clamp overshoots in premultiplied space before compositing the fill.
        for color in &mut value[..3] {
            *color = color.clamp(0.0, 255.0 * 255.0) * covered;
        }
        value[3] = value[3].clamp(0.0, 255.0) * covered;
        add_pixel(&mut value, fill, 1.0 - covered);
        finish_pixel(value)
    }

    fn tap(&self, rgba: &[u8], x: i32, y: i32) -> [u8; 4] {
        let [width, height] = [self.width as i32, self.height as i32];
        let column = x.clamp(0, width - 1);
        let row = y.clamp(0, height - 1);
        let start = 4 * (row * width + column) as usize;
        rgba[start..start + 4]
            .try_into()
            .expect("four RGBA channels")
    }
}

/// Catmull–Rom interpolation across the four adjacent sample centers.
fn cubic_weights(fraction: f64) -> [f64; 4] {
    let square = fraction * fraction;
    let cube = square * fraction;
    [
        -0.5 * fraction + square - 0.5 * cube,
        1.0 - 2.5 * square + 1.5 * cube,
        0.5 * fraction + 2.0 * square - 1.5 * cube,
        -0.5 * square + 0.5 * cube,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_radial_lens_maps_non_square_images_and_all_edges() {
        let [width, height] = [96, 72];
        let input = (0..height)
            .flat_map(|y| (0..width).flat_map(move |x| [2 * x as u8, 2 * y as u8, 127, 255]))
            .collect::<Vec<_>>();
        let rendered = |distortion, edge| {
            PhotoLensReport::new([width, height], None, PhotoRadialLens { distortion, edge })
                .unwrap()
                .pixels(&input)
                .unwrap()
        };
        let inward = rendered(40.0, PhotoLensEdge::Transparency);
        let center = 4 * (36 * width + 48) as usize;
        assert_eq!(&inward[center..center + 4], &[96, 72, 127, 255]);
        assert_eq!(&inward[..4], &[9, 7, 127, 255]);
        assert_eq!(&inward[48 * 4..49 * 4], &[96, 2, 127, 255]);
        for (edge, corner) in [
            (PhotoLensEdge::Transparency, [0; 4]),
            (PhotoLensEdge::Extend, [0, 0, 127, 255]),
            (PhotoLensEdge::White, [255; 4]),
            (PhotoLensEdge::Black, [0, 0, 0, 255]),
        ] {
            let outward = rendered(-100.0, edge);
            assert_eq!(&outward[..4], &corner);
            assert_eq!(&outward[center..center + 4], &[96, 72, 127, 255]);
            if edge == PhotoLensEdge::Transparency {
                assert!(
                    outward
                        .chunks_exact(4)
                        .any(|pixel| (1..255).contains(&pixel[3]))
                );
            }
        }
    }

    #[test]
    fn radial_lens_interpolates_alpha_without_hidden_rgb_fringe() {
        let lens = PhotoRadialLens {
            distortion: 30.0,
            edge: PhotoLensEdge::Transparency,
        };
        let report = PhotoLensReport::new([2, 1], None, lens).unwrap();
        let rgba = [255, 0, 0, 0, 0, 0, 255, 255];
        assert_eq!(report.sample(&rgba, [0.5, 0.0]), [0, 0, 255, 128]);
        for invalid in [f64::NAN, f64::INFINITY, -100.1, 100.1] {
            assert!(
                PhotoLensReport::new(
                    [2, 1],
                    None,
                    PhotoRadialLens {
                        distortion: invalid,
                        ..lens
                    }
                )
                .is_err()
            );
        }
    }
}
