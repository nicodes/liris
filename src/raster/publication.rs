use super::{
    Document, Image, Raster, decode_rgba, digest, encode_image, jpeg, normalized_png_checked,
};

use crate::groups::Matrix;
use serde::{Deserialize, Serialize};

use super::resample::bilinear_sample;

mod native_clip;
pub(crate) use native_clip::{NativeImageClip, NativeImagePathPoint};

const MAX_SOURCE_PIXELS: u64 = 4_000_000;

/// Verified IDML image viewport after applying the image's supported orientation.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedImageCrop {
    /// Intrinsic width divided by height, before any IDML scaling or rotation.
    pub source_aspect: f64,
    /// Left, top, right, bottom fractions of the oriented image.
    pub normalized_rect: [f64; 4],
}

impl ImportedImageCrop {
    pub(crate) fn valid(self) -> bool {
        let [left, top, right, bottom] = self.normalized_rect;
        (1.0 / 16384.0..=16384.0).contains(&self.source_aspect)
            && self
                .normalized_rect
                .into_iter()
                .all(|value| (0.0..=1.0).contains(&value))
            && left < right
            && top < bottom
    }
}

/// Rectangular frame in native image coordinates, including transparent margins.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeImageViewport {
    pub(crate) source: [u32; 2],
    pub(crate) rect: [f64; 4],
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum NativeImageGeometry {
    Verified {
        viewport: NativeImageViewport,
    },
    VerifiedClipping {
        viewport: NativeImageViewport,
        clip: NativeImageClip,
    },
    UnsupportedClipping,
}

impl NativeImageGeometry {
    pub(crate) fn viewport(&self) -> Option<NativeImageViewport> {
        match self {
            Self::Verified { viewport } | Self::VerifiedClipping { viewport, .. } => {
                Some(*viewport)
            }
            Self::UnsupportedClipping => None,
        }
    }

    pub(crate) fn clip(&self) -> Option<&NativeImageClip> {
        match self {
            Self::VerifiedClipping { clip, .. } => Some(clip),
            _ => None,
        }
    }

    pub(crate) fn valid(&self) -> bool {
        self.viewport().is_none_or(NativeImageViewport::valid)
            && self.clip().is_none_or(NativeImageClip::valid)
    }
}

impl NativeImageViewport {
    pub(crate) fn matches_aspect(self, width: u32, height: u32) -> bool {
        let aspect = f64::from(self.source[0]) / f64::from(self.source[1]);
        width != 0
            && height != 0
            && (f64::from(width) / f64::from(height) / aspect - 1.0).abs() <= 0.001
    }

    pub(crate) fn valid(self) -> bool {
        let [left, top, right, bottom] = self.rect;
        self.source.into_iter().all(|n| (1..=65_535).contains(&n))
            && self.rect.into_iter().all(|n| (-1.0..=2.0).contains(&n))
            && left.max(0.0) < right.min(1.0)
            && top.max(0.0) < bottom.min(1.0)
            && (0.000_001..=2.0).contains(&(right - left))
            && (0.000_001..=2.0).contains(&(bottom - top))
    }
}

/// Normalize verified TIFF proxies, allowing a single rounded row of drift.
pub(crate) fn normalize_cached_tiff_placement(
    bytes: &[u8],
    width: u32,
    height: u32,
    viewport: NativeImageViewport,
) -> Result<Vec<u8>, String> {
    let target_height = proxy_height(width, height, viewport)
        .ok_or("Cached TIFF does not match the verified native image aspect ratio")?;
    let rgba = super::depth::decode_cached_tiff_rgba(bytes, width, height)?;
    encode_cache_rows(rgba, width, height, target_height)
}

