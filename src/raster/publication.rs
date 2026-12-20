use super::{
    Document, Image, Raster, decode_rgba, digest, encode_image, jpeg, normalized_png_checked,
};

use crate::groups::Matrix;

const MAX_SOURCE_PIXELS: u64 = 4_000_000;

pub(crate) fn prepare_publication_artwork(
    bytes: &[u8],
    aspect: f64,
    turns: u8,
    pixels: &mut u64,
) -> Result<Image, String> {
    let image = normalize_publication_artwork(bytes, pixels)?;
    fit_publication_artwork(&image, aspect, turns)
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
) -> Result<Image, String> {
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

fn raster(image: &Image) -> Raster {
    Raster {
        asset: digest(&image.png),
        width: image.width,
        height: image.height,
        original: None,
        mask: None,
        sequence: None,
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
            || existing.sequence.is_some()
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
