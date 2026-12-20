use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;

use super::{Background, Document, Mask, charge, encode_image, layer_index, pack, pixel_count};
use crate::raster::{PNG_IMPORT_MAX_BYTES, check_chunks, digest};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportTextureMask {
    material: String,
    tile: u32,
    layer: String,
    image_data: String,
    #[serde(default)]
    replace: bool,
}

impl Document {
    pub(crate) fn import_texture_mask(
        &mut self,
        args: ImportTextureMask,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(&args.material, args.tile)?;
        let sculpt = self.sculpt.as_ref().expect("texture slot");
        let texture = &sculpt.textures[index];
        let (width, height) = (texture.width, texture.height);
        let mut stack = texture.stack();
        let layer = layer_index(&stack, &args.layer)?;
        let occupied = stack[layer].mask.is_some();
        if occupied && !args.replace {
            return Err(
                "The selected layer already has a mask; explicitly allow replacement".into(),
            );
        }
        sculpt.check_stack_pixels(
            index,
            super::super::stack_assets(&stack) + usize::from(!occupied),
        )?;
        charge(work, pixel_count(width, height))?;
        if args.image_data.len() > PNG_IMPORT_MAX_BYTES.div_ceil(3) * 4 {
            return Err("Mask PNG exceeds the 16 MiB asset byte limit".into());
        }
        let bytes = STANDARD
            .decode(args.image_data)
            .map_err(|_| "Invalid base64 mask PNG")?;
        let pixels = decode(&bytes, width, height)?;
        let image = encode_image(width, height, pixels)?;
        let asset = digest(&image.png);
        self.assets.insert(asset.clone(), image);
        match &mut stack[layer].mask {
            Some(mask) => mask.asset = asset,
            slot => {
                *slot = Some(Mask {
                    asset,
                    background: Background::Black,
                    enabled: true,
                })
            }
        }
        self.publish_stack(index, stack, work)
    }
}

