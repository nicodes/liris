//! Mask feathering with a symmetric fractional-box kernel and sustained edges.

use std::{collections::BTreeMap, io::Cursor, sync::Arc};

use super::super::{Image, decode_rgba, digest};

pub(super) type Cache = Arc<std::sync::OnceLock<Result<Derived, String>>>;

#[derive(Debug)]
pub(in crate::raster) struct Derived {
    pub(in crate::raster) asset: String,
    pub(in crate::raster) image: Image,
}

impl Derived {
    pub(super) fn alpha(&self) -> Result<Vec<u8>, String> {
        // The derived image stores alpha as its palette index. Reading
        // without EXPAND keeps Apply Mask on the rendered eight-bit values.
        let decode_error = |error| format!("cannot decode feathered mask PNG: {error}");
        let mut reader = png::Decoder::new(Cursor::new(self.image.png.as_slice()))
            .read_info()
            .map_err(decode_error)?;
        let mut output = vec![0; self.image.width as usize * self.image.height as usize];
        reader.next_frame(&mut output).map_err(decode_error)?;
        reader.finish().map_err(decode_error)?;
        Ok(output)
    }
}

pub(super) fn derive(bytes: &[u8], radius: f64) -> Result<Derived, String> {
    let (width, height, rgba) = decode_rgba(bytes, true)?;
    let mut values = rgba
        .chunks_exact(4)
        .map(|pixel| f64::from(pixel[3]))
        .collect::<Vec<_>>();
    drop(rgba);
    let (w, h) = (width as usize, height as usize);
    let filter = Feather::new(radius);
    let mut input = Vec::with_capacity(w.max(h));
    let mut scratch = LineScratch::default();
    if w > 1 {
        for row in values.chunks_exact_mut(w) {
            input.clear();
            input.extend_from_slice(row);
            filter.line(&input, &mut scratch);
            row.copy_from_slice(&scratch.a);
        }
    }
    if h > 1 {
        for x in 0..w {
            input.clear();
            input.extend(values[x..].iter().step_by(w).copied());
            filter.line(&input, &mut scratch);
            for (pixel, value) in values[x..].iter_mut().step_by(w).zip(&scratch.a) {
                *pixel = *value;
            }
        }
    }
    let alpha = values
        .into_iter()
        .map(|value| value.round().clamp(0.0, 255.0) as u8)
        .collect::<Vec<_>>();

    // One byte per pixel plus a constant white palette and an alpha table.
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_palette(vec![255; 256 * 3]);
    encoder.set_trns((0u8..=255).collect::<Vec<_>>());
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let encode = || -> Result<(), png::EncodingError> {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&alpha)?;
        writer.finish()
    };
    encode().map_err(|error| format!("cannot encode feathered mask PNG: {error}"))?;
    Ok(Derived {
        asset: digest(&png),
        image: Image {
            png: Arc::new(png),
            white_rgb: true,
            width,
            height,
        },
    })
}

#[derive(Default)]
struct LineScratch {
    a: Vec<f64>,
    b: Vec<f64>,
    moments: Vec<[f64; 3]>,
}

struct Feather {
    support: usize,
    outer: f64,
    inner: f64,
    taps: Vec<(isize, f64)>,
}

impl Feather {
    fn new(radius: f64) -> Self {
        let effective = radius
            .hypot((1.0_f64 / 6.0).sqrt())
            .min(radius + 0.079 * -(-12.0 * radius).exp_m1());
        let variance = effective * effective;
        let m = (((4.0 * variance + 1.0).sqrt() - 1.0) * 0.5).floor() as usize;
        let half = (m + 1) as f64;
        let outer = (variance - m as f64 * half) / (2.0 * half * (2 * m + 3) as f64);
        let inner = (1.0 - 2.0 * outer) / (2 * m + 1) as f64;
        let mut taps = BTreeMap::<isize, f64>::new();
        // Each box is a weighted sum of a narrow and a wide uniform box.
        // Applying three uniform boxes to a signal uses a third prefix sum
        // evaluated at each subset of the three kernel boundaries.
        for wide in 0..=3 {
            let radii = [0, 1, 2].map(|index| m + usize::from(index < wide));
            let weight = (inner - outer).powi(3 - wide)
                * outer.powi(wide)
                * if matches!(wide, 1 | 2) { 3.0 } else { 1.0 };
            for subset in 0u8..8 {
                let offset = radii
                    .iter()
                    .enumerate()
                    .map(|(index, radius)| {
                        if subset & (1 << index) == 0 {
                            *radius as isize
                        } else {
                            -(*radius as isize) - 1
                        }
                    })
                    .sum();
                let signed = if subset.count_ones() % 2 == 0 {
                    weight
                } else {
                    -weight
                };
                *taps.entry(offset).or_default() += signed;
            }
        }
        Self {
            support: m + 1,
            outer,
            inner,
            taps: taps.into_iter().collect(),
        }
    }

