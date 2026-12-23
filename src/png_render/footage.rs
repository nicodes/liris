//! Draws linked footage from its decoded pixels, without a PNG in between.
//!
//! An axis-aligned picture is copied, or resampled with a filter that also covers the skipped
//! source pixels when the picture gets smaller. Its edges are smooth, so slow zooms do not jump.
use resvg::tiny_skia as sk;

/// Differences below this part of a pixel are rounding.
const SNAP: f32 = 0.01;

/// Pixels without padding: RGB, or RGBA whose colors are not multiplied by alpha.
#[derive(Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: &'a [u8],
}

impl Frame<'_> {
    /// Four bytes for each pixel if the recording has alpha, or else three.
    fn channels(self) -> usize {
        if self.pixels.len() == self.width as usize * self.height as usize * 4 {
            4
        } else {
            3
        }
    }
}

/// Puts one color with an alpha from 0 to 1 over a pixel. The color is
/// already multiplied by that alpha.
fn blend(pixel: &mut [u8], color: [f32; 3], alpha: f32) {
    let [red, green, blue] = color;
    for (value, color) in pixel.iter_mut().zip([red, green, blue, alpha * 255.0]) {
        *value = (color + f32::from(*value) * (1.0 - alpha) + 0.5) as u8;
    }
}

pub(super) fn draw(frame: Frame<'_>, transform: sk::Transform, target: &mut sk::Pixmap) {
    let sk::Transform {
        sx,
        kx,
        ky,
        sy,
        tx,
        ty,
    } = transform;
    let (width, height) = (frame.width as f32, frame.height as f32);
    if sx <= 0.0 || sy <= 0.0 || (kx * height).abs() > SNAP || (ky * width).abs() > SNAP {
        draw_turned(frame, transform, target);
        return;
    }
    let same = |scale: f32, length: f32, origin: f32| {
        ((scale - 1.0) * length).abs() < SNAP && (origin - origin.round()).abs() < SNAP
    };
    if same(sx, width, tx) && same(sy, height, ty) {
        copy(frame, tx.round() as i64, ty.round() as i64, target);
        return;
    }
    let columns = Axis::new(tx, sx, frame.width, target.width());
    let rows = Axis::new(ty, sy, frame.height, target.height());
    if !columns.coverage.is_empty() && !rows.coverage.is_empty() {
        resample(frame, &columns, &rows, target);
    }
}