fn decode(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    check_chunks(bytes, false)?;
    let error = |e| format!("Invalid mask PNG: {e}");
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: PNG_IMPORT_MAX_BYTES,
        },
    );
    decoder.set_ignore_text_chunk(true);
    let header = decoder.read_header_info().map_err(error)?;
    if (header.width, header.height) != (width, height) {
        return Err(format!(
            "Mask PNG dimensions must match the selected tile ({width} × {height})"
        ));
    }
    if header.color_type != png::ColorType::Grayscale
        || !matches!(
            header.bit_depth,
            png::BitDepth::Eight | png::BitDepth::Sixteen
        )
    {
        return Err("Mask import requires 8-bit or 16-bit grayscale PNG without alpha".into());
    }
    let mut reader = decoder.read_info().map_err(error)?;
    if reader.info().trns.is_some() {
        return Err("Mask PNG cannot contain transparency".into());
    }
    let mut samples = vec![0; reader.output_buffer_size().ok_or("Oversized mask PNG")?];
    let frame = reader.next_frame(&mut samples).map_err(error)?;
    reader.finish().map_err(error)?;
    let mut pixels = vec![0; pixel_count(width, height) as usize * 4];
    let stride = if frame.bit_depth == png::BitDepth::Eight {
        1
    } else {
        2
    };
    for (pixel, sample) in pixels.chunks_exact_mut(4).zip(samples.chunks_exact(stride)) {
        let value = match *sample {
            [gray] => u16::from(gray) * 257,
            [high, low] => u16::from_be_bytes([high, low]),
            _ => unreachable!("validated sample width"),
        };
        pack(pixel, value, u16::MAX);
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{EditBatch, ProjectEdit, ProjectFile};

    fn png(color: png::ColorType, depth: png::BitDepth, pixels: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, 2, 2);
        encoder.set_color(color);
        encoder.set_depth(depth);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(pixels)
            .unwrap();
        data
    }

    #[test]
    fn bitmap_decodes_unscaled_grayscale_rows_and_rejects_invalid_inputs() {
        let gray8 = [255, 128, 1, 0];
        let gray16 = [0, 1, 1, 2, 0xfe, 0xdc, 255, 255];
        let eight = png(png::ColorType::Grayscale, png::BitDepth::Eight, &gray8);
        let sixteen = png(png::ColorType::Grayscale, png::BitDepth::Sixteen, &gray16);
        let alpha = png(
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            &[255; 8],
        );
        assert_eq!(
            decode(&eight, 2, 2).unwrap(),
            [
                255, 255, 255, 255, 128, 128, 255, 255, 1, 1, 255, 255, 0, 0, 255, 255
            ]
        );
        assert_eq!(
            decode(&sixteen, 2, 2).unwrap(),
            [
                0, 1, 255, 255, 1, 2, 255, 255, 0xfe, 0xdc, 255, 255, 255, 255, 255, 255
            ]
        );
        assert!(decode(&eight, 1, 2).unwrap_err().contains("dimensions"));
        assert!(decode(&alpha, 2, 2).unwrap_err().contains("without alpha"));
        assert!(decode(&sixteen[..sixteen.len() - 1], 2, 2).is_err());
    }

    #[test]
    fn bitmap_replacement_is_explicit_revisioned_and_undoable() {
        let directory =
            std::env::temp_dir().join(format!("liris-bitmap-mask-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let file = ProjectFile::new(directory.join("scene.json"));
        let mut doc = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        doc.edit(&[json!({"op":"create_texture","material":"A","tile":1001,"width":2,"height":2,"background":"#ffffff"})]).unwrap();
        file.create(doc).unwrap();

        let expected = [0, 1, 1, 2, 0xfe, 0xdc, 255, 255];
        let source = STANDARD.encode(png(
            png::ColorType::Grayscale,
            png::BitDepth::Sixteen,
            &expected,
        ));
        let mut change = json!({"op":"import_texture_mask","material":"A","tile":1001,"layer":"base","image_data":source});
        let batch = |change| ProjectEdit::Batch(EditBatch::try_from(vec![change]).unwrap());
        assert!(file.update(None, batch(change.clone())).is_err());
        file.update(Some(0), batch(change.clone())).unwrap();
        let reopened = file.read().unwrap();
        let exported = reopened
            .document
            .texture_mask_png("A", 1001, "base")
            .unwrap();
        let mut reader = png::Decoder::new(Cursor::new(exported))
            .read_info()
            .unwrap();
        let mut grayscale = [0; 8];
        let frame = reader.next_frame(&mut grayscale).unwrap();
        assert_eq!(frame.bit_depth, png::BitDepth::Sixteen);
        assert_eq!(grayscale, expected);
        assert!(file.update(Some(1), batch(change.clone())).is_err());
        change["replace"] = json!(true);
        assert!(file.update(Some(0), batch(change.clone())).is_err());
        let settings = json!({"op":"set_texture_mask","material":"A","tile":1001,"layer":"base","enabled":false,"background":"white"});
        let disabled = file.update(Some(1), batch(settings)).unwrap();
        let prior =
            &disabled.document.inspect()["sculpt"]["textures"][0]["layers"][0]["mask"].clone();
        change["image_data"] = json!(STANDARD.encode(png(
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            &[254; 4]
        )));
        let replaced = file.update(Some(2), batch(change)).unwrap();
        let later =
            &replaced.document.inspect()["sculpt"]["textures"][0]["layers"][0]["mask"].clone();
        assert_eq!(later["enabled"], false);
        assert_eq!(later["background"], "white");
        assert_ne!(later["asset"], prior["asset"]);
        let restored = file.update(Some(3), ProjectEdit::Undo).unwrap();
        assert_eq!(
            &restored.document.inspect()["sculpt"]["textures"][0]["layers"][0]["mask"],
            prior
        );

        std::fs::remove_dir_all(directory).unwrap();
    }
}
