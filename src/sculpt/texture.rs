use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Document, Sculpt, obj};
use crate::raster::{Image, digest, normalize_texture_png, pixel_count, valid_digest};

/// Maximum width or height of a Sculpt texture.
pub const SCULPT_TEXTURE_MAX_DIMENSION: u32 = 4096;
/// Largest UDIM tile supported by Sculpt UV coordinates.
pub const SCULPT_TEXTURE_MAX_TILE: u32 = 10_001_000;
/// Maximum number of assigned material textures in one document.
pub const SCULPT_TEXTURE_MAX_COUNT: usize = 16;
/// Maximum combined decoded pixels in assigned material textures.
pub const SCULPT_TEXTURE_MAX_PIXELS: u64 = 16_777_216;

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
}

/// Prepared normalized texture assignment for one material and UDIM tile.
pub struct TexturePlacement {
    texture: Texture,
    image: Image,
}

impl TexturePlacement {
    pub(crate) fn new(bytes: &[u8], material: &str, tile: u32) -> Result<Self, String> {
        validate_slot_name(material, tile)?;
        let image = normalize_texture_png(bytes)?;
        let texture = Texture {
            material: material.to_owned(),
            tile,
            asset: digest(&image.png),
            width: image.width,
            height: image.height,
        };
        Ok(Self { texture, image })
    }
}

fn validate_slot_name(material: &str, tile: u32) -> Result<(), String> {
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

    fn require_slot(&self, material: &str, tile: u32) -> Result<(), String> {
        validate_slot_name(material, tile)?;
        let index = self
            .summary
            .materials
            .iter()
            .position(|name| name == material)
            .ok_or_else(|| format!("unknown Sculpt material {material:?}"))?;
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
        let mut pixels = 0;
        for texture in &self.textures {
            self.require_slot(&texture.material, texture.tile)?;
            validate_texture_dimensions(texture.width, texture.height)?;
            if !valid_digest(&texture.asset) {
                return Err("invalid Sculpt texture asset digest".into());
            }
            if !slots.insert((texture.material.as_str(), texture.tile)) {
                return Err("duplicate Sculpt texture slot".into());
            }
            pixels += pixel_count(texture.width, texture.height);
        }
        if pixels > SCULPT_TEXTURE_MAX_PIXELS {
            return Err(format!(
                "Sculpt textures exceed the {SCULPT_TEXTURE_MAX_PIXELS} decoded pixel budget"
            ));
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
        let TexturePlacement { texture, image } = placement;
        sculpt.require_slot(&texture.material, texture.tile)?;
        let asset = texture.asset.clone();
        if let Some(index) = sculpt.texture_index(&texture.material, texture.tile) {
            sculpt.textures[index] = texture;
        } else {
            sculpt.textures.push(texture);
            sculpt
                .textures
                .sort_by(|a, b| (&a.material, a.tile).cmp(&(&b.material, b.tile)));
        }
        sculpt.validate_textures()?;
        self.assets.insert(asset, image);
        self.assets = self
            .assets
            .referenced_by(&self.layers, self.sculpt.as_ref())?;
        if !self.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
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
        Ok(())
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
    fn texture_selection_requires_positive_area_for_the_exact_material() {
        let input = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 2 0\nvt 2 1\nusemtl A\nf 1/1 2/2 3/3\nusemtl B\nf 1/2 2/4 3/5\nusemtl Degenerate\nf 1/2 2/2 3/2\n";
        let mut doc = Document::from_obj(input).unwrap();
        assert_eq!(
            doc.inspect()["sculpt"]["material_tiles"],
            json!([[1001], [1002], []])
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
            asset: "0".repeat(64),
            width: size,
            height: size,
        };
        sculpt.textures = vec![texture(1001, 4096), texture(1002, 4096)];
        assert!(
            sculpt
                .validate_textures()
                .unwrap_err()
                .contains("pixel budget")
        );
        sculpt.textures = vec![texture(1001, 4096)];
        assert!(sculpt.validate_textures().is_ok());
        sculpt.textures = (0..=16).map(|tile| texture(1001 + tile, 1)).collect();
        assert!(
            sculpt
                .validate_textures()
                .unwrap_err()
                .contains("at most 16")
        );
        assert!(validate_texture_dimensions(4097, 1).is_err());
    }
}
