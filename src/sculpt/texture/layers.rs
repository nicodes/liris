use std::{
    collections::{BTreeSet, HashSet},
    fmt,
    sync::{Mutex, OnceLock},
};

use serde::{Deserialize, Deserializer, Serialize, de};
use sha2::{Digest, Sha256};

use super::{
    Document, Image, MAX_RASTER_EDIT_PIXELS, SCULPT_TEXTURE_MAX_PIXELS, Sculpt, Texture,
    blank_fill, digest, encode_image, pixel_count, valid_digest,
};
use crate::{
    present,
    raster::{Assets, decode_texture_png},
};

mod channel;
mod decal;
pub use decal::DECAL_SOURCE_MAX_BYTES;
pub(crate) use decal::TextureDecalEdit;
mod mask;
mod mix;
pub(crate) use mix::TextureChannelMixEdit;
use mix::{ChannelMix, MixChannel};
mod picks;
mod plane;
mod stack;
use channel::Plane;
pub(crate) use channel::{Channel, FillTextureChannel};
use mask::Mask;
pub(crate) use mask::{
    AddTextureMask, CopyTextureMask, ImportTextureMask, MaskEdit, SetTextureMask,
};
pub(in crate::sculpt) use picks::PickChannel;
pub use picks::TextureLayerPoint;
pub(crate) use stack::TextureStackEdit;

pub const SCULPT_TEXTURE_MAX_LAYERS: usize = 16;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Add,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layer {
    id: String,
    name: String,
    pub(crate) asset: String,
    opacity: f64,
    blend: Blend,
    visible: bool,
    #[serde(default, skip_serializing_if = "ChannelMix::is_empty")]
    channel_mix: ChannelMix,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) mask: Option<Mask>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    roughness: Option<Plane>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) decal: Option<decal::Decal>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    metallic: Option<Plane>,
}

pub(super) fn deserialize_stack<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<Layer>>, D::Error> {
    struct Stack;
    impl<'de> de::Visitor<'de> for Stack {
        type Value = Option<Vec<Layer>>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a bounded texture layer stack")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut stack = Vec::new();
            while stack.len() < SCULPT_TEXTURE_MAX_LAYERS {
                let Some(layer) = seq.next_element::<Layer>()? else {
                    return if stack.is_empty() {
                        Err(de::Error::custom(layer_limit()))
                    } else {
                        Ok(Some(stack))
                    };
                };
                layer.validate().map_err(de::Error::custom)?;
                stack.push(layer);
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(layer_limit()));
            }
            Ok(Some(stack))
        }
    }
    deserializer.deserialize_seq(Stack)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddTextureLayer {
    material: String,
    tile: u32,
    layer: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    background: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetTextureLayer {
    material: String,
    tile: u32,
    layer: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    visible: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    opacity: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    blend: Option<Blend>,
    #[serde(default, deserialize_with = "present")]
    index: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DuplicateTextureLayer {
    material: String,
    tile: u32,
    layer: String,
    new_layer: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
}

impl Layer {
    pub(super) fn from_pbr(asset: String, roughness: String, metallic: String) -> Self {
        let mut layer = Self::new("base".into(), "Base".into(), asset);
        layer.roughness = Some(Plane { asset: roughness });
        layer.metallic = Some(Plane { asset: metallic });
        layer
    }

    fn new(id: String, name: String, asset: String) -> Self {
        Self {
            id,
            name,
            asset,
            opacity: 1.0,
            blend: Blend::Normal,
            visible: true,
            channel_mix: ChannelMix::default(),
            mask: None,
            roughness: None,
            decal: None,
            metallic: None,
        }
    }

    fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        validate_name(&self.name)?;
        if !valid_digest(&self.asset) || !(0.0..=1.0).contains(&self.opacity) {
            return Err("invalid texture layer asset or opacity".into());
        }
        if let Some(mask) = &self.mask {
            mask.validate()?;
        }
        if let Some(decal) = &self.decal {
            decal.validate()?;
            if self.roughness.is_some() || self.metallic.is_some() {
                return Err("decal layers only carry projected base color and alpha".into());
            }
        }
        for plane in [&self.roughness, &self.metallic].into_iter().flatten() {
            plane.validate()?;
        }
        self.validate_channel_mix()
    }
    pub(crate) fn assets(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.asset.as_str())
            .chain(self.mask.iter().map(|mask| mask.asset.as_str()))
            .chain(
                [&self.roughness, &self.metallic]
                    .into_iter()
                    .flatten()
                    .map(|plane| plane.asset.as_str()),
            )
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(
            "texture layer ID must be 1–64 ASCII letters, digits, hyphens or underscores".into(),
        );
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
        return Err(
            "texture layer name must be nonblank, at most 128 characters, and contain no controls"
                .into(),
        );
    }
    Ok(())
}

