use serde::{Deserialize, Serialize};

use super::{
    Blend, Document, Layer, MixChannel, Texture, charge, layer_index,
    plane::{apply_deposit, grayscale_png, sample, unpack},
    stack_assets,
};
use crate::raster::{
    Assets, TextureChannelStroke, decode_texture_png, digest, encode_image, pixel_count,
    valid_digest,
};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Channel {
    Roughness,
    Metallic,
}

impl Channel {
    const ALL: [Self; 2] = [Self::Roughness, Self::Metallic];

    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "roughness" => Ok(Self::Roughness),
            "metallic" => Ok(Self::Metallic),
            _ => Err("texture channel must be roughness or metallic".into()),
        }
    }

    fn mix(self) -> MixChannel {
        match self {
            Self::Roughness => MixChannel::Roughness,
            Self::Metallic => MixChannel::Metallic,
        }
    }

    fn default_value(self) -> f64 {
        match self {
            Self::Roughness => 0.5,
            Self::Metallic => 0.0,
        }
    }

    fn get(self, layer: &Layer) -> Option<&Plane> {
        match self {
            Self::Roughness => layer.roughness.as_ref(),
            Self::Metallic => layer.metallic.as_ref(),
        }
    }

    fn slot(self, layer: &mut Layer) -> &mut Option<Plane> {
        match self {
            Self::Roughness => &mut layer.roughness,
            Self::Metallic => &mut layer.metallic,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plane {
    pub(crate) asset: String,
}

impl Plane {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !valid_digest(&self.asset) {
            return Err("invalid texture scalar channel asset".into());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FillTextureChannel {
    material: String,
    tile: u32,
    layer: String,
    channel: Channel,
    value: f64,
}

impl Document {
    pub(crate) fn fill_texture_channel(
        &mut self,
        args: FillTextureChannel,
        work: &mut u64,
    ) -> Result<(), String> {
        if !(0.0..=1.0).contains(&args.value) {
            return Err("texture channel value must be between 0 and 1".into());
        }
        let (index, layer, stack) = self.channel_stack(&args.material, args.tile, &args.layer)?;
        if !stack[layer].visible {
            return Err("cannot fill a hidden texture layer".into());
        }
        let size = self.channel_preflight(index, &stack, layer, args.channel)?;
        let count = pixel_count(size.0, size.1);
        charge(work, count)?;
        let [high, low] = sample(args.value).to_be_bytes();
        let bytes = [high, low, 255, 255].repeat(count as usize);
        self.publish_channel(index, layer, stack, args.channel, bytes, work)
    }

    pub(crate) fn paint_texture_channel(
        &mut self,
        stroke: TextureChannelStroke,
        work: &mut u64,
    ) -> Result<(), String> {
        let (index, layer, stack) =
            self.channel_stack(&stroke.material, stroke.tile, &stroke.layer)?;
        if !stack[layer].visible {
            return Err("cannot paint a hidden texture layer".into());
        }
        let previous = stroke.channel.get(&stack[layer]);
        if stroke.erases() && previous.is_none() {
            return Err("texture layer has no channel to erase".into());
        }
        let size = self.channel_preflight(index, &stack, layer, stroke.channel)?;
        let Some(deposit) = stroke.deposits(size, work)? else {
            return Ok(());
        };
        let count = pixel_count(size.0, size.1);
        charge(work, count)?;
        let mut data = if let Some(plane) = previous {
            load_plane(&self.assets, plane, size)?
        } else {
            vec![0; count as usize * 4]
        };
        if !apply_deposit(&mut data, &deposit) {
            return Ok(());
        }
        self.publish_channel(index, layer, stack, stroke.channel, data, work)
    }

    pub(crate) fn remove_texture_channel(
        &mut self,
        material: &str,
        tile: u32,
        id: &str,
        channel: Channel,
        work: &mut u64,
    ) -> Result<(), String> {
        let (index, layer, mut stack) = self.channel_stack(material, tile, id)?;
        if channel.slot(&mut stack[layer]).take().is_none() {
            return Err("texture layer has no matching scalar channel".into());
        }
        stack[layer].channel_mix.clear(channel.mix());
        self.publish_stack(index, stack, work)
    }

    fn channel_stack(
        &self,
        material: &str,
        tile: u32,
        id: &str,
    ) -> Result<(usize, usize, Vec<Layer>), String> {
        let index = self.texture_slot_index(material, tile)?;
        let stack = self.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let layer = layer_index(&stack, id)?;
        Ok((index, layer, stack))
    }

    fn channel_preflight(
        &self,
        index: usize,
        stack: &[Layer],
        layer: usize,
        channel: Channel,
    ) -> Result<(u32, u32), String> {
        if stack[layer].decal.is_some() {
            return Err("use a separate Paint layer for roughness or metallic".into());
        }
        let sculpt = self.sculpt.as_ref().expect("texture slot");
        sculpt.check_stack_pixels(
            index,
            stack_assets(stack) + usize::from(channel.get(&stack[layer]).is_none()),
        )?;
        let texture = &sculpt.textures[index];
        Ok((texture.width, texture.height))
    }

    fn publish_channel(
        &mut self,
        index: usize,
        layer: usize,
        mut stack: Vec<Layer>,
        channel: Channel,
        data: Vec<u8>,
        work: &mut u64,
    ) -> Result<(), String> {
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        let size = (texture.width, texture.height);
        *channel.slot(&mut stack[layer]) = Some(self.insert_plane(size, data)?);
        self.publish_stack(index, stack, work)
    }

    fn insert_plane(&mut self, size: (u32, u32), data: Vec<u8>) -> Result<Plane, String> {
        let image = encode_image(size.0, size.1, data)?;
        let asset = digest(&image.png);
        self.assets.insert(asset.clone(), image);
        Ok(Plane { asset })
    }

    pub(super) fn flatten_scalar_stack(
        &mut self,
        index: usize,
        work: &mut u64,
    ) -> Result<bool, String> {
        let sculpt = self.sculpt.as_ref().expect("texture slot");
        let texture = &sculpt.textures[index];
        let Some(stack) = &texture.layers else {
            return Ok(false);
        };
        let channels: Vec<_> = Channel::ALL
            .into_iter()
            .filter(|channel| stack.iter().any(|layer| channel.get(layer).is_some()))
            .collect();
        if channels.is_empty() {
            return Ok(false);
        }
        sculpt.check_stack_pixels(index, 1 + channels.len())?;
        let size = (texture.width, texture.height);
        let count = pixel_count(size.0, size.1);
        let total = channels
            .iter()
            .map(|channel| {
                count
                    * (1 + contributors(stack, *channel)
                        .map(|layer| 1 + u64::from(layer.mask_enabled().is_some()))
                        .sum::<u64>())
            })
            .sum();
        charge(work, total)?;
        let mut base = Layer::new("base".into(), "Base".into(), texture.asset.clone());
        for channel in channels {
            let stack = self.sculpt.as_ref().expect("texture slot").textures[index]
                .layers
                .as_ref()
                .expect("explicit layers");
            let output = evaluate(&self.assets, size, stack, channel)?
                .into_iter()
                .flat_map(|value| {
                    let [high, low] = value.to_be_bytes();
                    [high, low, 255, 255]
                })
                .collect();
            *channel.slot(&mut base) = Some(self.insert_plane(size, output)?);
        }
        self.publish_stack(index, vec![base], work)?;
        Ok(true)
    }

    /// Exports a raw layer's scalar paint over its default, or the fully evaluated channel.
    pub fn texture_channel_png(
        &self,
        material: &str,
        tile: u32,
        channel: &str,
        layer: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let channel = Channel::parse(channel)?;
        let index = self.texture_slot_index(material, tile)?;
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        let stack = texture.stack();
        let size = (texture.width, texture.height);
        let data = if let Some(id) = layer {
            let layer = &stack[layer_index(&stack, id)?];
            raw(&self.assets, texture, layer, channel)?
        } else {
            evaluate(&self.assets, size, &stack, channel)?
        };
        let bytes: Vec<u8> = data.into_iter().flat_map(u16::to_be_bytes).collect();
        grayscale_png(size.0, size.1, &bytes)
    }
}

impl Texture {
    pub(in crate::sculpt) fn has_scalar_channels(&self) -> bool {
        self.layers.iter().flatten().any(|layer| {
            Channel::ALL
                .into_iter()
                .any(|channel| channel.get(layer).is_some())
        })
    }

    pub(in crate::sculpt) fn evaluate_scalar_channel(
        &self,
        assets: &Assets,
        channel: Channel,
    ) -> Result<Option<Vec<u16>>, String> {
        let stack = self.layers.as_deref().unwrap_or_default();
        if contributors(stack, channel).next().is_none() {
            return Ok(None);
        }
        evaluate(assets, (self.width, self.height), stack, channel).map(Some)
    }

    pub(in crate::sculpt) fn evaluate_scalar_channels(
        &self,
        assets: &Assets,
    ) -> Result<[Vec<u16>; 2], String> {
        let stack = self.layers.as_deref().unwrap_or_default();
        let size = (self.width, self.height);
        Ok([
            evaluate(assets, size, stack, Channel::Roughness)?,
            evaluate(assets, size, stack, Channel::Metallic)?,
        ])
    }
}

fn load_plane(assets: &Assets, plane: &Plane, size: (u32, u32)) -> Result<Vec<u8>, String> {
    let image = assets
        .image(&plane.asset)
        .ok_or("missing packed texture scalar image")?;
    if (image.width, image.height) != size {
        return Err("Sculpt texture channel dimensions do not match its slot".into());
    }
    decode_texture_png(&image.png)
}

fn raw(
    assets: &Assets,
    texture: &Texture,
    layer: &Layer,
    channel: Channel,
) -> Result<Vec<u16>, String> {
    let Some(plane) = channel.get(layer) else {
        return Ok(vec![
            sample(channel.default_value());
            pixel_count(texture.width, texture.height) as usize
        ]);
    };
    let pixels = load_plane(assets, plane, (texture.width, texture.height))?;
    Ok(pixels
        .chunks_exact(4)
        .map(|pixel| {
            let (value, alpha) = unpack(pixel);
            let alpha = f64::from(alpha) / 65535.0;
            let d = channel.default_value();
            sample((f64::from(value) / 65535.0 - d).mul_add(alpha, d))
        })
        .collect())
}

fn contributors(stack: &[Layer], channel: Channel) -> impl Iterator<Item = &Layer> {
    stack.iter().filter(move |layer| {
        layer.visible && layer.effective_mix(channel.mix()).0 > 0.0 && channel.get(layer).is_some()
    })
}

fn evaluate(
    assets: &Assets,
    size: (u32, u32),
    stack: &[Layer],
    channel: Channel,
) -> Result<Vec<u16>, String> {
    let count = pixel_count(size.0, size.1) as usize;
    let mut layers = contributors(stack, channel).peekable();
    if layers.peek().is_none() {
        return Ok(vec![sample(channel.default_value()); count]);
    }
    let mut result = vec![channel.default_value(); count];
    for layer in layers {
        let (opacity, blend) = layer.effective_mix(channel.mix());
        let pixels = load_plane(
            assets,
            channel.get(layer).expect("channel contributor"),
            size,
        )?;
        let mask = layer.mask_enabled();
        let mask_pixels = mask
            .map(|mask| {
                let image = assets
                    .image(&mask.asset)
                    .ok_or("missing packed texture channel mask")?;
                if (image.width, image.height) != size {
                    return Err("Sculpt texture mask dimensions do not match its slot".into());
                }
                decode_texture_png(&image.png)
            })
            .transpose()?;
        for (i, (d, src)) in result.iter_mut().zip(pixels.chunks_exact(4)).enumerate() {
            let (s, a) = unpack(src);
            if a == 0 {
                continue;
            }
            let mut alpha = f64::from(a) / 65535.0 * opacity;
            if let (Some(mask), Some(samples)) = (mask, &mask_pixels) {
                alpha *= f64::from(mask.amount(&samples[i * 4..i * 4 + 4])) / 65535.0;
            }
            let s = f64::from(s) / 65535.0;
            *d = match blend {
                Blend::Normal => (s - *d).mul_add(alpha, *d),
                Blend::Multiply => (*d * s - *d).mul_add(alpha, *d),
                Blend::Screen => ((1.0 - *d) * s).mul_add(alpha, *d),
                Blend::Add => s.mul_add(alpha, *d).min(1.0),
            };
        }
    }
    Ok(result.into_iter().map(sample).collect())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::{Value, json};

    use super::*;

    fn scene() -> Document {
        let mut doc = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        doc.edit(&[json!({"op":"create_texture","material":"A","tile":1001,"width":1,"height":1,"background":"#204060"})]).unwrap();
        doc
    }

    fn gray(doc: &Document, channel: &str, layer: Option<&str>) -> u16 {
        let png = doc.texture_channel_png("A", 1001, channel, layer).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut data = [0; 2];
        let info = reader.next_frame(&mut data).unwrap();
        assert_eq!(
            (info.color_type, info.bit_depth),
            (png::ColorType::Grayscale, png::BitDepth::Sixteen)
        );
        u16::from_be_bytes(data)
    }

    #[test]
    fn independent_16_bit_channels_compose_in_order_with_mask() {
        let mut doc = scene();
        let color = doc.texture_png("A", 1001).unwrap().to_vec();
        assert_eq!(gray(&doc, "roughness", None), 32768);
        assert_eq!(gray(&doc, "metallic", Some("base")), 0);
        doc.edit(&[
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"roughness","value":0.3}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"metallic","value":0.75}),
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"top"}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"roughness","value":0.8}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"metallic","value":0.15}),
            json!({"op":"add_texture_mask","material":"A","tile":1001,"layer":"top","background":"black"}),
            json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"top","points":[[0.5,0.5]],"size":1,"value":0.5}),
        ]).unwrap();
        assert_eq!(gray(&doc, "roughness", None), 36045);
        assert_eq!(gray(&doc, "roughness", Some("top")), 52428);
        assert_eq!(gray(&doc, "metallic", None), 29490);
        let projected_color = doc.texture_png("A", 1001).unwrap().to_vec();
        assert_eq!(
            decode_texture_png(&projected_color).unwrap(),
            decode_texture_png(&color).unwrap()
        );

        doc.edit(&[
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"base","index":1}),
        ])
        .unwrap();
        assert_eq!(gray(&doc, "roughness", None), 19661);
        assert_eq!(gray(&doc, "metallic", None), 49151);
        doc.edit(&[json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"top","index":1,"blend":"add"})]).unwrap();
        assert_eq!(gray(&doc, "roughness", None), 45875);
        doc.edit(&[json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"top","visible":false})]).unwrap();
        assert_eq!(gray(&doc, "roughness", Some("top")), 52428);
        assert_eq!(gray(&doc, "roughness", None), 19661);
        assert!(doc.edit(&[json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"roughness","value":0.1})]).is_err());
        doc.edit(&[json!({"op":"remove_texture_channel","material":"A","tile":1001,"layer":"top","channel":"roughness"})]).unwrap();
    }

    #[test]
    fn scalar_paint_and_erase_are_independent_and_keep_origins() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"metallic","value":0.9}),
            json!({"op":"paint_texture_channel","material":"A","tile":1001,"layer":"base","channel":"roughness","points":[[0.5,0.5]],"size":1,"value":0.25,"opacity":0.5}),
            json!({"op":"duplicate_texture_layer","material":"A","tile":1001,"layer":"base","new_layer":"copy"}),
        ]).unwrap();
        assert_eq!(gray(&doc, "roughness", Some("base")), 24576);
        assert_eq!(gray(&doc, "roughness", Some("copy")), 24576);
        let before = doc.inspect();
        assert_eq!(
            before["sculpt"]["textures"][0]["layers"][0]["roughness"],
            before["sculpt"]["textures"][0]["layers"][1]["roughness"]
        );
        doc.edit(&[
            json!({"op":"paint_texture_channel","material":"A","tile":1001,"layer":"copy","channel":"roughness","points":[[0.5,0.5]],"size":1,"mode":"erase"}),
            json!({"op":"remove_texture_channel","material":"A","tile":1001,"layer":"copy","channel":"metallic"}),
        ]).unwrap();
        assert_eq!(gray(&doc, "roughness", Some("copy")), 32768);
        assert_eq!(gray(&doc, "roughness", Some("base")), 24576);
        assert_eq!(gray(&doc, "metallic", Some("base")), 58982);
        let after = doc.inspect();
        for invalid in [
            json!({"op":"paint_texture_channel","material":"A","tile":1001,"layer":"copy","channel":"roughness","points":[[0.5,0.5]],"size":1}),
            json!({"op":"paint_texture_channel","material":"A","tile":1001,"layer":"copy","channel":"metallic","points":[[0.5,0.5]],"size":1,"mode":"erase"}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"invalid","value":0.1}),
        ] {
            assert!(doc.edit(&[invalid]).is_err());
            assert_eq!(doc.inspect(), after);
        }
    }

    #[test]
    fn flatten_bakes_scalar_maps_and_roundtrips_in_file_history() {
        let mut doc = scene();
        let color = doc.texture_png("A", 1001).unwrap().to_vec();
        doc.edit(&[
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"roughness","value":0.3}),
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"top"}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"roughness","value":0.8}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"top","opacity":0.5}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"metallic","value":1.0}),
        ]).unwrap();
        let expected = gray(&doc, "roughness", None);
        let directory =
            std::env::temp_dir().join(format!("liris-texture-channels-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let file = crate::ProjectFile::new(directory.join("channel.json"));
        file.create(doc).unwrap();
        let batch =
            |ops: Vec<Value>| crate::ProjectEdit::Batch(crate::EditBatch::try_from(ops).unwrap());
        let change = || {
            batch(vec![
                json!({"op":"flatten_texture","material":"A","tile":1001}),
            ])
        };
        let snapshot = file.update(Some(0), change()).unwrap();
        assert_eq!(
            snapshot.document.inspect()["sculpt"]["textures"][0]["layers"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            gray(&snapshot.document, "roughness", Some("base")),
            expected
        );
        assert_eq!(gray(&snapshot.document, "metallic", None), 32768);
        assert!(
            file.update(
                Some(1),
                crate::ProjectEdit::set_texture(&color, "A", 1001).unwrap()
            )
            .is_err()
        );
        let output = directory.join("roughness.png");
        snapshot
            .write_texture_channel_png(&output, "A", 1001, "roughness", None)
            .unwrap();
        assert!(
            snapshot
                .write_texture_channel_png(&output, "A", 1001, "roughness", None)
                .is_err()
        );
        let undone = file.update(Some(1), crate::ProjectEdit::Undo).unwrap();
        assert_eq!(gray(&undone.document, "roughness", Some("top")), 52428);
        let restored = file.update(Some(2), crate::ProjectEdit::Redo).unwrap();
        assert_eq!(gray(&restored.document, "roughness", None), expected);
        let reopened = file.read().unwrap();
        assert_eq!(reopened.document.inspect(), restored.document.inspect());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
