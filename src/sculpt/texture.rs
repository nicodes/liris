use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Document, Sculpt, obj};
use crate::raster::{
    Image, MAX_RASTER_EDIT_PIXELS, TextureStroke, blank_fill, digest, encode_image,
    normalize_texture_png, pixel_count, valid_digest,
};

mod layers;
pub use layers::DECAL_SOURCE_MAX_BYTES;
pub(in crate::sculpt) use layers::PickChannel;
pub use layers::SCULPT_TEXTURE_MAX_LAYERS;
pub(crate) use layers::TextureChannelMixEdit;
pub use layers::TextureLayerPoint;
pub(crate) use layers::{
    AddTextureLayer, AddTextureMask, Channel, CopyTextureMask, DuplicateTextureLayer,
    FillTextureChannel, ImportTextureMask, MaskEdit, SetTextureLayer, SetTextureMask,
    validate_composites,
};
pub(crate) use layers::{TextureDecalEdit, TextureStackEdit};

/// Maximum width or height of a Sculpt texture.
pub const SCULPT_TEXTURE_MAX_DIMENSION: u32 = 4096;
/// Largest UDIM tile supported by Sculpt UV coordinates.
pub const SCULPT_TEXTURE_MAX_TILE: u32 = 10_001_000;
/// Maximum number of assigned material textures in one document.
pub const SCULPT_TEXTURE_MAX_COUNT: usize = 64;
/// Maximum combined decoded pixels in assigned material textures.
pub const SCULPT_TEXTURE_MAX_PIXELS: u64 = 33_554_432;

/// Checks whether a name can be represented as an exact Sculpt material label.
pub fn is_valid_sculpt_material_name(material: &str) -> bool {
    obj::material_name_valid(material)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Texture {
    pub(crate) material: String,
    pub(crate) tile: u32,
    pub(crate) asset: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    #[serde(
        default,
        deserialize_with = "layers::deserialize_stack",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) layers: Option<Vec<layers::Layer>>,
}

/// Prepared normalized texture assignment for one material and UDIM tile.
pub struct TexturePlacement {
    texture: Texture,
    image: Image,
    planes: Vec<(String, Image)>,
}

impl TexturePlacement {
    pub(crate) fn new(bytes: &[u8], material: &str, tile: u32) -> Result<Self, String> {
        validate_slot_name(material, tile)?;
        let image = normalize_texture_png(bytes)?;
        Ok(Self::from_image(image, material.to_owned(), tile))
    }

    pub(super) fn from_image(image: Image, material: String, tile: u32) -> Self {
        let texture = Texture {
            material,
            tile,
            asset: digest(&image.png),
            width: image.width,
            height: image.height,
            layers: None,
        };
        Self {
            texture,
            image,
            planes: Vec::new(),
        }
    }
    pub(super) fn from_pbr(image: Image, planes: [Image; 2], material: String, tile: u32) -> Self {
        let mut placement = Self::from_image(image, material, tile);
        let [roughness, metallic] = planes.map(|image| (digest(&image.png), image));
        placement.texture.layers = Some(vec![layers::Layer::from_pbr(
            placement.texture.asset.clone(),
            roughness.0.clone(),
            metallic.0.clone(),
        )]);
        placement.planes = vec![roughness, metallic];
        placement
    }
}

/// Decoded pixels of a set of textures. Materials that use the same picture
/// without layers share its pixels.
pub(super) fn texture_pixels<'a>(textures: impl IntoIterator<Item = &'a Texture>) -> u64 {
    let mut shared = HashSet::new();
    textures
        .into_iter()
        .filter(|texture| texture.layers.is_some() || shared.insert(&texture.asset))
        .map(Texture::pixel_cost)
        .sum()
}

pub(super) fn validate_slot_name(material: &str, tile: u32) -> Result<(), String> {
    if !is_valid_sculpt_material_name(material) {
        return Err("invalid Sculpt material name".into());
    }
    if !(1001..=SCULPT_TEXTURE_MAX_TILE).contains(&tile) {
        return Err(format!(
            "Sculpt texture tile must be between 1001 and {SCULPT_TEXTURE_MAX_TILE}"
        ));
    }
    Ok(())
}