pub(crate) fn normalize_cached_clipped_jpeg(
    bytes: &[u8],
    width: u32,
    height: u32,
    viewport: NativeImageViewport,
) -> Result<Vec<u8>, String> {
    let target_height = proxy_height(width, height, viewport)
        .ok_or("Cached JPEG does not match the verified native image aspect ratio")?;
    let png = super::normalize_cached_jpeg_placement(bytes, (width, height))?;
    if height == target_height {
        return Ok(png);
    }
    let (_, _, rgba) = decode_rgba(&png, true)?;
    encode_cache_rows(rgba, width, height, target_height)
}

fn proxy_height(width: u32, height: u32, viewport: NativeImageViewport) -> Option<u32> {
    if viewport.matches_aspect(width, height) {
        return Some(height);
    }
    let expected = f64::from(width) * f64::from(viewport.source[1]) / f64::from(viewport.source[0]);
    let difference = (expected - f64::from(height)).abs();
    let rounded = expected.round() as u32;
    (difference <= 1.0 && difference <= expected * 0.005 && viewport.matches_aspect(width, rounded))
        .then_some(rounded)
}

fn encode_cache_rows(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    target_height: u32,
) -> Result<Vec<u8>, String> {
    let rgba = if target_height == height {
        rgba
    } else {
        let sample = |column: i32, row: i32| {
            let column = column.min(width as i32 - 1) as usize;
            let row = row.clamp(0, height as i32 - 1) as usize;
            let offset = (row * width as usize + column) * 4;
            rgba[offset..offset + 4]
                .try_into()
                .expect("RGBA image sample")
        };
        let mut resized = Vec::with_capacity((width * target_height) as usize * 4);
        for row in 0..target_height {
            let y = (f64::from(row) + 0.5) * f64::from(height) / f64::from(target_height) - 0.5;
            for column in 0..width {
                resized.extend_from_slice(&bilinear_sample(f64::from(column), y, &sample));
            }
        }
        resized
    };
    Ok(std::sync::Arc::unwrap_or_clone(
        encode_image(width, target_height, rgba)?.png,
    ))
}

pub(crate) fn fit_native_publication_artwork(
    image: &Image,
    viewport: NativeImageViewport,
    clip: Option<&NativeImageClip>,
    pixels: &mut u64,
) -> Result<Image, String> {
    if !viewport.valid() {
        return Err("Invalid verified native image viewport".into());
    }
    let width = f64::from(image.width);
    let height = f64::from(image.height);
    if !viewport.matches_aspect(image.width, image.height) {
        return Err("Replacement does not match the verified native image aspect ratio".into());
    }
    if clip.is_none() && viewport.rect == [0.0, 0.0, 1.0, 1.0] {
        return Ok(image.clone());
    }
    let [left, top, right, bottom] = viewport.rect;
    let region_width = (right - left) * width;
    let region_height = (bottom - top) * height;
    let columns = region_width.round().max(1.0) as u32;
    let rows = region_height.round().max(1.0) as u32;
    let count = u64::from(columns) * u64::from(rows);
    if count > MAX_SOURCE_PIXELS
        || pixels.saturating_add(count) > super::MAX_RASTER_EDIT_PIXELS
        || columns > super::PNG_MAX_DIMENSION
        || rows > super::PNG_MAX_DIMENSION
    {
        return Err("Native artwork crop with padding exceeds the pixel limit".into());
    }
    *pixels += count;
    let mask = clip
        .map(|clip| clip.coverage(viewport, columns, rows))
        .transpose()?;
    let (_, _, source) = decode_rgba(&image.png, true)?;
    let last_x = image.width as i32 - 1;
    let last_y = image.height as i32 - 1;
    let sample = |column: i32, row: i32| {
        let column = column.clamp(0, last_x) as usize;
        let row = row.clamp(0, last_y) as usize;
        let offset = (row * image.width as usize + column) * 4;
        source[offset..offset + 4]
            .try_into()
            .expect("RGBA image sample")
    };
    let mut output = Vec::with_capacity(count as usize * 4);
    for row in 0..rows {
        let y = top * height + (f64::from(row) + 0.5) * region_height / f64::from(rows);
        for column in 0..columns {
            let x = left * width + (f64::from(column) + 0.5) * region_width / f64::from(columns);
            let mut pixel = if (0.0..width).contains(&x) && (0.0..height).contains(&y) {
                bilinear_sample(x - 0.5, y - 0.5, &sample)
            } else {
                [0; 4]
            };
            if let Some(mask) = &mask {
                let coverage = mask.data()[(row * columns + column) as usize];
                pixel[3] = ((u16::from(pixel[3]) * u16::from(coverage) + 127) / 255) as u8;
                if pixel[3] == 0 {
                    pixel = [0; 4];
                }
            }
            output.extend_from_slice(&pixel);
        }
    }
    encode_image(columns, rows, output)
}

