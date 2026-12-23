//! Precision-preserving editing and interchange of a single Photo source.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Image, Placement, Raster, digest, encode_image};

mod formats;
pub(crate) use formats::{decode_cached_tiff_rgba, validate_cached_tiff};
mod profile;

#[cfg(test)]
mod tests;

pub const PHOTO_DEPTH_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 750_000;
const MAX_SIDE: u32 = 4096;
const MAX_LINEAR: f32 = 65_536.0;
const MAX_EXPOSURE: f32 = 12.0;
const MAGIC: &[u8; 8] = b"LIRIF32\0";

type Pixel = [f32; 4];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DepthFormat {
    Png,
    Tiff,
    Jpeg,
    Hdr,
}

impl DepthFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "tif" | "tiff" => Ok(Self::Tiff),
            "jpg" | "jpeg" => Ok(Self::Jpeg),
            "hdr" | "rgbe" => Ok(Self::Hdr),
            _ => Err("expected png, tiff, jpeg or Radiance hdr".into()),
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Tiff => "tiff",
            Self::Jpeg => "jpg",
            Self::Hdr => "hdr",
        }
    }
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Tiff => "image/tiff",
            Self::Jpeg => "image/jpeg",
            Self::Hdr => "image/vnd.radiance",
        }
    }
    fn sample_depth(self, packed_depth: u8) -> u8 {
        if self == Self::Hdr { 8 } else { packed_depth }
    }

    fn encoding(self, depth: u8) -> &'static str {
        match (self, depth) {
            (Self::Hdr, _) => "rgbe-shared-exponent",
            (Self::Jpeg, _) => "jpeg-dct",
            (_, 32) => "float32",
            _ => "unorm",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Transfer {
    Srgb,
    LinearSrgb,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Profile {
    Icc,
    PngSrgb,
    Chromaticities,
    Primaries,
    Assumed,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SourceColor {
    transfer: Transfer,
    profile: Profile,
}

impl SourceColor {
    fn decode_rgb(self, values: [f32; 3]) -> [f32; 3] {
        if self.transfer == Transfer::Srgb {
            values.map(srgb_to_linear)
        } else {
            values
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DepthPhoto {
    pub(crate) source: String,
    layer: String,
    proxy: String,
    input: DepthFormat,
    input_depth: u8,
    color: SourceColor,
    exposure: f32,
    crop: [u32; 4],
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DepthEdit {
    Adjust {
        exposure: Option<f32>,
        crop: Option<[u32; 4]>,
        #[serde(default)]
        full: bool,
    },
    ConvertToEight,
}

/// Precision, range and transparency treatment for a high-depth Photo export.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthExport {
    pub format: DepthFormat,
    pub depth: Option<u8>,
    #[serde(default)]
    pub allow_loss: bool,
    #[serde(default = "jpeg_quality")]
    pub quality: u8,
}

fn jpeg_quality() -> u8 {
    94
}

struct Original {
    width: u32,
    height: u32,
    format: DepthFormat,
    depth: u8,
    color: SourceColor,
    pixels: Vec<Pixel>,
    print_density: Option<crate::PrintDensity>,
}

impl Original {
    fn native_bytes(&self) -> Vec<u8> {
        let mut values = Vec::with_capacity(16 + self.pixels.len() * 16);
        values.extend(MAGIC);
        values.extend(self.width.to_le_bytes());
        values.extend(self.height.to_le_bytes());
        for pixel in &self.pixels {
            for sample in pixel {
                values.extend(sample.to_le_bytes());
            }
        }
        values
    }
}

fn dimensions(width: u32, height: u32) -> Result<usize, String> {
    let count = u64::from(width) * u64::from(height);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || count > MAX_PIXELS {
        return Err(format!(
            "high-depth Photo supports dimensions up to {MAX_SIDE} and at most {MAX_PIXELS} pixels"
        ));
    }
    Ok(count as usize)
}

fn valid_pixel(pixel: Pixel) -> bool {
    pixel[..3]
        .iter()
        .all(|value| (0.0..=MAX_LINEAR).contains(value))
        && (0.0..=1.0).contains(&pixel[3])
}

pub(crate) fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn inspect_native(bytes: &[u8]) -> Result<(u32, u32), String> {
    let source = Samples::new(bytes)?;
    if !source
        .data
        .chunks_exact(16)
        .all(|pixel| valid_pixel(decode_pixel(pixel)))
    {
        return Err(
            "high-depth source contains invalid, nonfinite, or out-of-range samples".into(),
        );
    }
    Ok((source.width, source.height))
}

struct Samples<'a> {
    width: u32,
    height: u32,
    data: &'a [u8],
}

impl<'a> Samples<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        if !bytes.starts_with(MAGIC) || bytes.len() < 16 {
            return Err("invalid native high-depth source header".into());
        }
        let width = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
        let height = u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
        let data = &bytes[16..];
        if dimensions(width, height)? * 16 != data.len() {
            return Err("native high-depth source dimensions do not match its samples".into());
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    fn cropped(&self, [x, y, w, h]: [u32; 4], exposure: f32) -> impl Iterator<Item = Pixel> + '_ {
        let gain = exposure.exp2();
        (y..y + h).flat_map(move |row| {
            let start = ((row * self.width + x) * 16) as usize;
            self.data[start..start + w as usize * 16]
                .chunks_exact(16)
                .map(move |bytes| {
                    let [r, g, b, a] = decode_pixel(bytes);
                    [r * gain, g * gain, b * gain, a]
                })
        })
    }
}

fn decode_pixel(bytes: &[u8]) -> Pixel {
    std::array::from_fn(|index| {
        f32::from_le_bytes(
            bytes[index * 4..index * 4 + 4]
                .try_into()
                .expect("native pixel component"),
        )
    })
}

fn checked_crop([x, y, w, h]: [u32; 4], width: u32, height: u32) -> Result<(), String> {
    if w == 0
        || h == 0
        || x.checked_add(w).is_none_or(|right| right > width)
        || y.checked_add(h).is_none_or(|bottom| bottom > height)
    {
        return Err(
            "high-depth Photo crop must be a nonempty integer rectangle inside the original image"
                .into(),
        );
    }
    Ok(())
}

fn validate_exposure(exposure: f32) -> Result<(), String> {
    if !(-MAX_EXPOSURE..=MAX_EXPOSURE).contains(&exposure) {
        return Err(
            "high-depth Photo exposure must be finite and between -12 and +12 stops".into(),
        );
    }
    Ok(())
}

fn proxy(source: &Samples<'_>, crop: [u32; 4], exposure: f32) -> Result<Image, String> {
    let pixels = source
        .cropped(crop, exposure)
        .flat_map(|[r, g, b, a]| {
            [
                linear_to_srgb(r.min(1.0)),
                linear_to_srgb(g.min(1.0)),
                linear_to_srgb(b.min(1.0)),
                a,
            ]
            .map(|value| (value * 255.0).round() as u8)
        })
        .collect();
    encode_image(crop[2], crop[3], pixels)
}

impl Document {
    /// Opens one raster source in Photo, retaining linear floating-point samples.
    pub fn from_depth_photo(bytes: &[u8], format: Option<DepthFormat>) -> Result<Self, String> {
        let source = formats::read(bytes, format)?;
        let width = source.width;
        let height = source.height;
        let data = source.native_bytes();
        let samples = Samples::new(&data)?;
        let crop = [0, 0, width, height];
        let image = proxy(&samples, crop, 0.0)?;
        let id = digest(&data);
        let digest_preview = digest(&image.png);
        let placement = Placement {
            id: "source".into(),
            x: 0.0,
            y: 0.0,
            raster: Raster {
                asset: digest_preview.clone(),
                original: None,
                sequence: None,
                footage: None,
                mask: None,
                smart: None,
                sampled_frame: None,
                width,
                height,
            },
            image,
        };
        let mut document = Document::from_raster(placement)?;
        document.print_density = source.print_density;
        document
            .raw_assets
            .insert_depth(id.clone(), data, (width, height));
        document.depth_photo = Some(DepthPhoto {
            source: id,
            layer: "source".into(),
            proxy: digest_preview,
            input: source.format,
            input_depth: source.depth,
            color: source.color,
            exposure: 0.0,
            crop,
        });
        document.validate_depth_photo()?;
        Ok(document)
    }

    /// Validates and summarizes samples and color metadata in an exchange file.
    pub fn inspect_depth_source(
        bytes: &[u8],
        format: Option<DepthFormat>,
    ) -> Result<Value, String> {
        let source = formats::read(bytes, format)?;
        Ok(json!({
            "format":source.format,"width":source.width,"height":source.height,"input_depth":source.depth,
            "sample_depth":source.format.sample_depth(source.depth),"encoding":source.format.encoding(source.depth),
            "color":source.color,"linear_range":linear_range(source.pixels.iter().copied()),
        }))
    }

    /// Returns the source dimensions, crop, exposure, profile and current linear sample range.
    pub fn photo_depth_state(&self) -> Result<Value, String> {
        let state = self
            .depth_photo
            .as_ref()
            .ok_or("this project has no high-depth Photo source")?;
        let source = Samples::new(self.raw_assets.depth_bytes(&state.source)?)?;
        Ok(json!({
            "source_format":state.input,"source_width":source.width,"source_height":source.height,
            "source_depth":state.input_depth,"precision":"linear-f32","color":state.color,"exposure":state.exposure,
            "source_sample_depth":state.input.sample_depth(state.input_depth),
            "source_encoding":state.input.encoding(state.input_depth),
            "crop":state.crop,"linear_range":linear_range(source.cropped(state.crop,state.exposure)),
            "display_proxy_depth":8,
        }))
    }

    pub(crate) fn edit_depth_photo(
        &mut self,
        edit: DepthEdit,
        work: &mut u64,
    ) -> Result<(), String> {
        match edit {
            DepthEdit::ConvertToEight => {
                self.validate_depth_photo()?;
                if self.depth_photo.take().is_none() {
                    return Err("this project has no high-depth Photo source".into());
                }
            }
            DepthEdit::Adjust {
                exposure,
                crop,
                full,
            } => {
                self.validate_depth_photo()?;
                let params = self
                    .depth_photo
                    .as_ref()
                    .ok_or("this project has no high-depth Photo source")?;
                let source = Samples::new(self.raw_assets.depth_bytes(&params.source)?)?;
                if full && crop.is_some() || exposure.is_none() && crop.is_none() && !full {
                    return Err("give an exposure, a crop, or a reset crop setting".into());
                }
                let crop = if full {
                    [0, 0, source.width, source.height]
                } else {
                    crop.unwrap_or(params.crop)
                };
                let exposure = exposure.unwrap_or(params.exposure);
                checked_crop(crop, source.width, source.height)?;
                validate_exposure(exposure)?;
                if crop == params.crop && exposure == params.exposure {
                    return Ok(());
                }
                let cost = dimensions(crop[2], crop[3])? as u64;
                *work = work
                    .checked_add(cost)
                    .filter(|cost| *cost <= 3_000_000)
                    .ok_or("high-depth preview batch exceeds the pixel work limit")?;
                let image = proxy(&source, crop, exposure)?;
                let asset = digest(&image.png);
                self.assets.insert(asset.clone(), image);
                let layer = &mut self.layers[0];
                let raster = layer.raster.as_mut().expect("checked depth display layer");
                raster.asset = asset.clone();
                raster.width = crop[2];
                raster.height = crop[3];
                layer.width = f64::from(crop[2]);
                layer.height = f64::from(crop[3]);
                self.width = layer.width;
                self.height = layer.height;
                let state = self.depth_photo.as_mut().expect("depth source exists");
                let previous = std::mem::replace(&mut state.proxy, asset);
                state.crop = crop;
                state.exposure = exposure;
                self.prune_raster_asset(&previous);
            }
        }
        Ok(())
    }

    pub(crate) fn validate_depth_photo(&self) -> Result<(), String> {
        let Some(state) = &self.depth_photo else {
            return Ok(());
        };
        let source = Samples::new(self.raw_assets.depth_bytes(&state.source)?)?;
        checked_crop(state.crop, source.width, source.height)?;
        validate_exposure(state.exposure)?;
        let valid = self.layers.first().is_some_and(|layer| {
            layer.id == state.layer
                && layer.x == 0.0
                && layer.y == 0.0
                && layer.width == self.width
                && layer.height == self.height
                && [self.width, self.height] == [f64::from(state.crop[2]), f64::from(state.crop[3])]
                && layer.opacity == 1.0
                && layer.visible
                && !layer.locked
                && layer.blend.is_normal()
                && layer.transform.is_none()
                && layer.keyframes.is_empty()
                && layer.span.is_none()
                && layer.raster.as_ref().is_some_and(|raster| {
                    raster.asset == state.proxy
                        && raster.original.is_none()
                        && raster.mask.is_none()
                        && raster.sequence.is_none()
                        && raster.smart.is_none()
                        && raster.sampled_frame.is_none()
                        && [raster.width, raster.height] == [state.crop[2], state.crop[3]]
                })
        });
        if !valid
            || self.layers.len() != 1
            || !self.groups.is_empty()
            || self.artboards.is_some()
            || self.timeline.is_some()
        {
            return Err("this high-depth Photo supports source exposure and crop edits; convert to 8-bit before layering or changing its display proxy".into());
        }
        if !matches!(
            (state.input, state.input_depth),
            (DepthFormat::Hdr, 32)
                | (DepthFormat::Jpeg, 8)
                | (DepthFormat::Png, 8 | 16)
                | (DepthFormat::Tiff, 8 | 16 | 32)
        ) {
            return Err("invalid high-depth Photo source precision metadata".into());
        }
        Ok(())
    }

    /// Lists the actual output sample encoding and any requested precision or alpha losses.
    pub fn depth_export_report(&self, options: &DepthExport) -> Result<Value, String> {
        let (source, state) = self.depth_source()?;
        export_report(&source, state, options)
    }

    /// Emits the current edited Photo at its native crop size.
    pub fn export_depth_photo(&self, options: &DepthExport) -> Result<Vec<u8>, String> {
        let (source, state) = self.depth_source()?;
        let report = export_report(&source, state, options)?;
        let losses = report["losses"].as_array().expect("loss report");
        if !options.allow_loss && !losses.is_empty() {
            return Err(format!(
                "high-depth Photo export requires explicit loss acceptance: {}",
                losses
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        let depth = depth_for(options)?;
        formats::write(
            state.crop[2],
            state.crop[3],
            source.cropped(state.crop, state.exposure),
            depth,
            options,
            self.print_density,
        )
    }

    fn depth_source(&self) -> Result<(Samples<'_>, &DepthPhoto), String> {
        self.validate_depth_photo()?;
        let state = self
            .depth_photo
            .as_ref()
            .ok_or("this project has no high-depth Photo source")?;
        Ok((
            Samples::new(self.raw_assets.depth_bytes(&state.source)?)?,
            state,
        ))
    }
}

fn linear_range(pixels: impl Iterator<Item = Pixel>) -> [f32; 2] {
    pixels.fold([f32::INFINITY, 0.0], |[lo, hi], pixel| {
        [
            lo.min(pixel[0].min(pixel[1]).min(pixel[2])),
            hi.max(pixel[0].max(pixel[1]).max(pixel[2])),
        ]
    })
}

fn depth_for(options: &DepthExport) -> Result<u8, String> {
    let depth = options.depth.unwrap_or(match options.format {
        DepthFormat::Png | DepthFormat::Tiff => 16,
        DepthFormat::Jpeg => 8,
        DepthFormat::Hdr => 32,
    });
    if !matches!(
        (options.format, depth),
        (DepthFormat::Png, 8 | 16)
            | (DepthFormat::Tiff, 8 | 16 | 32)
            | (DepthFormat::Jpeg, 8)
            | (DepthFormat::Hdr, 32)
    ) {
        return Err(
            "PNG supports 8/16-bit, TIFF 8/16/32-bit, JPEG 8-bit and Radiance HDR 32-bit RGBE"
                .into(),
        );
    }
    if !(1..=100).contains(&options.quality) {
        return Err("JPEG quality must be between 1 and 100".into());
    }
    Ok(depth)
}

fn export_report(
    source: &Samples<'_>,
    state: &DepthPhoto,
    options: &DepthExport,
) -> Result<Value, String> {
    let depth = depth_for(options)?;
    let (opaque, max) = source
        .cropped(state.crop, state.exposure)
        .fold((true, 0.0_f32), |(opaque, max), [r, g, b, a]| {
            (opaque && a == 1.0, max.max(r).max(g).max(b))
        });
    let mut losses = Vec::new();
    if depth < 32 && max > 1.0 {
        losses.push("Samples above linear white will clip to SDR white");
    }
    let changes_integer_encoding = state.exposure != 0.0 || state.color.transfer != Transfer::Srgb;
    if depth == 16 && (state.input_depth == 32 || changes_integer_encoding) {
        losses.push("Linear samples will quantize to 16-bit sRGB precision");
    }
    if depth == 32 && max > MAX_LINEAR {
        return Err(
            "high-depth output exceeds the supported linear sample range; lower exposure".into(),
        );
    }
    if depth == 8 && (state.input_depth > 8 || changes_integer_encoding) {
        losses.push("Samples will quantize to 8-bit precision");
    }
    if options.format == DepthFormat::Jpeg {
        losses.push("JPEG uses lossy compression");
    }
    if options.format == DepthFormat::Hdr {
        losses.push("Radiance RGBE uses three 8-bit mantissas and one shared exponent");
    }
    if !opaque && matches!(options.format, DepthFormat::Jpeg | DepthFormat::Hdr) {
        losses.push("Transparency will composite over white");
    }
    Ok(json!({
        "format":options.format,"width":state.crop[2],"height":state.crop[3],
        "sample_depth":options.format.sample_depth(depth),
        "source_depth":state.input_depth,
        "encoding":options.format.encoding(depth),
        "color":if depth==32 {"linear-srgb"}else{"srgb"},
        "peak_linear":max,"losses":losses,"requires_allow_loss":!losses.is_empty(),
    }))
}
