use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{
    Document,
    raster::{decode_rgba, encode_image},
};

use super::{
    PhotoExportFormat,
    development::{encode_photo_jpeg, photo_export_quality},
};

pub const PHOTO_COLLECTION_MAX_PHOTOS: usize = 32;
pub const PHOTO_COLLECTION_MAX_EDGE: u32 = 8192;
pub const PHOTO_COLLECTION_MAX_SOURCE_PIXELS: u64 = 36_000_000;
pub const PHOTO_COLLECTION_MAX_OUTPUT_PIXELS: u64 = 12_000_000;
pub const PHOTO_COLLECTION_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Settings for one numbered export of saved, developed catalog photos.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoCollectionSpec {
    pub ids: Vec<String>,
    pub prefix: String,
    pub start: u32,
    pub padding: u8,
    pub max_edge: u32,
    pub format: PhotoExportFormat,
    #[serde(default)]
    pub quality: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoCollectionStatus {
    Ready,
    Exists,
    Skipped,
    Written,
}

#[derive(Debug, Serialize)]
pub struct PhotoCollectionRow {
    pub id: String,
    pub name: String,
    pub filename: String,
    pub source: [u32; 2],
    pub output: [u32; 2],
    pub status: PhotoCollectionStatus,
}

/// Revision-pinned dimensions, destination names and collision decisions for the whole batch.
#[derive(Debug, Serialize)]
pub struct PhotoCollectionReview {
    pub revision: u64,
    pub entries: Vec<PhotoCollectionRow>,
    pub can_export: bool,
}

impl PhotoCollectionSpec {
    fn validate(&self) -> Result<u8, String> {
        if !(1..=PHOTO_COLLECTION_MAX_PHOTOS).contains(&self.ids.len()) {
            return Err(format!(
                "Choose 1–{PHOTO_COLLECTION_MAX_PHOTOS} ordered catalog photos"
            ));
        }
        if self.ids.iter().collect::<HashSet<_>>().len() != self.ids.len() {
            return Err("Choose each catalog photo only once".into());
        }
        if self.start > 999_999 - (self.ids.len() - 1) as u32 {
            return Err("Keep sequence numbers within 0–999999".into());
        }
        validate_export_defaults(
            &self.prefix,
            self.start,
            self.padding,
            self.max_edge,
            self.format,
            self.quality,
        )
    }
}

pub(super) fn validate_export_defaults(
    prefix: &str,
    start: u32,
    padding: u8,
    max_edge: u32,
    format: PhotoExportFormat,
    quality: Option<u8>,
) -> Result<u8, String> {
    if prefix.is_empty()
        || prefix.len() > 64
        || !prefix.as_bytes()[0].is_ascii_alphanumeric()
        || !prefix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("Use a 1–64 character filename prefix starting with a letter or digit. Letters, digits, hyphens and underscores are supported.".into());
    }
    if !(1..=6).contains(&padding) || start > 999_999 {
        return Err(
            "Choose 1–6 digits of minimum padding and a starting number within 0–999999".into(),
        );
    }
    if !(1..=PHOTO_COLLECTION_MAX_EDGE).contains(&max_edge) {
        return Err(format!(
            "Choose a maximum side from 1 to {PHOTO_COLLECTION_MAX_EDGE} pixels"
        ));
    }
    photo_export_quality(format, quality)
}

impl Document {
    /// Resolves committed catalog pixels and determines dimensions without rendering.
    pub(crate) fn plan_photo_collection(
        &self,
        spec: &PhotoCollectionSpec,
    ) -> Result<Vec<PhotoCollectionRow>, String> {
        spec.validate()?;
        let extension = match spec.format {
            PhotoExportFormat::Png => "png",
            PhotoExportFormat::Jpeg => "jpg",
        };
        let mut source_pixels = 0;
        let mut output_pixels = 0;
        let mut entries = Vec::with_capacity(spec.ids.len());
        for (offset, id) in spec.ids.iter().enumerate() {
            let photo = &self.photo_library.photos[self.photo_library.photo_index(id)?];
            let image = self
                .assets
                .image(&photo.asset)
                .ok_or_else(|| format!("Catalog photo {id:?} has no saved developed pixels"))?;
            if photo.width == 0
                || photo.height == 0
                || (image.width, image.height) != (photo.width, photo.height)
            {
                return Err(format!(
                    "Catalog photo {id:?} has inconsistent saved dimensions or orientation"
                ));
            }
            let source = [image.width, image.height];
            let output = fit(source, spec.max_edge);
            source_pixels += u64::from(source[0]) * u64::from(source[1]);
            output_pixels += u64::from(output[0]) * u64::from(output[1]);
            if source_pixels > PHOTO_COLLECTION_MAX_SOURCE_PIXELS
                || output_pixels > PHOTO_COLLECTION_MAX_OUTPUT_PIXELS
            {
                return Err("The collection exceeds its source or output pixel budget. Choose fewer photos or a smaller maximum side.".into());
            }
            let number = format!(
                "{:0width$}",
                spec.start + offset as u32,
                width = usize::from(spec.padding)
            );
            entries.push(PhotoCollectionRow {
                id: id.clone(),
                name: photo.name.clone(),
                filename: format!("{}-{number}.{extension}", spec.prefix),
                source,
                output,
                status: PhotoCollectionStatus::Ready,
            });
        }
        Ok(entries)
    }