    fn line(&self, input: &[f64], scratch: &mut LineScratch) {
        scratch.a.clear();
        if input.iter().all(|value| *value == input[0]) {
            scratch.a.extend_from_slice(input);
            return;
        }
        let pad = 3 * self.support;
        if pad <= 2 * input.len() {
            // Extend once by the full composite support, then shrink each pass.
            scratch.a.resize(pad, input[0]);
            scratch.a.extend_from_slice(input);
            scratch
                .a
                .resize(input.len() + 2 * pad, input[input.len() - 1]);
            for _ in 0..3 {
                scratch.b.clear();
                let radius = self.support;
                let mut inside = scratch.a[1..2 * radius].iter().sum::<f64>();
                for i in 0..scratch.a.len() - 2 * radius {
                    scratch.b.push(
                        self.inner * inside
                            + self.outer * (scratch.a[i] + scratch.a[i + 2 * radius]),
                    );
                    inside += scratch.a[i + 2 * radius] - scratch.a[i + 1];
                }
                std::mem::swap(&mut scratch.a, &mut scratch.b);
            }
        } else {
            self.short_line(input, scratch);
        }
    }

    fn short_line(&self, input: &[f64], scratch: &mut LineScratch) {
        scratch.moments.clear();
        let base = input[0];
        let tail = input[input.len() - 1] - base;
        let mut sum = [0.0; 3];
        for (j, value) in input.iter().enumerate() {
            let delta = value - base;
            let j = j as f64;
            sum[0] += delta;
            sum[1] += j * delta;
            sum[2] += j * j * delta;
            scratch.moments.push(sum);
        }
        let third_prefix = |k: isize| {
            if k < 0 {
                return 0.0;
            }
            let [s0, s1, s2] = scratch.moments[(k as usize).min(input.len() - 1)];
            let x = k as f64;
            let mut result = ((x + 1.0) * (x + 2.0) * s0 - (2.0 * x + 3.0) * s1 + s2) * 0.5;
            if k as usize >= input.len() {
                let n = x - input.len() as f64 + 1.0;
                result += tail * n * (n + 1.0) * (n + 2.0) / 6.0;
            }
            result
        };
        for i in 0..input.len() {
            scratch.a.push(
                base + self
                    .taps
                    .iter()
                    .map(|(offset, weight)| weight * third_prefix(i as isize + offset))
                    .sum::<f64>(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_boxes_match_measured_impulses_and_the_sustained_step_is_symmetric() {
        let mut scratch = LineScratch::default();
        let mut impulse = [0.0; 81];
        impulse[40] = 255.0;
        for (radius, expected) in [
            (4.0, &[24, 23, 22, 19, 16, 12, 9, 6, 4, 2, 1, 0][..]),
            (1.0, &[94, 61, 18, 2, 0]),
            (0.5, &[183, 34, 2, 0]),
        ] {
            Feather::new(radius).line(&impulse, &mut scratch);
            for (i, want) in expected.iter().enumerate() {
                let got = scratch.a[40 + i].round() as i32;
                assert!(
                    (got - want).abs() <= 1,
                    "radius {radius}, offset {i}, got {got}, expected {want}"
                );
                assert!((scratch.a[40 + i] - scratch.a[40 - i]).abs() < 1e-9);
            }
        }
        let mut step = [0.0; 80];
        step[40..].fill(255.0);
        let filter = Feather::new(4.0);
        filter.line(&step, &mut scratch);
        assert_eq!(scratch.a[0], 0.0);
        assert!((scratch.a[79] - 255.0).abs() < 1e-10);
        for i in 0..40 {
            assert!((scratch.a[i] + scratch.a[79 - i] - 255.0).abs() < 1e-9);
            assert!(scratch.a[i] <= scratch.a[i + 1]);
        }
    }

    #[test]
    fn bounded_short_axis_matches_full_padding_including_large_radii() {
        let original = [12.0, 180.0, 35.0, 252.0, 103.0];
        for radius in [0.05, 0.5, 1.0, 4.0, 80.0, 1000.0] {
            let filter = Feather::new(radius);
            let pad = filter.support * 3;
            let mut padded = vec![original[0]; pad];
            padded.extend_from_slice(&original);
            padded.resize(original.len() + pad * 2, original[4]);
            let mut direct = LineScratch::default();
            let mut accelerated = LineScratch::default();
            filter.line(&padded, &mut direct);
            filter.short_line(&original, &mut accelerated);
            for (&a, &b) in accelerated
                .a
                .iter()
                .zip(&direct.a[pad..pad + original.len()])
            {
                assert!((a - b).abs() < 1e-7, "radius={radius}, {a} vs {b}");
            }
        }
    }
}