impl Texture {
    pub(super) fn stack(&self) -> Vec<Layer> {
        self.layers
            .clone()
            .unwrap_or_else(|| vec![Layer::new("base".into(), "Base".into(), self.asset.clone())])
    }

    pub(super) fn validate_layers(&self) -> Result<(), String> {
        if let Some(layers) = &self.layers {
            if layers.is_empty() || layers.len() > SCULPT_TEXTURE_MAX_LAYERS {
                return Err(layer_limit());
            }
            let mut ids = HashSet::new();
            for layer in layers {
                layer.validate()?;
                if !ids.insert(&layer.id) {
                    return Err(format!("duplicate texture layer {:?}", layer.id));
                }
            }
        }
        Ok(())
    }

    pub(in crate::sculpt) fn pixel_cost(&self) -> u64 {
        pixel_count(self.width, self.height)
            * (1 + self.layers.as_deref().map_or(0, stack_assets) as u64)
            + self.layers.as_deref().map_or(0, decal_source_pixels)
    }

    pub(super) fn paint_source<'a>(&'a self, id: Option<&str>) -> Result<&'a str, String> {
        match &self.layers {
            None if matches!(id, None | Some("base")) => Ok(&self.asset),
            None => Err("implicit texture only has the base layer".into()),
            Some(layers) => {
                let id = id.ok_or("painting a layered texture requires an explicit layer ID")?;
                let layer = &layers[layer_index(layers, id)?];
                if layer.decal.is_some() {
                    return Err(
                        "edit the decal projector or paint its mask instead of its baked color"
                            .into(),
                    );
                }
                if !layer.visible {
                    return Err(format!("cannot paint hidden texture layer {id:?}"));
                }
                Ok(&layer.asset)
            }
        }
    }
}

fn stack_assets(stack: &[Layer]) -> usize {
    stack.iter().map(|layer| layer.assets().count()).sum()
}

fn decal_source_pixels(stack: &[Layer]) -> u64 {
    stack
        .iter()
        .filter_map(|layer| layer.decal.as_ref())
        .map(decal::Decal::source_pixels)
        .sum()
}

fn layer_limit() -> String {
    format!("texture stack must contain 1–{SCULPT_TEXTURE_MAX_LAYERS} layers")
}

fn layer_index(stack: &[Layer], id: &str) -> Result<usize, String> {
    validate_id(id)?;
    stack
        .iter()
        .position(|layer| layer.id == id)
        .ok_or_else(|| format!("unknown texture layer {id:?}"))
}

fn validate_new(stack: &[Layer], id: &str, name: &str) -> Result<(), String> {
    if stack.len() >= SCULPT_TEXTURE_MAX_LAYERS {
        return Err(layer_limit());
    }
    validate_id(id)?;
    validate_name(name)?;
    if stack.iter().any(|layer| layer.id == id) {
        return Err(format!("duplicate texture layer {id:?}"));
    }
    Ok(())
}

fn charge(work: &mut u64, pixels: u64) -> Result<(), String> {
    if *work + pixels > MAX_RASTER_EDIT_PIXELS {
        return Err("layered texture edit exceeds the raster pixel work limit".into());
    }
    *work += pixels;
    Ok(())
}

impl Sculpt {
    pub(super) fn layered_texture_index(&self, material: &str, tile: u32) -> Result<usize, String> {
        self.require_slot(material, tile)?;
        self.texture_index(material, tile)
            .ok_or_else(|| format!("no Sculpt texture for material {material:?} tile {tile}"))
    }

    fn check_stack_pixels(&self, index: usize, layers: usize) -> Result<(), String> {
        self.check_stack_budget(
            index,
            layers,
            self.textures[index]
                .layers
                .as_deref()
                .map_or(0, decal_source_pixels),
        )
    }