impl Sculpt {
    pub(crate) fn texture_references(&self) -> &[Texture] {
        &self.textures
    }

    pub(crate) fn texture_assets(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.textures
            .iter()
            .flat_map(|texture| {
                std::iter::once(texture.asset.as_str())
                    .chain(
                        texture
                            .layers
                            .iter()
                            .flatten()
                            .flat_map(layers::Layer::assets),
                    )
                    .map(|asset| (asset, texture.width, texture.height))
                    .chain(texture.layers.iter().flatten().filter_map(|layer| {
                        layer.decal.as_ref().map(|decal| decal.source_reference())
                    }))
            })
            .chain(
                self.mesh_maps
                    .iter()
                    .flat_map(super::mesh_map::MeshMap::references),
            )
    }

    pub(super) fn require_slot(&self, material: &str, tile: u32) -> Result<(), String> {
        validate_slot_name(material, tile)?;
        let index = self
            .summary
            .materials
            .iter()
            .position(|name| name == material)
            .ok_or_else(|| format!("unknown Sculpt material {material:?}"))?;
        if tile == 1001 && self.surface(material).wrap.is_some() {
            return Ok(());
        }
        let tiles = self
            .material_tiles
            .as_ref()
            .and_then(|materials| materials.get(index));
        if tiles.is_none_or(|tiles| tiles.binary_search(&tile).is_err()) {
            return Err(format!(
                "Sculpt material {material:?} does not occupy tile {tile}"
            ));
        }
        Ok(())
    }

    pub(super) fn validate_textures(&self) -> Result<(), String> {
        if self.textures.len() > SCULPT_TEXTURE_MAX_COUNT {
            return Err(format!(
                "Sculpt supports at most {SCULPT_TEXTURE_MAX_COUNT} textures"
            ));
        }
        let mut slots = HashSet::new();
        self.validate_mesh_maps()?;
        let pixels = self.mesh_map_pixels() + texture_pixels(&self.textures);
        for texture in &self.textures {
            self.require_slot(&texture.material, texture.tile)?;
            validate_texture_dimensions(texture.width, texture.height)?;
            if !valid_digest(&texture.asset) {
                return Err("invalid Sculpt texture asset digest".into());
            }
            if !slots.insert((texture.material.as_str(), texture.tile)) {
                return Err("duplicate Sculpt texture slot".into());
            }
            texture.validate_layers()?;
            self.validate_decal_dependency(texture)?;
        }
        if pixels > SCULPT_TEXTURE_MAX_PIXELS {
            return Err(format!(
                "Sculpt textures exceed the {SCULPT_TEXTURE_MAX_PIXELS} decoded pixel budget"
            ));
        }
        Ok(())
    }

    pub(super) fn has_texture_decals(&self) -> bool {
        self.textures
            .iter()
            .flat_map(|texture| texture.layers.iter().flatten())
            .any(|layer| layer.decal.is_some())
    }

    pub(crate) fn validate_decal_dependencies(&self) -> Result<(), String> {
        for texture in &self.textures {
            self.validate_decal_dependency(texture)?;
        }
        Ok(())
    }

    fn validate_decal_dependency(&self, texture: &Texture) -> Result<(), String> {
        for decal in texture
            .layers
            .iter()
            .flatten()
            .filter_map(|layer| layer.decal.as_ref())
        {
            if decal.mesh() != self.asset
                || !self.modifiers.is_empty()
                || self.rig.is_some()
                || self.organic.is_some()
            {
                return Err("remove or flatten the retained decal before changing its base mesh, UVs, modifiers, or rig".into());
            }
        }
        Ok(())
    }

    fn texture_index(&self, material: &str, tile: u32) -> Option<usize> {
        self.textures
            .iter()
            .position(|texture| texture.material == material && texture.tile == tile)
    }
}

