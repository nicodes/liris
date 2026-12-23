//! Decodes the pictures inside a glTF file.
//!
//! glTF fixes the meaning of the channels, so color profiles and orientation
//! tags in a picture do not apply.
use std::{collections::HashMap, io::Cursor, sync::Arc};

use super::read::{Root, TextureInfo, label};
use crate::sculpt::{SCULPT_TEXTURE_MAX_DIMENSION, SCULPT_TEXTURE_MAX_PIXELS};

pub(super) struct Pixels {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rgba: Vec<u8>,
}

/// Decodes each picture once, also if several materials use it.
#[derive(Default)]
pub(super) struct Images {
    decoded: HashMap<usize, Arc<Pixels>>,
    pixels: u64,
}

impl Images {
    pub(super) fn get(
        &mut self,
        root: &Root,
        binary: &[u8],
        texture: &TextureInfo,
        use_of: &str,
    ) -> Result<Arc<Pixels>, String> {
        let entry = root
            .textures
            .get(texture.index)
            .ok_or_else(|| format!("{use_of}: textures[{}] does not exist", texture.index))?;
        let index = entry.source.ok_or_else(|| {
            format!("{use_of}: textures[{}] has no PNG or JPEG picture. Export the model again with PNG or JPEG textures.", texture.index)
        })?;
        if let Some(pixels) = self.decoded.get(&index) {
            return Ok(Arc::clone(pixels));
        }
        let image = root
            .images
            .get(index)
            .ok_or_else(|| format!("{use_of}: images[{index}] does not exist"))?;
        let problem = |reason: String| {
            format!(
                "{use_of}: {}: {reason}",
                label("images", index, image.name.as_deref())
            )
        };
        let view = image.buffer_view.ok_or_else(|| {
            problem("the picture is in another file. Export the model again with all data embedded in one .glb.".into())
        })?;
        let bytes = root
            .buffer_views
            .get(view)
            .ok_or_else(|| problem("its bufferView does not exist".into()))?
            .range(binary)
            .map_err(problem)?;
        let left = SCULPT_TEXTURE_MAX_PIXELS - self.pixels;
        let pixels = Arc::new(decode(bytes, left).map_err(problem)?);
        self.pixels += u64::from(pixels.width) * u64::from(pixels.height);
        self.decoded.insert(index, Arc::clone(&pixels));
        Ok(pixels)
    }
}

fn check_size(width: u32, height: u32, left: u64) -> Result<(), String> {
    let limit = SCULPT_TEXTURE_MAX_DIMENSION;
    if !(1..=limit).contains(&width) || !(1..=limit).contains(&height) {
        return Err(format!(
            "the texture is {width} × {height} pixels and Sculpt reads at most {limit} × {limit}. Export the model with smaller textures."
        ));
    }
    if u64::from(width) * u64::from(height) > left {
        return Err(format!(
            "the textures of the model have more than {SCULPT_TEXTURE_MAX_PIXELS} pixels together. Export the model with smaller textures."
        ));
    }
    Ok(())
}

fn decode(bytes: &[u8], left: u64) -> Result<Pixels, String> {
    if bytes.starts_with(b"\x89PNG") {
        decode_png(bytes, left)
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        let mut reader = image::ImageReader::new(Cursor::new(bytes));
        reader.set_format(image::ImageFormat::Jpeg);
        let (width, height) = reader
            .into_dimensions()
            .map_err(|error| format!("the JPEG cannot be read: {error}"))?;
        check_size(width, height, left)?;
        let rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
            .map_err(|error| format!("the JPEG cannot be read: {error}"))?
            .into_rgba8()
            .into_raw();
        Ok(Pixels {
            width,
            height,
            rgba,
        })
    } else {
        Err(
            "the picture is not a PNG or a JPEG. Export the model again with PNG or JPEG textures."
                .into(),
        )
    }
}

fn decode_png(bytes: &[u8], left: u64) -> Result<Pixels, String> {
    let failed = |error: png::DecodingError| format!("the PNG cannot be read: {error}");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let info = decoder.read_header_info().map_err(failed)?;
    let (width, height) = (info.width, info.height);
    check_size(width, height, left)?;
    let mut reader = decoder.read_info().map_err(failed)?;
    let mut data = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("the PNG is too large to decode")?
    ];
    let frame = reader.next_frame(&mut data).map_err(failed)?;
    data.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::Grayscale => data
            .into_iter()
            .flat_map(|gray| [gray, gray, gray, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        png::ColorType::Indexed => return Err("the PNG palette cannot be read".into()),
    };
    Ok(Pixels {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == png::ColorType::Indexed {
            encoder.set_palette(vec![1, 2, 3, 200, 100, 50]);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        bytes
    }

    #[test]
    fn decodes_every_png_layout_that_exporters_write() {
        use png::{BitDepth::*, ColorType::*};
        for (color, depth, data, expected) in [
            (
                Rgb,
                Eight,
                vec![1, 2, 3, 4, 5, 6],
                [1, 2, 3, 255, 4, 5, 6, 255],
            ),
            (
                Grayscale,
                Eight,
                vec![9, 70],
                [9, 9, 9, 255, 70, 70, 70, 255],
            ),
            (
                GrayscaleAlpha,
                Eight,
                vec![9, 0, 70, 8],
                [9, 9, 9, 0, 70, 70, 70, 8],
            ),
            (
                Indexed,
                Eight,
                vec![1, 0],
                [200, 100, 50, 255, 1, 2, 3, 255],
            ),
            (
                Grayscale,
                Sixteen,
                vec![9, 0, 70, 0],
                [9, 9, 9, 255, 70, 70, 70, 255],
            ),
        ] {
            assert_eq!(decode(&png(color, depth, &data), 2).unwrap().rgba, expected);
        }
        assert!(decode(b"GIF89a", 2).err().unwrap().contains("not a PNG"));
    }
}