    fn check_stack_budget(
        &self,
        index: usize,
        layers: usize,
        source_pixels: u64,
    ) -> Result<(), String> {
        let other = self
            .textures
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, texture)| texture.pixel_cost())
            .sum::<u64>();
        let texture = &self.textures[index];
        if other
            + source_pixels
            + self.mesh_map_pixels()
            + pixel_count(texture.width, texture.height) * (1 + layers as u64)
            > SCULPT_TEXTURE_MAX_PIXELS
        {
            return Err(format!(
                "layered Sculpt textures exceed the {SCULPT_TEXTURE_MAX_PIXELS} decoded pixel budget"
            ));
        }
        Ok(())
    }
}

impl Document {
    pub(super) fn texture_slot_index(&self, material: &str, tile: u32) -> Result<usize, String> {
        self.sculpt
            .as_ref()
            .ok_or("document has no Sculpt mesh")?
            .layered_texture_index(material, tile)
    }

    pub(crate) fn add_texture_layer(
        &mut self,
        args: AddTextureLayer,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(&args.material, args.tile)?;
        let sculpt = self.sculpt.as_ref().expect("texture slot");
        let texture = &sculpt.textures[index];
        let mut stack = texture.stack();
        let name = args.name.unwrap_or_else(|| args.layer.clone());
        validate_new(&stack, &args.layer, &name)?;
        sculpt.check_stack_pixels(index, stack_assets(&stack) + 1)?;
        let color = blank_fill(args.background.as_deref().unwrap_or("transparent"))?;
        let pixels = pixel_count(texture.width, texture.height);
        charge(work, pixels)?;
        let image = encode_image(texture.width, texture.height, color.repeat(pixels as usize))?;
        let id = digest(&image.png);
        self.assets.insert(id.clone(), image);
        stack.push(Layer::new(args.layer, name, id));
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn set_texture_layer(
        &mut self,
        args: SetTextureLayer,
        work: &mut u64,
    ) -> Result<(), String> {
        if args.name.is_none()
            && args.visible.is_none()
            && args.opacity.is_none()
            && args.blend.is_none()
            && args.index.is_none()
        {
            return Err("set_texture_layer requires at least one field".into());
        }
        let index = self.texture_slot_index(&args.material, args.tile)?;
        let mut stack = self.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let current = layer_index(&stack, &args.layer)?;
        let layer = &mut stack[current];
        if let Some(name) = args.name {
            layer.name = name;
        }
        if let Some(visible) = args.visible {
            layer.visible = visible;
        }
        if let Some(opacity) = args.opacity {
            layer.opacity = opacity;
        }
        if let Some(blend) = args.blend {
            layer.blend = blend;
        }
        layer.validate()?;
        if let Some(destination) = args.index {
            if destination >= stack.len() {
                return Err("texture layer index is out of bounds".into());
            }
            let layer = stack.remove(current);
            stack.insert(destination, layer);
        }
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn duplicate_texture_layer(
        &mut self,
        args: DuplicateTextureLayer,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(&args.material, args.tile)?;
        let mut stack = self.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let source = layer_index(&stack, &args.layer)?;
        let name = args.name.unwrap_or_else(|| args.new_layer.clone());
        validate_new(&stack, &args.new_layer, &name)?;
        let mut layer = stack[source].clone();
        layer.name = name;
        layer.id = args.new_layer;
        stack.insert(source + 1, layer);
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn remove_texture_layer(
        &mut self,
        material: &str,
        tile: u32,
        layer: &str,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(material, tile)?;
        let mut stack = self.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let layer = layer_index(&stack, layer)?;
        if stack.len() == 1 {
            return Err("cannot remove the last texture layer".into());
        }
        stack.remove(layer);
        self.publish_stack(index, stack, work)
    }

    pub(crate) fn flatten_texture(
        &mut self,
        material: &str,
        tile: u32,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(material, tile)?;
        if self.flatten_scalar_stack(index, work)? {
            return Ok(());
        }
        self.sculpt.as_mut().expect("texture slot").textures[index].layers = None;
        self.refresh_texture_assets()
    }

    pub(super) fn update_texture_paint(
        &mut self,
        index: usize,
        layer: Option<&str>,
        image: Image,
        work: &mut u64,
    ) -> Result<(), String> {
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        if let Some(mut stack) = texture.layers.clone() {
            let index_in_stack = layer_index(&stack, layer.ok_or("layer ID required")?)?;
            let asset = digest(&image.png);
            self.assets.insert(asset.clone(), image);
            stack[index_in_stack].asset = asset;
            self.publish_stack(index, stack, work)
        } else {
            let placement =
                super::TexturePlacement::from_image(image, texture.material.clone(), texture.tile);
            self.apply_texture(placement)
        }
    }

    fn publish_stack(
        &mut self,
        index: usize,
        stack: Vec<Layer>,
        work: &mut u64,
    ) -> Result<(), String> {
        let sculpt = self.sculpt.as_mut().expect("texture slot");
        sculpt.check_stack_budget(index, stack_assets(&stack), decal_source_pixels(&stack))?;
        let texture = &mut sculpt.textures[index];
        let same_keys = visible_key(texture.stack().iter()) == visible_key(stack.iter());
        if !same_keys {
            if let Some(layer) = direct_layer(&stack) {
                texture.asset.clone_from(&layer.asset);
            } else {
                let visible = visible_layers(&stack)
                    .map(|layer| 1 + u64::from(layer.mask_enabled().is_some()))
                    .sum::<u64>();
                charge(
                    work,
                    pixel_count(texture.width, texture.height) * (1 + visible),
                )?;
                let pixels = composite(&self.assets, texture.width, texture.height, &stack)?;
                let image = encode_image(texture.width, texture.height, pixels)?;
                texture.asset = digest(&image.png);
                self.assets.insert(texture.asset.clone(), image);
            }
        }
        cache_insert(stack_key(texture, &stack));
        texture.layers = Some(stack);
        self.refresh_texture_assets()
    }
}

fn visible_layers(stack: &[Layer]) -> impl DoubleEndedIterator<Item = &Layer> {
    stack
        .iter()
        .filter(|layer| layer.visible && layer.effective_mix(MixChannel::BaseColor).0 > 0.0)
}

fn direct_layer(stack: &[Layer]) -> Option<&Layer> {
    let mut visible = visible_layers(stack);
    let first = visible.next()?;
    let (opacity, blend) = first.effective_mix(MixChannel::BaseColor);
    (visible.next().is_none()
        && opacity == 1.0
        && matches!(blend, Blend::Normal)
        && first.mask_enabled().is_none())
    .then_some(first)
}

type VisibleKey<'a> = (&'a str, u64, u8, Option<(&'a str, u8)>);

fn visible_key<'a>(stack: impl Iterator<Item = &'a Layer>) -> Vec<VisibleKey<'a>> {
    stack
        .filter(|layer| layer.visible && layer.effective_mix(MixChannel::BaseColor).0 > 0.0)
        .map(|layer| {
            let (opacity, blend) = layer.effective_mix(MixChannel::BaseColor);
            (
                layer.asset.as_str(),
                opacity.to_bits(),
                blend as u8,
                layer
                    .mask_enabled()
                    .map(|mask| (mask.asset.as_str(), mask.background_key())),
            )
        })
        .collect()
}

fn stack_key(texture: &Texture, stack: &[Layer]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(texture.width.to_le_bytes());
    hash.update(texture.height.to_le_bytes());
    hash.update(texture.asset.as_bytes());
    for (asset, opacity, blend, mask) in visible_key(stack.iter()) {
        hash.update(asset.as_bytes());
        hash.update(opacity.to_le_bytes());
        hash.update([blend, u8::from(mask.is_some())]);
        if let Some((asset, background)) = mask {
            hash.update(asset.as_bytes());
            hash.update([background]);
        }
    }
    hash.finalize().into()
}

fn cache() -> &'static Mutex<BTreeSet<[u8; 32]>> {
    static CACHE: OnceLock<Mutex<BTreeSet<[u8; 32]>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeSet::new()))
}