pub(crate) fn normalize_publication_artwork(
    bytes: &[u8],
    pixels: &mut u64,
) -> Result<Image, String> {
    let mut check = |width: u32, height: u32| {
        let count = u64::from(width) * u64::from(height);
        if count > MAX_SOURCE_PIXELS || pixels.saturating_add(count) > super::MAX_RASTER_EDIT_PIXELS
        {
            return Err(
                "Replacement artwork exceeds the pixel limit (4 megapixels per source)".into(),
            );
        }
        *pixels += count;
        Ok(())
    };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        normalized_png_checked(bytes, check)
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        jpeg::normalized_jpeg_checked(bytes, |w, h, scan_pixels| {
            if scan_pixels > jpeg::MAX_SCAN_PIXELS {
                return Err("Replacement JPEG exceeds the scan work limit".into());
            }
            check(w, h)
        })
    } else {
        Err("Replacement artwork must be a PNG or JPEG image".into())
    }
}

pub(crate) fn fit_publication_artwork(
    image: &Image,
    aspect: f64,
    turns: u8,
    crop: Option<ImportedImageCrop>,
) -> Result<Image, String> {
    if let Some(crop) = crop {
        return fit_imported_crop(image, turns, crop);
    }
    let (source_width, source_height) = (image.width, image.height);
    let (width, height) = if turns.is_multiple_of(2) {
        (source_width, source_height)
    } else {
        (source_height, source_width)
    };
    let cropped_width = (f64::from(height) * aspect)
        .round()
        .clamp(1.0, f64::from(width)) as u32;
    let cropped_height = (f64::from(width) / aspect)
        .round()
        .clamp(1.0, f64::from(height)) as u32;
    if turns == 0 && (width, height) == (cropped_width, cropped_height) {
        return Ok(image.clone());
    }
    let (_, _, decoded) = decode_rgba(&image.png, true)?;
    let x = (width - cropped_width) / 2;
    let y = (height - cropped_height) / 2;
    let mut crop = Vec::with_capacity(cropped_width as usize * cropped_height as usize * 4);
    if turns == 0 {
        let columns = x as usize * 4..(x + cropped_width) as usize * 4;
        for row in decoded
            .chunks_exact(width as usize * 4)
            .skip(y as usize)
            .take(cropped_height as usize)
        {
            crop.extend_from_slice(&row[columns.clone()]);
        }
    } else {
        for row in y..y + cropped_height {
            for col in x..x + cropped_width {
                let (source_x, source_y) = match turns {
                    1 => (row, source_height - 1 - col),
                    2 => (source_width - 1 - col, source_height - 1 - row),
                    3 => (source_width - 1 - row, col),
                    _ => return Err("Invalid recovered image orientation".into()),
                };
                let start = (source_y as usize * source_width as usize + source_x as usize) * 4;
                crop.extend_from_slice(&decoded[start..start + 4]);
            }
        }
    }
    encode_image(cropped_width, cropped_height, crop)
}

