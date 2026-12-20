use serde::{Deserialize, Serialize};

use super::{Document, Image, Layer, canvas_size};
use crate::Blend;

pub(super) const MAX_EXPOSURES: usize = 12;
pub(super) const MAX_STACK_PIXELS: u64 = 18_000_000;

/// How visible raster exposures in an embedded Smart Object are combined.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartStackMode {
    /// Composite the editable layers normally.
    #[default]
    None,
    /// Average every contributing sample.
    Mean,
    /// Select the middle value of each channel.
    Median,
    /// Select the lowest value of each channel.
    Minimum,
    /// Select the highest value of each channel.
    Maximum,
    /// Subtract the minimum from the maximum in each channel.
    Range,
    /// Sum the values of each channel, clipping to the channel range.
    Summation,
}

impl SmartStackMode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Mean => "mean",
            Self::Median => "median",
            Self::Minimum => "minimum",
            Self::Maximum => "maximum",
            Self::Range => "range",
            Self::Summation => "summation",
        }
    }

    /// Parses a public stack mode name, including min and max aliases.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "none" => Ok(Self::None),
            "mean" => Ok(Self::Mean),
            "median" => Ok(Self::Median),
            "minimum" | "min" => Ok(Self::Minimum),
            "maximum" | "max" => Ok(Self::Maximum),
            "range" => Ok(Self::Range),
            "summation" => Ok(Self::Summation),
            _ => Err(
                "expected stack mode none, mean, median, minimum, maximum, range or summation"
                    .into(),
            ),
        }
    }

    fn combine(self, values: &mut [u8]) -> u8 {
        let sum = || {
            values
                .iter()
                .map(|&value| usize::from(value))
                .sum::<usize>()
        };
        let extrema = || (*values.iter().min().unwrap(), *values.iter().max().unwrap());
        let count = values.len();
        match self {
            Self::None => unreachable!("ordinary compositing uses the source document"),
            Self::Mean => ((sum() + count / 2) / count) as u8,
            Self::Median => {
                values.sort_unstable();
                (u16::from(values[(count - 1) / 2]) + u16::from(values[count / 2])).div_ceil(2)
                    as u8
            }
            Self::Minimum => extrema().0,
            Self::Maximum => extrema().1,
            Self::Range => {
                let (min, max) = extrema();
                max - min
            }
            Self::Summation => sum().min(255) as u8,
        }
    }
}

pub(super) fn validate(document: &Document, mode: SmartStackMode) -> Result<u64, String> {
    if mode == SmartStackMode::None {
        return Ok(0);
    }
    if !document.groups.is_empty()
        || document.layers.iter().any(|layer| {
            layer.visible
                && (layer.guide
                    || layer.blend != Blend::Normal
                    || layer
                        .raster
                        .as_ref()
                        .is_none_or(|raster| raster.smart.is_some() || raster.sequence.is_some()))
        })
    {
        return Err(
            "stack modes require visible, ungrouped still raster layers with Normal blending and no guides"
                .into(),
        );
    }
    let count = document.layers.iter().filter(|layer| layer.visible).count();
    if !(1..=MAX_EXPOSURES).contains(&count) {
        return Err(format!(
            "stack modes require 1 to {MAX_EXPOSURES} visible exposures"
        ));
    }
    let (width, height) = canvas_size(document)?;
    let pixels = u64::from(width) * u64::from(height) * count as u64;
    if pixels > MAX_STACK_PIXELS {
        return Err("Smart Object stack exceeds its rendered pixel budget".into());
    }
    let source_pixels: u64 = document
        .layers
        .iter()
        .filter(|layer| layer.visible)
        .filter_map(|layer| layer.raster.as_ref())
        .map(|raster| u64::from(raster.width) * u64::from(raster.height))
        .sum();
    if source_pixels > 2 * MAX_STACK_PIXELS {
        return Err("Smart Object stack exceeds its source pixel budget".into());
    }
    Ok(pixels + source_pixels)
}