pub(crate) fn validate_texture_dimensions(width: u32, height: u32) -> Result<(), String> {
    if !(1..=SCULPT_TEXTURE_MAX_DIMENSION).contains(&width)
        || !(1..=SCULPT_TEXTURE_MAX_DIMENSION).contains(&height)
    {
        return Err(format!(
            "Sculpt texture dimensions must be between 1 and {SCULPT_TEXTURE_MAX_DIMENSION}"
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateTexture {
    material: String,
    tile: u32,
    width: u32,
    height: u32,
    #[serde(default, deserialize_with = "crate::present")]
    background: Option<String>,
}

impl Document {
    /// Returns the normalized PNG for one assigned Sculpt material and tile.
    pub fn texture_png(&self, material: &str, tile: u32) -> Result<&[u8], String> {
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        sculpt.require_slot(material, tile)?;
        let texture = sculpt
            .texture_index(material, tile)
            .map(|index| &sculpt.textures[index])
            .ok_or_else(|| format!("no Sculpt texture for material {material:?} tile {tile}"))?;
        self.asset_png(&texture.asset)
            .ok_or_else(|| format!("missing Sculpt texture asset {:?}", texture.asset))
    }

    pub(crate) fn apply_texture(&mut self, placement: TexturePlacement) -> Result<(), String> {
        let sculpt = self.sculpt.as_mut().ok_or("document has no Sculpt mesh")?;
        let TexturePlacement {
            texture,
            image,
            planes,
        } = placement;
        sculpt.require_slot(&texture.material, texture.tile)?;
        let asset = texture.asset.clone();
        if let Some(index) = sculpt.texture_index(&texture.material, texture.tile) {
            if sculpt.textures[index].layers.is_some() {
                return Err("flatten or remove the layered texture before replacing it".into());
            }
            sculpt.textures[index] = texture;
        } else {
            sculpt.textures.push(texture);
            sculpt
                .textures
                .sort_by(|a, b| (&a.material, a.tile).cmp(&(&b.material, b.tile)));
        }
        sculpt.validate_textures()?;
        self.assets.insert(asset, image);
        for (digest, plane) in planes {
            self.assets.insert(digest, plane);
        }
        self.refresh_texture_assets()
    }

    pub(super) fn refresh_texture_assets(&mut self) -> Result<(), String> {
        self.refresh_raster_assets()?;
        if !self.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
        }
        Ok(())
    }

    pub(crate) fn create_texture(
        &mut self,
        args: CreateTexture,
        work: &mut u64,
    ) -> Result<(), String> {
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        sculpt.require_slot(&args.material, args.tile)?;
        if sculpt.texture_index(&args.material, args.tile).is_some() {
            return Err(format!(
                "Sculpt texture slot for material {:?} tile {} is already occupied",
                args.material, args.tile,
            ));
        }
        validate_texture_dimensions(args.width, args.height)?;
        let pixels = pixel_count(args.width, args.height);
        if sculpt.textures.len() >= SCULPT_TEXTURE_MAX_COUNT {
            return Err(format!(
                "Sculpt supports at most {SCULPT_TEXTURE_MAX_COUNT} textures"
            ));
        }
        if pixels + sculpt.mesh_map_pixels() + texture_pixels(&sculpt.textures)
            > SCULPT_TEXTURE_MAX_PIXELS
        {
            return Err(format!(
                "Sculpt textures exceed the {SCULPT_TEXTURE_MAX_PIXELS} decoded pixel budget"
            ));
        }
        let color = blank_fill(args.background.as_deref().unwrap_or("transparent"))
            .map_err(|_| "texture background must be transparent or #RRGGBB")?;
        if *work + pixels > MAX_RASTER_EDIT_PIXELS {
            return Err("Sculpt texture creation exceeds the raster pixel work limit".into());
        }
        *work += pixels;
        let rgba = color.repeat(pixels as usize);
        let image = encode_image(args.width, args.height, rgba)?;
        self.apply_texture(TexturePlacement::from_image(
            image,
            args.material,
            args.tile,
        ))
    }

    pub(crate) fn paint_texture(
        &mut self,
        stroke: TextureStroke,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(&stroke.material, stroke.tile)?;
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        let source = texture.paint_source(stroke.layer.as_deref())?;
        let image = self
            .assets
            .image(source)
            .ok_or("missing Sculpt texture asset")?;
        if let Some(painted) = stroke.painted_image(image, work)? {
            self.update_texture_paint(index, stroke.layer.as_deref(), painted, work)?;
        }
        Ok(())
    }

    pub(crate) fn remove_texture(&mut self, material: &str, tile: u32) -> Result<(), String> {
        let sculpt = self.sculpt.as_mut().ok_or("document has no Sculpt mesh")?;
        sculpt.require_slot(material, tile)?;
        let index = sculpt
            .texture_index(material, tile)
            .ok_or_else(|| format!("no Sculpt texture for material {material:?} tile {tile}"))?;
        sculpt.textures.remove(index);
        self.refresh_texture_assets()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::png_render::encode_png;

    pub(crate) const CROSS: &[u8] = b"v -2 -2 0\nv 2 -2 0\nv 2 2 0\nv -2 2 0\nvt 0 0\nvt 2 0\nvt 2 1\nvt 0 1\nusemtl A\nf 1/1 2/2 3/3 4/4\n";

    fn texel(pixel: [u8; 4]) -> Vec<u8> {
        encode_png(1, 1, pixel.to_vec()).unwrap()
    }

    #[test]
    fn linked_textures_restore_shared_coverage_and_reject_corrupt_metadata() {
        let mut doc = Document::from_obj(CROSS).unwrap();
        assert_eq!(
            doc.inspect()["sculpt"]["material_tiles"],
            json!([[1001, 1002]])
        );
        let first = texel([255, 0, 0, 255]);
        let second = texel([0, 64, 255, 255]);
        doc.apply_texture(TexturePlacement::new(&first, "A", 1001).unwrap())
            .unwrap();
        doc.apply_texture(TexturePlacement::new(&second, "A", 1002).unwrap())
            .unwrap();
        assert_eq!(doc.texture_png("A", 1001).unwrap(), first);
        assert_eq!(doc.texture_png("A", 1002).unwrap(), second);
        assert!(doc.texture_png("a", 1001).is_err());
        assert!(doc.texture_png("A", 1003).is_err());

        let saved = serde_json::to_value(&doc).unwrap();
        assert!(saved["sculpt"].get("material_tiles").is_none());
        let restored: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(restored.inspect(), doc.inspect());
        assert_eq!(restored.texture_png("A", 1002).unwrap(), second);
        for (key, invalid) in [
            ("material", json!("B")),
            ("tile", json!(1003)),
            ("width", json!(2)),
            ("asset", Value::String("0".repeat(64))),
        ] {
            let mut corrupt = saved.clone();
            corrupt["sculpt"]["textures"][0][key] = invalid;
            assert!(serde_json::from_value::<Document>(corrupt).is_err());
        }
        let mut corrupt = saved.clone();
        corrupt["sculpt"]["textures"][1] = corrupt["sculpt"]["textures"][0].clone();
        assert!(serde_json::from_value::<Document>(corrupt).is_err());
        let mut corrupt = saved;
        corrupt["sculpt"]["material_tiles"] = json!([[1001, 1002, 1003]]);
        assert!(serde_json::from_value::<Document>(corrupt).is_err());

        let asset = doc.inspect()["sculpt"]["textures"][0]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        doc.edit(&[json!({"op":"remove_texture","material":"A","tile":1001})])
            .unwrap();
        assert!(doc.texture_png("A", 1001).is_err());
        assert!(doc.asset_png(&asset).is_none());
        assert_eq!(doc.texture_png("A", 1002).unwrap(), second);
        doc.edit(&[json!({"op":"remove_mesh"})]).unwrap();
        assert!(doc.inspect().get("sculpt").is_none());
        assert!(doc.assets.is_empty());
    }

    #[test]
    fn texture_selection_requires_a_tile_of_the_exact_material() {
        let input = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 2 0\nvt 2 1\nusemtl A\nf 1/1 2/2 3/3\nusemtl B\nf 1/2 2/4 3/5\nusemtl Degenerate\nf 1/2 2/2 3/2\n";
        let mut doc = Document::from_obj(input).unwrap();
        assert_eq!(
            doc.inspect()["sculpt"]["material_tiles"],
            json!([[1001], [1002], [1001]])
        );
        let png = texel([0, 0, 0, 0]);
        for (material, tile) in [
            ("A", 1002),
            ("B", 1001),
            ("Degenerate", 1002),
            ("missing", 1001),
        ] {
            assert!(
                doc.apply_texture(TexturePlacement::new(&png, material, tile).unwrap())
                    .is_err()
            );
        }
        assert!(TexturePlacement::new(b"broken", "A", 1001).is_err());
        assert!(TexturePlacement::new(&png, "A", 0).is_err());
        assert!(TexturePlacement::new(&png, "A\tB", 1001).is_err());
    }

    #[test]
    fn texture_count_and_pixel_budget_apply_per_slot() {
        let mut doc = Document::from_obj(CROSS).unwrap();
        let sculpt = doc.sculpt.as_mut().unwrap();
        let texture = |tile, size| Texture {
            material: "A".into(),
            tile,
            asset: format!("{tile:064}"),
            width: size,
            height: size,
            layers: None,
        };
        let three: Vec<_> = (1001..1004).map(|tile| texture(tile, 4096)).collect();
        assert!(texture_pixels(&three) > SCULPT_TEXTURE_MAX_PIXELS);
        sculpt.textures = (1001..1003).map(|tile| texture(tile, 4096)).collect();
        assert_eq!(texture_pixels(&sculpt.textures), SCULPT_TEXTURE_MAX_PIXELS);
        assert!(sculpt.validate_textures().is_ok());
        // Materials that use one picture share its pixels.
        for texture in &mut sculpt.textures {
            texture.asset = "0".repeat(64);
        }
        assert_eq!(texture_pixels(&sculpt.textures), 4096 * 4096);
        sculpt.textures = (0..=64).map(|tile| texture(1001 + tile, 1)).collect();
        assert!(
            sculpt
                .validate_textures()
                .unwrap_err()
                .contains("at most 64")
        );
        assert!(validate_texture_dimensions(4097, 1).is_err());
    }

    #[test]
    fn texture_brush_matches_linear_light_and_smoothstep_profiles() {
        let mut doc = Document::from_obj(CROSS).unwrap();
        doc.edit(&[
            json!({"op":"create_texture","material":"A","tile":1001,"width":256,"height":256,"background":"#000000"}),
            json!({"op":"paint_texture","material":"A","tile":1001,"points":[[128,128]],"size":25.6,"hardness":0.5,"color":"#ffffff"}),
        ]).unwrap();
        let png = doc.texture_png("A", 1001).unwrap();
        let bytes = crate::raster::decode_texture_png(png).unwrap();
        let row = (128 * 256 + 128) * 4;
        let observed = (0..14).map(|i| bytes[row + i * 4]).collect::<Vec<_>>();
        assert_eq!(
            observed,
            [
                255, 255, 255, 255, 255, 255, 255, 246, 224, 191, 147, 91, 18, 0
            ]
        );
        doc.edit(&[
            json!({"op":"create_texture","material":"A","tile":1002,"width":8,"height":5,"background":"#000000"}),
            json!({"op":"paint_texture","material":"A","tile":1002,"points":[[2.5,1.5,0.5]],"size":1,"pressure":"opacity","color":"#ffffff"}),
        ]).unwrap();
        let bytes = crate::raster::decode_texture_png(doc.texture_png("A", 1002).unwrap()).unwrap();
        assert_eq!(&bytes[40..44], &[188, 188, 188, 255]);
        assert_eq!(&bytes[8..12], &[0, 0, 0, 255]);
        assert_eq!(&bytes[104..108], &[0, 0, 0, 255]);
        doc.edit(&[json!({"op":"paint_texture","material":"A","tile":1002,"points":[[2.5,1.5]],"size":1,"mode":"erase","flow":0.5})]).unwrap();
        let bytes = crate::raster::decode_texture_png(doc.texture_png("A", 1002).unwrap()).unwrap();
        assert_eq!(&bytes[40..44], &[188, 188, 188, 128]);
    }

    #[test]
    fn texture_brush_changes_only_the_target_slot_and_transactions_roll_back() {
        let mut doc = Document::from_obj(CROSS).unwrap();
        let create =
            |tile| json!({"op":"create_texture","material":"A","tile":tile,"width":7,"height":3});
        doc.edit(&[create(1001), create(1002)]).unwrap();
        let blank = doc.texture_png("A", 1002).unwrap().to_owned();
        assert_eq!(doc.texture_png("A", 1001).unwrap(), blank);
        assert_eq!(
            doc.inspect()["sculpt"]["textures"][0]["asset"],
            doc.inspect()["sculpt"]["textures"][1]["asset"]
        );
        let before = doc.inspect();
        let paint = json!({"op":"paint_texture","material":"A","tile":1001,"points":[[1.5,0.5]],"color":"#348cf4","size":1});
        for invalid in [
            create(1002),
            create(1003),
            json!({"op":"paint_texture","material":"A","tile":1002,"points":[]}),
            json!({"op":"paint_texture","material":"A","tile":1002,"points":[[1,1,2]]}),
            json!({"op":"paint_texture","material":"A","tile":1002,"points":[[1,1]],"target":"mask"}),
            json!({"op":"paint_texture","material":"A","tile":1002,"points":[[1,1],[1000000,1]],"size":1}),
        ] {
            assert!(
                doc.edit(&[paint.clone(), invalid.clone()]).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), before);
        }
        doc.edit(std::slice::from_ref(&paint)).unwrap();
        assert_eq!(doc.texture_png("A", 1002).unwrap(), blank);
        let rgba = crate::raster::decode_texture_png(doc.texture_png("A", 1001).unwrap()).unwrap();
        assert_eq!(&rgba[4..8], &[52, 140, 244, 255]);
        assert!(rgba[8..].iter().all(|value| *value == 0));
        let snapshot = doc.inspect();
        doc.edit(&[
            json!({"op":"paint_texture","material":"A","tile":1001,"points":[[-20,-20]],"size":1}),
            json!({"op":"paint_texture","material":"A","tile":1001,"points":[[1.5,0.5]],"size":1,"opacity":0}),
        ]).unwrap();
        assert_eq!(doc.inspect(), snapshot);
        let saved = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(reopened.inspect(), snapshot);
    }

    #[test]
    fn creation_checks_the_texture_budget_before_allocating() {
        let mut doc = Document::from_obj(CROSS).unwrap();
        assert!(
            doc.edit(&[json!({"op":"paint_texture","material":"A","tile":1001,"points":[[1,1]]}),])
                .unwrap_err()
                .contains("no Sculpt texture")
        );
        for invalid in [
            json!({"op":"create_texture","material":"A","tile":1001,"width":4097,"height":1}),
            json!({"op":"create_texture","material":"A","tile":1001,"width":1,"height":0}),
            json!({"op":"create_texture","material":"A","tile":1001,"width":1,"height":1,"background":"#fef"}),
        ] {
            assert!(doc.edit(std::slice::from_ref(&invalid)).is_err());
        }
        // A wide texture with more than Photo's 9M pixels remains paintable.
        doc.edit(&[
            json!({"op":"create_texture","material":"A","tile":1001,"width":4096,"height":2200}),
        ])
        .unwrap();
        doc.edit(&[json!({"op":"paint_texture","material":"A","tile":1001,"points":[[4095.5,2199.5]],"size":1,"color":"#ff0000"})]).unwrap();
        let painted =
            crate::raster::decode_texture_png(doc.texture_png("A", 1001).unwrap()).unwrap();
        assert_eq!(&painted[painted.len() - 4..], &[255, 0, 0, 255]);
        // Layers that hold 21 million pixels leave no room for 16 million more.
        doc.edit(&[
            json!({"op":"remove_texture","material":"A","tile":1001}),
            json!({"op":"create_texture","material":"A","tile":1002,"width":2048,"height":2048}),
        ])
        .unwrap();
        for layer in ["b", "c", "d"] {
            doc.edit(&[json!({"op":"add_texture_layer","material":"A","tile":1002,"layer":layer})])
                .unwrap();
        }
        let before = doc.inspect();
        assert!(doc.edit(&[
            json!({"op":"create_texture","material":"A","tile":1001,"width":4096,"height":4000}),
        ]).unwrap_err().contains("decoded pixel budget"));
        assert_eq!(doc.inspect(), before);
    }
}