fn fit_imported_crop(image: &Image, turns: u8, crop: ImportedImageCrop) -> Result<Image, String> {
    if !crop.valid() || turns > 3 {
        return Err("Invalid saved IDML image crop".into());
    }
    let width = f64::from(image.width);
    let height = f64::from(image.height);
    // Tolerate subpixel point precision in the source descriptor, not a
    // meaningfully different replacement image shape.
    if (width / height / crop.source_aspect - 1.0).abs() > 0.001 {
        return Err("Replacement does not match the verified IDML image aspect ratio. Choose the original image shape to preserve the crop.".into());
    }
    if turns == 0 && crop.normalized_rect == [0.0, 0.0, 1.0, 1.0] {
        return Ok(image.clone());
    }
    let (oriented_width, oriented_height) = if turns.is_multiple_of(2) {
        (width, height)
    } else {
        (height, width)
    };
    let [left, top, right, bottom] = crop.normalized_rect;
    let region_width = (right - left) * oriented_width;
    let region_height = (bottom - top) * oriented_height;
    let columns = region_width.round().clamp(1.0, oriented_width) as u32;
    let rows = region_height.round().clamp(1.0, oriented_height) as u32;
    let (_, _, source) = decode_rgba(&image.png, true)?;
    let max_col = oriented_width as i32 - 1;
    let max_row = oriented_height as i32 - 1;
    let sample = |col: i32, row: i32| {
        let (col, row) = (col.clamp(0, max_col) as u32, row.clamp(0, max_row) as u32);
        let (x, y) = match turns {
            0 => (col, row),
            1 => (row, image.height - 1 - col),
            2 => (image.width - 1 - col, image.height - 1 - row),
            3 => (image.width - 1 - row, col),
            _ => unreachable!("validated crop orientation"),
        };
        let offset = (y as usize * image.width as usize + x as usize) * 4;
        source[offset..offset + 4]
            .try_into()
            .expect("RGBA image sample")
    };
    let mut pixels = Vec::with_capacity(columns as usize * rows as usize * 4);
    for row in 0..rows {
        let y =
            top * oriented_height + (f64::from(row) + 0.5) * region_height / f64::from(rows) - 0.5;
        for column in 0..columns {
            let x = left * oriented_width
                + (f64::from(column) + 0.5) * region_width / f64::from(columns)
                - 0.5;
            pixels.extend_from_slice(&bilinear_sample(x, y, &sample));
        }
    }
    encode_image(columns, rows, pixels)
}

fn raster(image: &Image) -> Raster {
    Raster {
        asset: digest(&image.png),
        width: image.width,
        height: image.height,
        original: None,
        mask: None,
        sequence: None,
        footage: None,
        sampled_frame: None,
        smart: None,
    }
}

impl Document {
    pub(crate) fn append_publication_raster(
        &mut self,
        id: String,
        name: String,
        [x, y, width, height]: [f64; 4],
        transform: Option<Matrix>,
        image: Image,
    ) -> Result<(), String> {
        let raster = raster(&image);
        let key = raster.asset.clone();
        let mut layer = raster.into_layer(id, x, y);
        layer.name = crate::presentation::parse_name(&name)?;
        layer.width = width;
        layer.height = height;
        layer.transform = transform;
        self.append(layer)?;
        self.assets.insert(key, image);
        Ok(())
    }

    pub(crate) fn replace_publication_raster(
        &mut self,
        id: &str,
        image: Image,
    ) -> Result<(), String> {
        let index = self.layer_index(id)?;
        let layer = &mut self.layers[index];
        let existing = layer
            .raster
            .as_ref()
            .ok_or("Resolved artwork is no longer a raster")?;
        if existing.mask.is_some()
            || existing.original.is_some()
            || existing.smart.is_some()
            || existing.is_timed()
        {
            return Err(
                "Resolve artwork in an unpainted raster without a mask, sequence or smart source"
                    .into(),
            );
        }
        let previous = existing.asset.clone();
        let replacement = raster(&image);
        self.assets.insert(replacement.asset.clone(), image);
        layer.raster = Some(replacement);
        self.prune_raster_asset(&previous);
        Ok(())
    }
}