    pub(crate) fn render_photo_collection_row(
        &self,
        spec: &PhotoCollectionSpec,
        row: &PhotoCollectionRow,
    ) -> Result<Vec<u8>, String> {
        if row.source == row.output {
            return self.export_photo(&row.id, spec.format, spec.quality);
        }
        let photo = &self.photo_library.photos[self.photo_library.photo_index(&row.id)?];
        let image = self
            .assets
            .image(&photo.asset)
            .ok_or("Missing developed catalog pixels")?;
        let (width, height, pixels) = decode_rgba(&image.png, true)?;
        if [width, height] != row.source {
            return Err(format!(
                "Catalog photo {:?} has inconsistent saved dimensions",
                row.id
            ));
        }
        let pixels = shrink_rgba(&pixels, row.source, row.output);
        let [width, height] = row.output;
        match spec.format {
            PhotoExportFormat::Png => Ok(encode_image(width, height, pixels)?.png.as_ref().clone()),
            PhotoExportFormat::Jpeg => encode_photo_jpeg(
                width,
                height,
                pixels,
                photo_export_quality(spec.format, spec.quality)?,
            ),
        }
    }
}

fn fit(source: [u32; 2], max_edge: u32) -> [u32; 2] {
    let longest = u64::from(source[0].max(source[1]));
    if longest <= u64::from(max_edge) {
        return source;
    }
    source
        .map(|side| ((u64::from(side) * u64::from(max_edge) + longest / 2) / longest).max(1) as u32)
}

// Exact area weights on the shared integer coordinate grid. Premultiply for
// averaging so fully transparent colors cannot fringe the visible result.
fn shrink_rgba(pixels: &[u8], source: [u32; 2], output: [u32; 2]) -> Vec<u8> {
    let [sw, sh] = source.map(u64::from);
    let [dw, dh] = output.map(u64::from);
    let area = sw * sh;
    let mut resized = Vec::with_capacity((4 * dw * dh) as usize);
    for y in 0..dh {
        let (top, bottom) = (y * sh, (y + 1) * sh);
        for x in 0..dw {
            let (left, right) = (x * sw, (x + 1) * sw);
            let mut alpha = 0;
            let mut premultiplied = [0_u64; 3];
            for sy in top / dh..bottom.div_ceil(dh) {
                let wy = bottom.min((sy + 1) * dh) - top.max(sy * dh);
                for sx in left / dw..right.div_ceil(dw) {
                    let wx = right.min((sx + 1) * dw) - left.max(sx * dw);
                    let pixel = &pixels[(4 * (sy * sw + sx)) as usize..][..4];
                    let weighted_alpha = u64::from(pixel[3]) * wx * wy;
                    alpha += weighted_alpha;
                    for (sum, &channel) in premultiplied.iter_mut().zip(pixel) {
                        *sum += u64::from(channel) * weighted_alpha;
                    }
                }
            }
            let opacity = ((alpha + area / 2) / area) as u8;
            let rgb = if opacity == 0 {
                [0; 3]
            } else {
                premultiplied.map(|value| ((value + alpha / 2) / alpha) as u8)
            };
            resized.extend(rgb);
            resized.push(opacity);
        }
    }
    resized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_fit_and_alpha_aware_area_average() {
        assert_eq!(fit([72, 48], 36), [36, 24]);
        assert_eq!(fit([48, 72], 36), [24, 36]);
        assert_eq!(fit([1, 8000], 2), [1, 2]);
        assert_eq!(fit([20, 30], 100), [20, 30]);
        assert_eq!(
            shrink_rgba(&[255, 0, 0, 255, 0, 0, 255, 0], [2, 1], [1, 1]),
            [255, 0, 0, 128]
        );
        assert_eq!(
            shrink_rgba(&[12, 4, 3, 0, 44, 3, 2, 0], [2, 1], [1, 1]),
            [0, 0, 0, 0]
        );
    }
}