fn cache_insert(key: [u8; 32]) {
    if let Ok(mut cache) = cache().lock() {
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(key);
    }
}

pub(crate) fn validate_composites<'a>(
    sculpt: impl IntoIterator<Item = &'a Sculpt>,
    assets: &Assets,
) -> Result<(), String> {
    for texture in sculpt.into_iter().flat_map(Sculpt::texture_references) {
        let Some(stack) = &texture.layers else {
            continue;
        };
        let key = stack_key(texture, stack);
        if cache().lock().is_ok_and(|cache| cache.contains(&key)) {
            continue;
        }
        if direct_layer(stack).is_some_and(|layer| layer.asset == texture.asset) {
            cache_insert(key);
            continue;
        }
        let expected = composite(assets, texture.width, texture.height, stack)?;
        let image = assets
            .image(&texture.asset)
            .ok_or("missing flattened Sculpt texture")?;
        if decode_texture_png(&image.png)? != expected {
            return Err("Sculpt flattened texture does not match its layers".into());
        }
        cache_insert(key);
    }
    Ok(())
}

fn composite(assets: &Assets, width: u32, height: u32, stack: &[Layer]) -> Result<Vec<u8>, String> {
    if let Some(layer) = direct_layer(stack) {
        let image = assets
            .image(&layer.asset)
            .ok_or("missing Sculpt texture layer asset")?;
        return decode_texture_png(&image.png);
    }
    if visible_layers(stack).next().is_none() {
        return Ok(vec![0; pixel_count(width, height) as usize * 4]);
    }
    let mut result = vec![[0.0_f32; 4]; pixel_count(width, height) as usize];
    static LINEAR: OnceLock<[f32; 256]> = OnceLock::new();
    let linear = LINEAR.get_or_init(|| {
        std::array::from_fn(|i| {
            let x = i as f64 / 255.0;
            (if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }) as f32
        })
    });
    for layer in visible_layers(stack) {
        let (opacity, blend) = layer.effective_mix(MixChannel::BaseColor);
        let image = assets
            .image(&layer.asset)
            .ok_or("missing Sculpt texture layer asset")?;
        if (image.width, image.height) != (width, height) {
            return Err("Sculpt texture layer dimensions do not match its slot".into());
        }
        let pixels = decode_texture_png(&image.png)?;
        let mask = layer.mask_enabled();
        let mask_pixels = mask
            .map(|mask| {
                let image = assets
                    .image(&mask.asset)
                    .ok_or("missing packed texture mask image")?;
                if (image.width, image.height) != (width, height) {
                    return Err("Sculpt texture mask dimensions do not match its slot".into());
                }
                decode_texture_png(&image.png)
            })
            .transpose()?;
        for (index, (dst, src)) in result.iter_mut().zip(pixels.chunks_exact(4)).enumerate() {
            let mut sa = f32::from(src[3]) * (opacity as f32 / 255.0);
            if let (Some(mask), Some(samples)) = (mask, &mask_pixels) {
                let offset = index * 4;
                sa *= f32::from(mask.amount(&samples[offset..offset + 4])) / 65535.0;
            }
            if sa == 0.0 {
                continue;
            }
            let da = dst[3];
            let alpha = sa + da * (1.0 - sa);
            for i in 0..3 {
                let s = linear[src[i] as usize];
                let d = dst[i];
                dst[i] = match blend {
                    Blend::Normal => s * sa + d * (1.0 - sa),
                    Blend::Multiply => s * sa * (1.0 - da) + d * (1.0 - sa) + s * d * sa,
                    Blend::Screen => s * sa + d - s * d * sa,
                    Blend::Add => (d + s * sa).min(alpha),
                };
            }
            dst[3] = alpha;
        }
    }
    let mut bytes = Vec::with_capacity(result.len() * 4);
    for [r, g, b, a] in result {
        let alpha = (a * 255.0).round() as u8;
        let rgb = [r, g, b].map(|c| {
            if alpha == 0 {
                return 0;
            }
            let x = f64::from((c / a).clamp(0.0, 1.0));
            let s = if x <= 0.0031308 {
                12.92 * x
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            };
            (s * 255.0).round() as u8
        });
        bytes.extend(rgb);
        bytes.push(alpha);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn setup() -> Document {
        let mut doc = Document::from_obj(super::super::tests::CROSS).unwrap();
        doc.edit(&[json!({"op":"create_texture","material":"A","tile":1001,"width":1,"height":1,"background":"#0000ff"})]).unwrap();
        doc
    }

    fn pixels(doc: &Document) -> Vec<u8> {
        decode_texture_png(doc.texture_png("A", 1001).unwrap()).unwrap()
    }

    #[test]
    fn stroke_layers_composite_in_linear_light_and_flatten() {
        let mut doc = setup();
        doc.edit(&[
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"art"}),
            json!({"op":"paint_texture","material":"A","tile":1001,"layer":"art","points":[[0.5,0.5]],"color":"#ff0000","size":1}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"art","opacity":0.5}),
        ]).unwrap();
        assert_eq!(pixels(&doc), [188, 0, 188, 255]);
        let state = doc.inspect();
        assert_eq!(state["sculpt"]["textures"][0]["layers"][0]["id"], "base");
        assert_eq!(state["sculpt"]["textures"][0]["layers"][1]["id"], "art");
        doc.edit(&[json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"art","blend":"multiply"})]).unwrap();
        assert_eq!(pixels(&doc), [0, 0, 188, 255]);
        doc.edit(&[json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"art","blend":"screen"})]).unwrap();
        assert_eq!(pixels(&doc), [188, 0, 255, 255]);
        doc.edit(&[json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"art","blend":"add"})]).unwrap();
        assert_eq!(pixels(&doc), [188, 0, 255, 255]);
        let red = state["sculpt"]["textures"][0]["layers"][1]["asset"]
            .as_str()
            .unwrap();
        assert!(doc.asset_png(red).is_some());
        doc.edit(&[json!({"op":"flatten_texture","material":"A","tile":1001})])
            .unwrap();
        assert!(
            doc.inspect()["sculpt"]["textures"][0]
                .get("layers")
                .is_none()
        );
        assert_eq!(pixels(&doc), [188, 0, 255, 255]);
        assert!(doc.asset_png(red).is_none());
    }

    #[test]
    fn stack_changes_preserve_order_and_reject_hidden_paint_atomically() {
        let mut doc = setup();
        doc.edit(&[
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"red","background":"#ff0000"}),
            json!({"op":"duplicate_texture_layer","material":"A","tile":1001,"layer":"red","new_layer":"copy"}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"base","index":2}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"red","visible":false}),
        ]).unwrap();
        assert_eq!(pixels(&doc), [0, 0, 255, 255]);
        let stable = doc.inspect();
        for invalid in [
            json!({"op":"paint_texture","material":"A","tile":1001,"points":[[0.5,0.5]],"size":1}),
            json!({"op":"paint_texture","material":"A","tile":1001,"layer":"red","points":[[0.5,0.5]],"size":1}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"base","opacity":1.01}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"copy","index":3}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"remove_texture_layer","material":"A","tile":1001,"layer":"base"}),
                    invalid
                ])
                .is_err()
            );
            assert_eq!(doc.inspect(), stable);
        }
        let state = serde_json::to_value(&doc).unwrap();
        let doc: Document = serde_json::from_value(state.clone()).unwrap();
        assert_eq!(doc.inspect(), stable);
        let mut corrupted = state;
        let slot = &mut corrupted["sculpt"]["textures"][0];
        slot["layers"][1]["opacity"] = json!(0);
        slot["layers"][2]["visible"] = json!(false);
        assert!(
            serde_json::from_value::<Document>(corrupted)
                .unwrap_err()
                .to_string()
                .contains("does not match")
        );
    }

    #[test]
    fn stacked_assets_retain_photo_pool_users_and_undo_reopens() {
        let directory =
            std::env::temp_dir().join(format!("liris-texture-layers-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let file = crate::ProjectFile::new(directory.join("layers.json"));
        let mut doc = setup();
        doc.edit(&[
            json!({"op":"add_raster","id":"photo","width":1,"height":1,"background":"#0000ff"}),
        ])
        .unwrap();
        let blue = doc.inspect()["layers"][0]["raster"]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        file.create(doc).unwrap();
        let edit =
            |ops: Vec<Value>| crate::ProjectEdit::Batch(crate::EditBatch::try_from(ops).unwrap());
        file.update(Some(0),edit(vec![json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"red","background":"#ff0000"})])).unwrap();
        assert!(
            file.update(
                Some(0),
                edit(vec![
                    json!({"op":"flatten_texture","material":"A","tile":1001})
                ])
            )
            .is_err()
        );
        let snapshot = file
            .update(
                Some(1),
                edit(vec![
                    json!({"op":"flatten_texture","material":"A","tile":1001}),
                ]),
            )
            .unwrap();
        assert!(snapshot.document.asset_png(&blue).is_some());
        assert_eq!(pixels(&file.read().unwrap().document), [255, 0, 0, 255]);
        let snapshot = file.update(Some(2), crate::ProjectEdit::Undo).unwrap();
        assert_eq!(
            snapshot.document.inspect()["sculpt"]["textures"][0]["layers"][1]["id"],
            "red"
        );
        let snapshot = file.update(Some(3), crate::ProjectEdit::Redo).unwrap();
        assert!(
            snapshot.document.inspect()["sculpt"]["textures"][0]
                .get("layers")
                .is_none()
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