#[cfg(test)]
mod native_crop_tests {
    use super::*;

    #[test]
    fn tiff_proxy_cannot_round_an_incompatible_geometry() {
        let viewport = NativeImageViewport {
            source: [5898, 1517],
            rect: [0.0, 0.0, 1.0, 1.0],
        };
        assert!(
            normalize_cached_tiff_placement(&[], 1062, 270, viewport)
                .unwrap_err()
                .contains("aspect ratio")
        );
        assert!(
            normalize_cached_tiff_placement(&[], 1062, 274, viewport)
                .unwrap_err()
                .contains("classic TIFF")
        );
        let tiny = NativeImageViewport {
            source: [1062, 25],
            rect: viewport.rect,
        };
        assert!(
            normalize_cached_tiff_placement(&[], 100, 3, tiny)
                .unwrap_err()
                .contains("aspect ratio")
        );
    }

    #[test]
    fn padded_native_crop_keeps_paint_and_exact_transparent_margins() {
        let pixels = [255, 0, 0, 255, 0, 0, 255, 255].repeat(2);
        let image = encode_image(2, 2, pixels).unwrap();
        let viewport = NativeImageViewport {
            source: [8, 8],
            rect: [-0.5, 0.0, 1.0, 1.5],
        };
        let fitted = fit_native_publication_artwork(&image, viewport, None, &mut 0).unwrap();
        let (width, height, pixels) = decode_rgba(&fitted.png, true).unwrap();
        assert_eq!((width, height), (3, 3));
        assert_eq!(&pixels[..12], &[0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 255, 255]);
        assert_eq!(&pixels[24..], &[0; 12]);
        assert!(
            fit_native_publication_artwork(
                &image,
                NativeImageViewport {
                    source: [4, 8],
                    ..viewport
                },
                None,
                &mut 0
            )
            .unwrap_err()
            .contains("aspect ratio")
        );
        let mut exhausted = super::super::MAX_RASTER_EDIT_PIXELS;
        assert!(
            fit_native_publication_artwork(&image, viewport, None, &mut exhausted)
                .unwrap_err()
                .contains("pixel limit")
        );
    }

    #[test]
    fn native_crop_antialiases_curves_and_preserves_even_odd_holes_and_source_alpha() {
        let node = |anchor| NativeImagePathPoint {
            anchor,
            handles: None,
        };
        let clipped = NativeImageClip {
            contours: vec![
                vec![
                    NativeImagePathPoint {
                        anchor: [0.5, 0.0625],
                        handles: Some([[0.25, 0.0625], [0.75, 0.0625]]),
                    },
                    node([0.9375, 0.5]),
                    node([0.5, 0.9375]),
                    node([0.0625, 0.5]),
                ],
                vec![
                    node([0.375, 0.375]),
                    node([0.625, 0.375]),
                    node([0.625, 0.625]),
                    node([0.375, 0.625]),
                ],
            ],
        };
        let image = encode_image(64, 64, [219, 93, 27, 180].repeat(64 * 64)).unwrap();
        let viewport = NativeImageViewport {
            source: [64, 64],
            rect: [0., 0., 1., 1.],
        };
        let fitted =
            fit_native_publication_artwork(&image, viewport, Some(&clipped), &mut 0).unwrap();
        let (width, height, rgba) = decode_rgba(&fitted.png, true).unwrap();
        assert_eq!((width, height), (64, 64));
        let sample = |x: usize, y: usize| &rgba[(y * 64 + x) * 4..][..4];
        assert_eq!(sample(5, 5), [0; 4]);
        assert_eq!(sample(32, 32), [0; 4]);
        assert_eq!(sample(32, 15), [219, 93, 27, 180]);
        assert!(
            rgba.chunks_exact(4)
                .any(|pixel| (1..180).contains(&pixel[3]))
        );
    }
}