pub(super) fn render(document: &Document, mode: SmartStackMode) -> Result<Image, String> {
    validate(document, mode)?;
    let (width, height) = canvas_size(document)?;
    let mut exposure = document.clone();
    exposure.selection = None;
    let mut samples = Vec::new();
    for layer in document.layers.iter().filter(|layer| layer.visible) {
        exposure.layers.clear();
        exposure.layers.push(layer.clone());
        let rgba = match sample_exposure(&exposure, layer, width, height)? {
            Some(rgba) => rgba,
            None => crate::png_render::PngPlan::new(&exposure, None, 1, None)?
                .render_pixels(&exposure, None)?,
        };
        samples.push(rgba);
    }
    let mut output = vec![0; width as usize * height as usize * 4];
    let mut channels = [[0; MAX_EXPOSURES]; 3];
    for (index, pixel) in output.chunks_exact_mut(4).enumerate() {
        let mut count = 0;
        for sample in &samples {
            let rgba = &sample[index * 4..][..4];
            if rgba[3] != 0 {
                for channel in 0..3 {
                    channels[channel][count] = rgba[channel];
                }
                count += 1;
            }
        }
        if count != 0 {
            for channel in 0..3 {
                pixel[channel] = mode.combine(&mut channels[channel][..count]);
            }
            pixel[3] = 255;
        }
    }
    super::super::encode_image(width, height, output)
}

// Plain raster layers can be sampled directly from straight RGBA. Effects,
// masks and other composition-dependent styling use the document renderer.
fn sample_exposure(
    document: &Document,
    layer: &Layer,
    width: u32,
    height: u32,
) -> Result<Option<Vec<u8>>, String> {
    let raster = layer.raster.as_ref().expect("validated raster exposure");
    if layer.opacity != 1.0 || !layer.effects.is_empty() || raster.mask.is_some() {
        return Ok(None);
    }
    let [a, b, c, d, e, f] = layer
        .transform
        .map_or([1., 0., 0., 1., 0., 0.], |matrix| matrix.0);
    let determinant = a * d - b * c;
    if determinant == 0.0 || !determinant.is_finite() {
        return Ok(None);
    }
    let scale_x = f64::from(raster.width) / layer.width;
    let scale_y = f64::from(raster.height) / layer.height;
    if !scale_x.is_finite() || !scale_y.is_finite() {
        return Ok(None);
    }
    let png = document
        .asset_png(&raster.asset)
        .ok_or("missing source exposure")?;
    let (_, _, source) = super::super::decode_rgba(png, true)?;
    let sample = |x: i32, y: i32| {
        if x < 0 || y < 0 || x as u32 >= raster.width || y as u32 >= raster.height {
            return [0; 4];
        }
        let start = (y as usize * raster.width as usize + x as usize) * 4;
        source[start..start + 4]
            .try_into()
            .expect("RGBA exposure pixel")
    };
    let mut output = vec![0; width as usize * height as usize * 4];
    for (index, pixel) in output.chunks_exact_mut(4).enumerate() {
        let x = (index % width as usize) as f64 + 0.5 - e;
        let y = (index / width as usize) as f64 + 0.5 - f;
        let sx = ((d * x - c * y) / determinant - layer.x) * scale_x - 0.5;
        let sy = ((-b * x + a * y) / determinant - layer.y) * scale_y - 0.5;
        if sx > -1.0 && sx < f64::from(raster.width) && sy > -1.0 && sy < f64::from(raster.height) {
            pixel.copy_from_slice(&bilinear_sample(sx, sy, &sample));
        }
    }
    Ok(Some(output))
}

fn bilinear_sample(x: f64, y: f64, sample: &impl Fn(i32, i32) -> [u8; 4]) -> [u8; 4] {
    let (left, top) = (x.floor(), y.floor());
    let (u, v) = (x - left, y - top);
    let (left, top) = (left as i32, top as i32);
    if u == 0.0 && v == 0.0 {
        return sample(left, top);
    }
    let mut sum = [0.0; 4];
    for (dx, horizontal) in [1.0 - u, u].into_iter().enumerate() {
        for (dy, vertical) in [1.0 - v, v].into_iter().enumerate() {
            let tap = sample(left + dx as i32, top + dy as i32);
            let alpha = f64::from(tap[3]) * (horizontal * vertical);
            for channel in 0..3 {
                sum[channel] += f64::from(tap[channel]) * alpha;
            }
            sum[3] += alpha;
        }
    }
    let alpha = sum[3].round() as u8;
    if alpha == 0 {
        return [0; 4];
    }
    let channel = |i: usize| (sum[i] / sum[3]).round() as u8;
    [channel(0), channel(1), channel(2), alpha]
}