fn copy(frame: Frame<'_>, x: i64, y: i64, target: &mut sk::Pixmap) {
    let (width, height) = (i64::from(target.width()), i64::from(target.height()));
    let (left, right) = (x.max(0), (x + i64::from(frame.width)).min(width));
    let (top, bottom) = (y.max(0), (y + i64::from(frame.height)).min(height));
    if left >= right {
        return;
    }
    let data = target.data_mut();
    let channels = frame.channels();
    for row in top..bottom {
        let from = ((row - y) * i64::from(frame.width) + left - x) as usize * channels;
        let to = ((row * width + left) * 4) as usize;
        let count = (right - left) as usize;
        let source = &frame.pixels[from..from + count * channels];
        let pixels = data[to..to + count * 4].chunks_exact_mut(4);
        if channels == 4 {
            for (pixel, rgba) in pixels.zip(source.chunks_exact(4)) {
                match rgba[3] {
                    0 => {}
                    255 => pixel.copy_from_slice(rgba),
                    part => {
                        let alpha = f32::from(part) / 255.0;
                        let color = [rgba[0], rgba[1], rgba[2]];
                        blend(pixel, color.map(|value| f32::from(value) * alpha), alpha);
                    }
                }
            }
            continue;
        }
        for (pixel, rgb) in pixels.zip(source.chunks_exact(3)) {
            pixel.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
}

/// The source pixels and weights of each target pixel, along one axis.
struct Axis {
    first: usize,
    /// How much of each target pixel the picture covers, from 0 to 1.
    coverage: Vec<f32>,
    starts: Vec<usize>,
    weights: Vec<f32>,
    taps: usize,
}

impl Axis {
    fn new(origin: f32, scale: f32, source: u32, limit: u32) -> Self {
        let (origin, scale) = (f64::from(origin), f64::from(scale));
        let last = f64::from(source) * scale + origin;
        let first = origin.floor().clamp(0.0, f64::from(limit)) as usize;
        let end = last.ceil().clamp(0.0, f64::from(limit)) as usize;
        // A smaller picture needs a wider filter, or fine detail flickers.
        let stretch = (1.0 / scale).max(1.0);
        let reach = 2.0 * stretch;
        let source = source as usize;
        let taps = ((reach * 2.0).ceil() as usize + 1).min(source);
        let mut axis = Self {
            first,
            coverage: Vec::new(),
            starts: Vec::new(),
            weights: Vec::new(),
            taps,
        };
        for pixel in first..end {
            let left = pixel as f64;
            let covered = (left + 1.0).min(last) - left.max(origin);
            axis.coverage.push(covered.clamp(0.0, 1.0) as f32);
            let centre = (left + 0.5 - origin) / scale - 0.5;
            let from = (centre - reach).ceil() as i64;
            let to = (centre + reach).floor() as i64;
            let start = from.clamp(0, (source - taps) as i64) as usize;
            let mut weights = vec![0.0; taps];
            for index in from..=to {
                // Pixels outside the picture repeat its edge.
                let inside = index.clamp(0, source as i64 - 1) as usize;
                weights[(inside - start).min(taps - 1)] +=
                    kernel((index as f64 - centre) / stretch);
            }
            let sum: f64 = weights.iter().sum();
            axis.starts.push(start);
            axis.weights
                .extend(weights.iter().map(|weight| (weight / sum) as f32));
        }
        axis
    }

    fn weights(&self, at: usize) -> &[f32] {
        &self.weights[at * self.taps..][..self.taps]
    }
}

/// Catmull-Rom.
fn kernel(distance: f64) -> f64 {
    let x = distance.abs();
    if x < 1.0 {
        1.5 * x * x * x - 2.5 * x * x + 1.0
    } else if x < 2.0 {
        -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0
    } else {
        0.0
    }
}

fn resample(frame: Frame<'_>, columns: &Axis, rows: &Axis, target: &mut sk::Pixmap) {
    let width = columns.coverage.len();
    let stride = target.width() as usize * 4;
    let channels = frame.channels();
    let source_stride = frame.width as usize * channels;
    // The last rows that were resampled along x. Neighbouring target rows share most of them.
    let mut ready = vec![vec![[0.0_f32; 4]; width]; rows.taps];
    let mut held = vec![usize::MAX; rows.taps];
    let mut mixed = vec![[0.0_f32; 4]; width];
    let mut wide = vec![[0.0_f32; 4]; frame.width as usize];
    for (at, &down) in rows.coverage.iter().enumerate() {
        mixed.fill([0.5, 0.5, 0.5, 0.0]);
        for (offset, &weight) in rows.weights(at).iter().enumerate() {
            let row = rows.starts[at] + offset;
            let slot = row % rows.taps;
            if held[slot] != row {
                let source = &frame.pixels[row * source_stride..][..source_stride];
                // Four values for each pixel let the compiler use vector instructions.
                if channels == 4 {
                    // Hidden colors must not reach the visible pixels beside them.
                    for (pixel, rgba) in wide.iter_mut().zip(source.chunks_exact(4)) {
                        let alpha = f32::from(rgba[3]) / 255.0;
                        let [red, green, blue] =
                            [rgba[0], rgba[1], rgba[2]].map(|value| f32::from(value) * alpha);
                        *pixel = [red, green, blue, f32::from(rgba[3])];
                    }
                } else {
                    for (pixel, rgb) in wide.iter_mut().zip(source.chunks_exact(3)) {
                        *pixel = [f32::from(rgb[0]), f32::from(rgb[1]), f32::from(rgb[2]), 0.0];
                    }
                }
                resample_row(&wide, columns, &mut ready[slot]);
                held[slot] = row;
            }
            for (sum, pixel) in mixed.iter_mut().zip(&ready[slot]) {
                for (sum, value) in sum.iter_mut().zip(pixel) {
                    *sum += value * weight;
                }
            }
        }
        let start = (rows.first + at) * stride + columns.first * 4;
        let line = &mut target.data_mut()[start..start + width * 4];
        for ((pixel, rgb), across) in line.chunks_exact_mut(4).zip(&mixed).zip(&columns.coverage) {
            let alpha = across * down;
            if channels == 4 {
                let part = (rgb[3] / 255.0).clamp(0.0, 1.0);
                let color = [rgb[0], rgb[1], rgb[2]];
                let color = color.map(|value| (value - 0.5).clamp(0.0, part * 255.0) * alpha);
                blend(pixel, color, part * alpha);
            } else if alpha > 0.999 {
                pixel.copy_from_slice(&[rgb[0] as u8, rgb[1] as u8, rgb[2] as u8, 255]);
            } else {
                let source = [rgb[0] - 0.5, rgb[1] - 0.5, rgb[2] - 0.5, 255.0];
                for (value, colour) in pixel.iter_mut().zip(source) {
                    let colour = colour.clamp(0.0, 255.0);
                    *value = (colour * alpha + f32::from(*value) * (1.0 - alpha) + 0.5) as u8;
                }
            }
        }
    }
}

fn resample_row(source: &[[f32; 4]], columns: &Axis, output: &mut [[f32; 4]]) {
    for ((output, &start), weights) in output
        .iter_mut()
        .zip(&columns.starts)
        .zip(columns.weights.chunks_exact(columns.taps))
    {
        let mut sum = [0.0_f32; 4];
        for (pixel, weight) in source[start..].iter().zip(weights) {
            for (sum, value) in sum.iter_mut().zip(pixel) {
                *sum += value * weight;
            }
        }
        *output = sum;
    }
}

/// Rotated, skewed or mirrored footage uses the same filter as other pictures.
fn draw_turned(frame: Frame<'_>, transform: sk::Transform, target: &mut sk::Pixmap) {
    let Some(mut picture) = sk::Pixmap::new(frame.width, frame.height) else {
        return;
    };
    copy(frame, 0, 0, &mut picture);
    let Some(area) = sk::Rect::from_xywh(0.0, 0.0, frame.width as f32, frame.height as f32) else {
        return;
    };
    let paint = sk::Paint {
        shader: sk::Pattern::new(
            picture.as_ref(),
            sk::SpreadMode::Pad,
            sk::FilterQuality::Bicubic,
            1.0,
            sk::Transform::default(),
        ),
        ..Default::default()
    };
    target.fill_rect(area, &paint, transform, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(pixels: &[u8], width: u32, transform: sk::Transform, size: (u32, u32)) -> sk::Pixmap {
        let mut target = sk::Pixmap::new(size.0, size.1).unwrap();
        let height = pixels.len() as u32 / 3 / width;
        let frame = Frame {
            width,
            height,
            pixels,
        };
        draw(frame, transform, &mut target);
        target
    }

    #[test]
    fn footage_in_its_own_size_is_copied_and_cropped_to_the_board() {
        let pixels: Vec<u8> = (0..36).collect();
        let target = drawn(&pixels, 4, sk::Transform::from_translate(-1.0, 1.0), (4, 3));
        let at = |x, y| {
            let pixel = target.pixel(x, y).unwrap();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        };
        assert_eq!(at(0, 0), [0; 4]);
        assert_eq!(at(0, 1), [3, 4, 5, 255]);
        assert_eq!(at(2, 2), [21, 22, 23, 255]);
        assert_eq!(at(3, 1), [0; 4]);
    }

    #[test]
    fn footage_edges_follow_a_part_of_a_pixel() {
        let pixels = [200; 4 * 4 * 3];
        let target = drawn(
            &pixels,
            4,
            sk::Transform::from_row(1.5, 0.0, 0.0, 1.5, 1.25, 1.0),
            (10, 10),
        );
        let alpha = |x, y| target.pixel(x, y).unwrap().alpha();
        assert_eq!([alpha(0, 3), alpha(1, 3), alpha(2, 3)], [0, 191, 255]);
        assert_eq!([alpha(6, 3), alpha(7, 3), alpha(8, 3)], [255, 64, 0]);
        assert_eq!(target.pixel(3, 3).unwrap().red(), 200);
    }

    #[test]
    fn footage_with_alpha_shows_what_is_under_it() {
        // Red, then green that is hidden, in each row.
        let row = [
            [255, 0, 0, 255],
            [255, 0, 0, 255],
            [0, 255, 0, 0],
            [0, 255, 0, 0],
        ];
        let pixels = row.repeat(4).concat();
        let frame = Frame {
            width: 4,
            height: 4,
            pixels: &pixels,
        };
        for scale in [1.0, 4.0, 0.75] {
            let mut target = sk::Pixmap::new(16, 16).unwrap();
            target.fill(sk::Color::from_rgba8(0, 0, 200, 255));
            draw(frame, sk::Transform::from_scale(scale, scale), &mut target);
            let at = |x: f32| {
                let pixel = target.pixel((x * scale) as u32, scale as u32).unwrap();
                [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
            };
            assert_eq!(at(0.5), [255, 0, 0, 255], "{scale}");
            assert_eq!(at(3.5), [0, 0, 200, 255], "{scale}");
            assert!(target.pixels().iter().all(|pixel| pixel.green() == 0));
        }
        let half = [100, 200, 40, 128];
        let mut target = sk::Pixmap::new(1, 1).unwrap();
        let frame = Frame {
            width: 1,
            height: 1,
            pixels: &half,
        };
        draw(frame, sk::Transform::identity(), &mut target);
        assert_eq!(target.data(), [50, 100, 20, 128]);
    }

    #[test]
    fn small_footage_averages_fine_detail() {
        let pixels: Vec<u8> = (0..64 * 64)
            .flat_map(|index| {
                [if (index + index / 64) % 2 == 0 {
                    255
                } else {
                    0
                }; 3]
            })
            .collect();
        let target = drawn(&pixels, 64, sk::Transform::from_scale(0.25, 0.25), (16, 16));
        for pixel in target.pixels() {
            assert!((120..=136).contains(&pixel.red()), "{pixel:?}");
        }
    }
}
