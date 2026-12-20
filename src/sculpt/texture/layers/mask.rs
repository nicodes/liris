mod bitmap;
pub(crate) use bitmap::ImportTextureMask;

use serde::{Deserialize, Serialize};

use super::{
    Document, Layer, charge, layer_index,
    plane::{apply_deposit, grayscale_png, pack, unpack},
};
use crate::{
    present,
    raster::{
        TextureMaskStroke, decode_texture_png, digest, encode_image, pixel_count, valid_digest,
    },
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Background {
    Black,
    White,
}

impl Background {
    fn value(self) -> u16 {
        match self {
            Self::Black => 0,
            Self::White => u16::MAX,
        }
    }

    fn invert(self) -> Self {
        match self {
            Self::Black => Self::White,
            Self::White => Self::Black,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mask {
    pub(crate) asset: String,
    background: Background,
    pub(super) enabled: bool,
}

impl Mask {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !valid_digest(&self.asset) {
            return Err("invalid texture layer mask asset".into());
        }
        Ok(())
    }

    pub(super) fn amount(&self, pixel: &[u8]) -> u16 {
        let (value, coverage) = unpack(pixel);
        let coverage = u32::from(coverage);
        let value = u32::from(value) * coverage;
        let background = u32::from(self.background.value()) * (65535 - coverage);
        ((value + background + 32767) / 65535) as u16
    }

    pub(super) fn background_key(&self) -> u8 {
        self.background as u8
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddTextureMask {
    material: String,
    tile: u32,
    layer: String,
    background: Background,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetTextureMask {
    material: String,
    tile: u32,
    layer: String,
    #[serde(default, deserialize_with = "present")]
    background: Option<Background>,
    #[serde(default, deserialize_with = "present")]
    enabled: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CopyTextureMask {
    material: String,
    tile: u32,
    source_layer: String,
    layer: String,
    #[serde(default)]
    replace: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum MaskEdit {
    Invert,
    InvertValues,
    Clear,
    Remove,
}

impl Layer {
    pub(super) fn mask_enabled(&self) -> Option<&Mask> {
        self.mask.as_ref().filter(|mask| mask.enabled)
    }

    fn require_mask(&self) -> Result<&Mask, String> {
        self.mask
            .as_ref()
            .ok_or_else(|| format!("texture layer {:?} has no mask", self.id))
    }
}

impl Document {
    pub(crate) fn add_texture_mask(
        &mut self,
        args: AddTextureMask,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(&args.material, args.tile)?;
        let sculpt = self.sculpt.as_ref().expect("texture slot");
        let texture = &sculpt.textures[index];
        let mut stack = texture.stack();
        let layer = layer_index(&stack, &args.layer)?;
        if stack[layer].mask.is_some() {
            return Err("texture layer already has a mask".into());
        }
        sculpt.check_stack_pixels(index, super::stack_assets(&stack) + 1)?;
        let count = pixel_count(texture.width, texture.height);
        charge(work, count)?;
        let image = encode_image(texture.width, texture.height, vec![0; count as usize * 4])?;
        let asset = digest(&image.png);
        self.assets.insert(asset.clone(), image);
        stack[layer].mask = Some(Mask {
            asset,
            background: args.background,
            enabled: true,
        });
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn set_texture_mask(
        &mut self,
        args: SetTextureMask,
        work: &mut u64,
    ) -> Result<(), String> {
        if args.background.is_none() && args.enabled.is_none() {
            return Err("set_texture_mask requires background or enabled".into());
        }
        let (index, layer, mut stack) = self.mask_stack(&args.material, args.tile, &args.layer)?;
        let mask = stack[layer].mask.as_mut().expect("checked mask");
        if let Some(background) = args.background {
            mask.background = background;
        }
        if let Some(enabled) = args.enabled {
            mask.enabled = enabled;
        }
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn copy_texture_mask(
        &mut self,
        args: CopyTextureMask,
        work: &mut u64,
    ) -> Result<(), String> {
        if args.source_layer == args.layer {
            return Err("Choose a different destination texture layer".into());
        }
        let (index, source, mut stack) =
            self.mask_stack(&args.material, args.tile, &args.source_layer)?;
        let destination = layer_index(&stack, &args.layer)?;
        if stack[destination].mask.is_some() && !args.replace {
            return Err("The destination already has a mask; explicitly allow replacement".into());
        }
        // The mask asset is immutable. Later brush changes assign a new asset to
        // the edited layer, so sharing the original packed pixels is lossless.
        stack[destination].mask = stack[source].mask.clone();
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn paint_texture_mask(
        &mut self,
        stroke: TextureMaskStroke,
        work: &mut u64,
    ) -> Result<(), String> {
        let (index, layer, mut stack) =
            self.mask_stack(&stroke.material, stroke.tile, &stroke.layer)?;
        let mask = stack[layer].require_mask()?;
        if !stack[layer].visible || !mask.enabled {
            return Err("cannot paint a disabled mask or a hidden texture layer".into());
        }
        let image = self
            .assets
            .image(&mask.asset)
            .ok_or("missing packed texture mask image")?;
        let (width, height) = (image.width, image.height);
        let Some(deposit) = stroke.deposits((width, height), work)? else {
            return Ok(());
        };
        charge(work, pixel_count(width, height))?;
        let mut pixels = decode_texture_png(&image.png)?;
        if !apply_deposit(&mut pixels, &deposit) {
            return Ok(());
        }
        let image = encode_image(width, height, pixels)?;
        let asset = digest(&image.png);
        self.assets.insert(asset.clone(), image);
        stack[layer].mask.as_mut().expect("checked mask").asset = asset;
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn edit_texture_mask(
        &mut self,
        material: &str,
        tile: u32,
        id: &str,
        edit: MaskEdit,
        work: &mut u64,
    ) -> Result<(), String> {
        let (index, layer, mut stack) = self.mask_stack(material, tile, id)?;
        let mask = stack[layer].mask.as_mut().expect("checked mask");
        if matches!(edit, MaskEdit::Remove) {
            stack[layer].mask = None;
        } else {
            let image = self
                .assets
                .image(&mask.asset)
                .ok_or("missing packed texture mask image")?;
            let (width, height) = (image.width, image.height);
            let count = pixel_count(width, height);
            charge(work, count)?;
            let pixels = match edit {
                MaskEdit::Clear => vec![0; count as usize * 4],
                MaskEdit::Invert => {
                    let mut pixels = decode_texture_png(&image.png)?;
                    for pixel in pixels.chunks_exact_mut(4) {
                        let (value, coverage) = unpack(pixel);
                        if coverage != 0 {
                            pack(pixel, 65535 - value, coverage);
                        }
                    }
                    mask.background = mask.background.invert();
                    pixels
                }
                MaskEdit::InvertValues => {
                    let mut pixels = decode_texture_png(&image.png)?;
                    for pixel in pixels.chunks_exact_mut(4) {
                        let value = u16::MAX - mask.amount(pixel);
                        pack(pixel, value, u16::MAX);
                    }
                    pixels
                }
                MaskEdit::Remove => unreachable!("handled above"),
            };
            let image = encode_image(width, height, pixels)?;
            mask.asset = digest(&image.png);
            self.assets.insert(mask.asset.clone(), image);
        }
        self.publish_stack(index, stack, work)
    }

    fn mask_stack(
        &self,
        material: &str,
        tile: u32,
        id: &str,
    ) -> Result<(usize, usize, Vec<Layer>), String> {
        let index = self.texture_slot_index(material, tile)?;
        let stack = self.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let layer = layer_index(&stack, id)?;
        stack[layer].require_mask()?;
        Ok((index, layer, stack))
    }

    /// Evaluates a texture layer mask as a standalone 16-bit grayscale PNG.
    pub fn texture_mask_png(
        &self,
        material: &str,
        tile: u32,
        layer: &str,
    ) -> Result<Vec<u8>, String> {
        let (_, layer, stack) = self.mask_stack(material, tile, layer)?;
        let mask = stack[layer].require_mask()?;
        if !mask.enabled {
            return Err("cannot export a disabled texture mask".into());
        }
        let image = self
            .assets
            .image(&mask.asset)
            .ok_or("missing packed texture mask image")?;
        let samples = decode_texture_png(&image.png)?;
        let grayscale: Vec<u8> = samples
            .chunks_exact(4)
            .flat_map(|pixel| mask.amount(pixel).to_be_bytes())
            .collect();
        grayscale_png(image.width, image.height, &grayscale)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;

    fn scene() -> Document {
        let mut doc = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        doc.edit(&[
            json!({"op":"create_texture","material":"A","tile":1001,"width":1,"height":1,"background":"#000000"}),
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"light","background":"#ffffff"}),
            json!({"op":"add_texture_mask","material":"A","tile":1001,"layer":"light","background":"black"}),
        ]).unwrap();
        doc
    }

    fn mask(doc: &Document, id: &str) -> u16 {
        let png = doc.texture_mask_png("A", 1001, id).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut bytes = [0; 2];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!(
            (info.color_type, info.bit_depth),
            (png::ColorType::Grayscale, png::BitDepth::Sixteen)
        );
        u16::from_be_bytes(bytes)
    }

    fn rgba(doc: &Document) -> Vec<u8> {
        decode_texture_png(doc.texture_png("A", 1001).unwrap()).unwrap()
    }

    #[test]
    fn masks_keep_measured_16_bit_values_in_background_edits_and_inversion() {
        let mut doc = scene();
        assert_eq!(mask(&doc, "light"), 0);
        let mut paint = json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"light","points":[[0.5,0.5]],"size":1,"value":0.5});
        doc.edit(std::slice::from_ref(&paint)).unwrap();
        assert_eq!(mask(&doc, "light"), 32768);
        assert_eq!(rgba(&doc), [188, 188, 188, 255]);
        let clear = json!({"op":"clear_texture_mask","material":"A","tile":1001,"layer":"light"});
        paint["flow"] = json!(0.5);
        doc.edit(&[clear.clone(), paint.clone()]).unwrap();
        assert_eq!(mask(&doc, "light"), 16384);
        assert_eq!(rgba(&doc), [137, 137, 137, 255]);
        paint["value"] = json!(0.25);
        paint["opacity"] = json!(0.5);
        paint["flow"] = json!(1.0);
        let set_white = json!({"op":"set_texture_mask","material":"A","tile":1001,"layer":"light","background":"white"});
        doc.edit(&[clear.clone(), paint.clone(), set_white])
            .unwrap();
        assert_eq!(mask(&doc, "light"), 40959);
        doc.edit(&[
            json!({"op":"set_texture_mask","material":"A","tile":1001,"layer":"light","background":"black"}),
            json!({"op":"invert_texture_mask","material":"A","tile":1001,"layer":"light"}),
        ]).unwrap();
        assert_eq!(mask(&doc, "light"), 57343);
        doc.edit(&[clear]).unwrap();
        assert_eq!(mask(&doc, "light"), 65535);
    }

    #[test]
    fn invert_evaluated_mask_keeps_clear_color_for_asymmetric_bitmap_and_partial_coverage() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let mut document = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        document.edit(&[
            json!({"op":"create_texture","material":"A","tile":1001,"width":2,"height":2,"background":"#ffffff"}),
        ]).unwrap();
        let samples = [1u16, 731, 35391, 65535];
        let bytes = samples.map(u16::to_be_bytes).concat();
        let png = grayscale_png(2, 2, &bytes).unwrap();
        let invert =
            json!({"op":"invert_texture_mask_values","material":"A","tile":1001,"layer":"base"});
        let clear = json!({"op":"clear_texture_mask","material":"A","tile":1001,"layer":"base"});
        let background = |color| json!({"op":"set_texture_mask","material":"A","tile":1001,"layer":"base","background":color});
        let decode = |doc: &Document| {
            let png = doc.texture_mask_png("A", 1001, "base").unwrap();
            let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
            let mut bytes = [0; 8];
            reader.next_frame(&mut bytes).unwrap();
            std::array::from_fn(|index| {
                u16::from_be_bytes([bytes[index * 2], bytes[index * 2 + 1]])
            })
        };
        for (color, value) in [("black", 0), ("white", u16::MAX)] {
            document.edit(&[
                json!({"op":"import_texture_mask","material":"A","tile":1001,"layer":"base","image_data":STANDARD.encode(&png),"replace":true}),
                background(color),
                invert.clone(),
            ]).unwrap();
            let complement = samples.map(|value| u16::MAX - value);
            assert_eq!(decode(&document), complement);
            assert_eq!(
                document.inspect()["sculpt"]["textures"][0]["layers"][0]["mask"]["background"],
                color
            );
            document.edit(std::slice::from_ref(&clear)).unwrap();
            assert_eq!(decode(&document), [value; 4]);
        }
        document.edit(&[
            background("black"),
            json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"base","points":[[0.5,0.5]],"size":1,"flow":0.5,"value":0.5}),
        ]).unwrap();
        let before: [u16; 4] = decode(&document);
        assert_eq!(before, [16384, 0, 0, 0]);
        document.edit(&[invert, background("white")]).unwrap();
        assert_eq!(decode(&document), before.map(|value| u16::MAX - value));
        document.edit(&[clear]).unwrap();
        assert_eq!(decode(&document), [u16::MAX; 4]);
    }

    #[test]
    fn duplicate_mask_is_independent_and_hidden_disabled_behaviors_are_strict() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"duplicate_texture_layer","material":"A","tile":1001,"layer":"light","new_layer":"copy"}),
            json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"copy","points":[[0.5,0.5]],"size":1,"value":0.5}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"copy","index":1,"visible":false}),
        ]).unwrap();
        assert_eq!(mask(&doc, "light"), 0);
        assert_eq!(mask(&doc, "copy"), 32768);
        assert_eq!(rgba(&doc), [0, 0, 0, 255]);
        let erase = json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"copy","points":[[0.5,0.5]],"size":1,"mode":"erase"});
        assert!(doc.edit(std::slice::from_ref(&erase)).is_err());
        doc.edit(&[
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"copy","visible":true}),
            json!({"op":"set_texture_mask","material":"A","tile":1001,"layer":"copy","enabled":false}),
        ]).unwrap();
        assert_eq!(rgba(&doc), [255, 255, 255, 255]);
        assert!(doc.texture_mask_png("A", 1001, "copy").is_err());
        assert!(doc.edit(std::slice::from_ref(&erase)).is_err());
        doc.edit(&[json!({"op":"set_texture_mask","material":"A","tile":1001,"layer":"copy","enabled":true}),erase]).unwrap();
        assert_eq!(mask(&doc, "copy"), 0);
        doc.edit(&[json!({"op":"remove_texture_mask","material":"A","tile":1001,"layer":"copy"})])
            .unwrap();
        assert_eq!(rgba(&doc), [255, 255, 255, 255]);
    }

    #[test]
    fn mask_copy_adds_to_an_empty_layer_and_refuses_wrong_slots_or_sources() {
        let mut doc = scene();
        let copy = json!({"op":"copy_texture_mask","material":"A","tile":1001,"source_layer":"light","layer":"base"});
        let mut same_layer = copy.clone();
        same_layer["layer"] = json!("light");
        let mut wrong_slot = copy.clone();
        wrong_slot["tile"] = json!(1002);
        let mut no_mask = copy.clone();
        no_mask["source_layer"] = json!("base");
        no_mask["layer"] = json!("light");
        let mut cross_slot = copy.clone();
        cross_slot["source_tile"] = json!(1002);
        let state = doc.inspect();
        for change in [same_layer, wrong_slot, no_mask, cross_slot] {
            assert!(doc.edit(&[change]).is_err());
            assert_eq!(doc.inspect(), state);
        }
        doc.edit(&[copy]).unwrap();
        let masks = doc.inspect()["sculpt"]["textures"][0]["layers"].clone();
        assert_eq!(masks[0]["mask"], masks[1]["mask"]);
        assert_eq!(
            doc.texture_mask_png("A", 1001, "base").unwrap(),
            doc.texture_mask_png("A", 1001, "light").unwrap()
        );
    }

    #[test]
    fn masks_reopen_with_composite_integrity_and_flatten_undo_history() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"light","points":[[0.5,0.5]],"size":1,"value":0.5})]).unwrap();
        let stored = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        let mut corrupt = stored;
        corrupt["sculpt"]["textures"][0]["layers"][1]["mask"]["background"] = json!("white");
        // At full painted coverage changing the background is a visual no-op.
        corrupt["sculpt"]["textures"][0]["layers"][1]["mask"]["enabled"] = json!(false);
        assert!(
            serde_json::from_value::<Document>(corrupt)
                .unwrap_err()
                .to_string()
                .contains("does not match")
        );
        let snapshot = doc.inspect();
        let packed = snapshot["sculpt"]["textures"][0]["layers"][1]["mask"]["asset"]
            .as_str()
            .unwrap();
        let directory =
            std::env::temp_dir().join(format!("liris-texture-masks-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let file = crate::ProjectFile::new(directory.join("mask.json"));
        file.create(doc).unwrap();
        let flat = crate::ProjectEdit::Batch(
            crate::EditBatch::try_from(vec![
                json!({"op":"flatten_texture","material":"A","tile":1001}),
            ])
            .unwrap(),
        );
        let snapshot = file.update(Some(0), flat).unwrap();
        assert_eq!(rgba(&snapshot.document), [188, 188, 188, 255]);
        assert!(snapshot.document.asset_png(packed).is_none());
        let snapshot = file.update(Some(1), crate::ProjectEdit::Undo).unwrap();
        assert_eq!(mask(&snapshot.document, "light"), 32768);
        let output = directory.join("mask.png");
        snapshot
            .write_texture_mask_png(&output, "A", 1001, "light")
            .unwrap();
        assert!(
            snapshot
                .write_texture_mask_png(&output, "A", 1001, "light")
                .is_err()
        );
        assert!(
            file.update(Some(2), crate::ProjectEdit::Redo)
                .unwrap()
                .document
                .texture_mask_png("A", 1001, "light")
                .is_err()
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
