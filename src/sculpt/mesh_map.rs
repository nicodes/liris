use std::{collections::HashSet, io::Cursor};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::{
    Document, Sculpt,
    texture::{SCULPT_TEXTURE_MAX_PIXELS, validate_slot_name},
};
use crate::{
    bounded_output::LimitedOutput,
    raster::{Assets, Image, decode_texture_png, digest, encode_image, pixel_count, valid_digest},
};

pub const SCULPT_MESH_MAP_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const SCULPT_MESH_MAP_MAX_DIMENSION: u32 = 1024;
pub const SCULPT_MESH_MAP_MAX_COUNT: usize = 32;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SculptMeshMap {
    Normal,
    AmbientOcclusion,
}

impl SculptMeshMap {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "normal" => Ok(Self::Normal),
            "ambient-occlusion" => Ok(Self::AmbientOcclusion),
            _ => Err("Sculpt mesh map must be normal or ambient-occlusion".into()),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::AmbientOcclusion => "ambient-occlusion",
        }
    }

    fn color(self) -> png::ColorType {
        match self {
            Self::Normal => png::ColorType::Rgb,
            Self::AmbientOcclusion => png::ColorType::Grayscale,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MeshMap {
    pub(super) material: String,
    pub(super) tile: u32,
    pub(super) map: SculptMeshMap,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) asset: String,
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) low_asset: Option<String>,
}

pub(super) fn deserialize_maps<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<MeshMap>, D::Error> {
    struct Maps;
    impl<'de> de::Visitor<'de> for Maps {
        type Value = Vec<MeshMap>;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a bounded list of Sculpt mesh maps")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> Result<Self::Value, A::Error> {
            let mut maps = Vec::new();
            while maps.len() < SCULPT_MESH_MAP_MAX_COUNT {
                let Some(map) = sequence.next_element()? else {
                    return Ok(maps);
                };
                maps.push(map);
            }
            if sequence.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("too many Sculpt mesh maps"));
            }
            Ok(maps)
        }
    }
    deserializer.deserialize_seq(Maps)
}

pub struct MeshMapPlacement {
    slot: MeshMap,
    high: Image,
    low: Option<Image>,
}

impl MeshMapPlacement {
    pub(crate) fn new(
        bytes: &[u8],
        material: &str,
        tile: u32,
        map: SculptMeshMap,
    ) -> Result<Self, String> {
        validate_slot_name(material, tile)?;
        let (width, height, samples) = read_png(bytes, map)?;
        let (high, low) = if map == SculptMeshMap::Normal {
            let mut high = Vec::with_capacity(samples.len() / 3 * 4);
            let mut low = Vec::with_capacity(high.capacity());
            for pixel in samples.chunks_exact(3) {
                let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u16::to_be_bytes);
                high.extend([r[0], g[0], b[0], 255]);
                low.extend([r[1], g[1], b[1], 255]);
            }
            let same = high == low;
            let high = encode_image(width, height, high)?;
            let low = if same {
                high.clone()
            } else {
                encode_image(width, height, low)?
            };
            (high, Some(low))
        } else {
            let mut packed = Vec::with_capacity(samples.len() * 4);
            for sample in samples {
                let [high, low] = sample.to_be_bytes();
                packed.extend([high, low, 0, 255]);
            }
            (encode_image(width, height, packed)?, None)
        };
        let slot = MeshMap {
            material: material.into(),
            tile,
            map,
            width,
            height,
            asset: digest(&high.png),
            low_asset: low.as_ref().map(|image| digest(&image.png)),
        };
        Ok(Self { slot, high, low })
    }
}

impl MeshMap {
    pub(super) fn references(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        std::iter::once(self.asset.as_str())
            .chain(self.low_asset.as_deref())
            .map(|asset| (asset, self.width, self.height))
    }

    fn cost(&self) -> u64 {
        pixel_count(self.width, self.height) * (1 + u64::from(self.low_asset.is_some()))
    }

    // The stored PNGs are byte containers. RGB in both images is meaningful
    // for normal maps, and RG of the first is meaningful for occlusion.
    pub(super) fn samples(&self, assets: &Assets) -> Result<Vec<u16>, String> {
        let decode = |key: &str| {
            let image = assets
                .image(key)
                .ok_or_else(|| format!("missing Sculpt mesh map asset {key:?}"))?;
            if (self.width, self.height) != (image.width, image.height) {
                return Err("Sculpt mesh map dimensions do not match its asset".into());
            }
            decode_texture_png(&image.png)
        };
        let high = decode(&self.asset)?;
        if let Some(key) = &self.low_asset {
            let low = (key != &self.asset).then(|| decode(key)).transpose()?;
            return Ok(high
                .chunks_exact(4)
                .zip(low.as_deref().unwrap_or(&high).chunks_exact(4))
                .flat_map(|(hi, lo)| {
                    std::array::from_fn::<_, 3, _>(|channel| {
                        u16::from_be_bytes([hi[channel], lo[channel]])
                    })
                })
                .collect());
        }
        Ok(high
            .chunks_exact(4)
            .map(|pixel| u16::from_be_bytes([pixel[0], pixel[1]]))
            .collect())
    }
}

impl Sculpt {
    pub(super) fn mesh_map_pixels(&self) -> u64 {
        self.mesh_maps.iter().map(MeshMap::cost).sum()
    }

    pub(super) fn validate_mesh_maps(&self) -> Result<(), String> {
        if self.mesh_maps.len() > SCULPT_MESH_MAP_MAX_COUNT {
            return Err(format!(
                "Sculpt supports at most {SCULPT_MESH_MAP_MAX_COUNT} assigned mesh maps"
            ));
        }
        let mut keys = HashSet::new();
        for slot in &self.mesh_maps {
            self.require_slot(&slot.material, slot.tile)?;
            validate_dimensions(slot.width, slot.height)?;
            if !keys.insert((&slot.material, slot.tile, slot.map)) {
                return Err("duplicate Sculpt mesh map slot".into());
            }
            if slot.low_asset.is_some() != (slot.map == SculptMeshMap::Normal)
                || !valid_digest(&slot.asset)
                || slot
                    .low_asset
                    .as_deref()
                    .is_some_and(|id| !valid_digest(id))
            {
                return Err("invalid Sculpt mesh map asset references".into());
            }
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn apply_mesh_map(&mut self, placement: MeshMapPlacement) -> Result<(), String> {
        let sculpt = self.sculpt.as_mut().ok_or("document has no Sculpt mesh")?;
        let MeshMapPlacement { slot, high, low } = placement;
        sculpt.require_slot(&slot.material, slot.tile)?;
        let index = sculpt.mesh_maps.iter().position(|old| {
            old.material == slot.material && old.tile == slot.tile && old.map == slot.map
        });
        let previous = index.map_or(0, |index| sculpt.mesh_maps[index].cost());
        let color_pixels: u64 = sculpt
            .textures
            .iter()
            .map(super::texture::Texture::pixel_cost)
            .sum();
        if color_pixels + sculpt.mesh_map_pixels() - previous + slot.cost()
            > SCULPT_TEXTURE_MAX_PIXELS
        {
            return Err(format!(
                "Sculpt textures and mesh maps exceed the {SCULPT_TEXTURE_MAX_PIXELS} decoded pixel budget"
            ));
        }
        if index.is_none() && sculpt.mesh_maps.len() == SCULPT_MESH_MAP_MAX_COUNT {
            return Err(format!(
                "Sculpt supports at most {SCULPT_MESH_MAP_MAX_COUNT} assigned mesh maps"
            ));
        }
        self.assets.insert(slot.asset.clone(), high);
        if let Some((key, image)) = slot.low_asset.clone().zip(low) {
            self.assets.insert(key, image);
        }
        if let Some(index) = index {
            sculpt.mesh_maps[index] = slot;
        } else {
            sculpt.mesh_maps.push(slot);
            sculpt
                .mesh_maps
                .sort_by(|a, b| (&a.material, a.tile, a.map).cmp(&(&b.material, b.tile, b.map)));
        }
        self.refresh_texture_assets()
    }

    pub(crate) fn remove_mesh_map(
        &mut self,
        material: &str,
        tile: u32,
        map: SculptMeshMap,
    ) -> Result<(), String> {
        let sculpt = self.sculpt.as_mut().ok_or("document has no Sculpt mesh")?;
        sculpt.require_slot(material, tile)?;
        let index = sculpt
            .mesh_maps
            .iter()
            .position(|slot| slot.material == material && slot.tile == tile && slot.map == map)
            .ok_or_else(|| missing(material, tile, map))?;
        sculpt.mesh_maps.remove(index);
        self.refresh_texture_assets()
    }

    /// Exports the assigned map as a linear 16-bit PNG.
    pub fn mesh_map_png(
        &self,
        material: &str,
        tile: u32,
        map: SculptMeshMap,
    ) -> Result<Vec<u8>, String> {
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        sculpt.require_slot(material, tile)?;
        let slot = sculpt
            .mesh_maps
            .iter()
            .find(|slot| slot.material == material && slot.tile == tile && slot.map == map)
            .ok_or_else(|| missing(material, tile, map))?;
        let data: Vec<_> = slot
            .samples(&self.assets)?
            .into_iter()
            .flat_map(u16::to_be_bytes)
            .collect();
        let mut out = LimitedOutput::new(SCULPT_MESH_MAP_MAX_BYTES as u64, "Sculpt mesh map");
        let mut encoder = png::Encoder::new(&mut out, slot.width, slot.height);
        encoder.set_color(map.color());
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().map_err(png_error)?;
        writer.write_image_data(&data).map_err(png_error)?;
        writer.finish().map_err(png_error)?;
        Ok(out.bytes)
    }
}

fn missing(material: &str, tile: u32, map: SculptMeshMap) -> String {
    format!(
        "no Sculpt mesh map {} for material {material:?} tile {tile}",
        map.as_str()
    )
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), String> {
    if !(1..=SCULPT_MESH_MAP_MAX_DIMENSION).contains(&width)
        || !(1..=SCULPT_MESH_MAP_MAX_DIMENSION).contains(&height)
    {
        return Err(format!(
            "Sculpt mesh map dimensions must be 1..={SCULPT_MESH_MAP_MAX_DIMENSION}"
        ));
    }
    Ok(())
}

fn read_png(bytes: &[u8], map: SculptMeshMap) -> Result<(u32, u32, Vec<u16>), String> {
    check_chunks(bytes)?;
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: SCULPT_MESH_MAP_MAX_BYTES,
        },
    );
    let info = decoder.read_header_info().map_err(png_error)?;
    validate_dimensions(info.width, info.height)?;
    if info.interlaced
        || info.color_type != map.color()
        || !matches!(
            info.bit_depth,
            png::BitDepth::Eight | png::BitDepth::Sixteen
        )
    {
        return Err(format!(
            "Sculpt {} map requires a noninterlaced 8-bit or 16-bit linear {:?} PNG",
            map.as_str(),
            map.color()
        ));
    }
    let mut reader = decoder.read_info().map_err(png_error)?;
    let mut data = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("oversized Sculpt mesh map PNG")?
    ];
    let frame = reader.next_frame(&mut data).map_err(png_error)?;
    reader.finish().map_err(png_error)?;
    let samples = if frame.bit_depth == png::BitDepth::Eight {
        data.into_iter()
            .map(|sample| u16::from(sample) * 257)
            .collect()
    } else {
        data.chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect()
    };
    Ok((frame.width, frame.height, samples))
}

fn check_chunks(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > SCULPT_MESH_MAP_MAX_BYTES {
        return Err("Sculpt mesh map PNG exceeds the 8 MiB byte limit".into());
    }
    let mut data = bytes
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or("invalid Sculpt mesh map PNG signature")?;
    let mut linear = false;
    while data.len() >= 12 {
        let size = u32::from_be_bytes(data[..4].try_into().expect("chunk header")) as usize;
        if size > data.len() - 12 {
            return Err("invalid Sculpt mesh map PNG chunk length".into());
        }
        let kind = &data[4..8];
        let payload = &data[8..8 + size];
        data = &data[size + 12..];
        match kind {
            b"IHDR" | b"IDAT" => {}
            b"IEND" if size == 0 && data.is_empty() => return Ok(()),
            b"gAMA" if !linear && payload == 100_000_u32.to_be_bytes() => linear = true,
            _ => return Err("Sculpt mesh map PNG must contain only linear image data".into()),
        }
    }
    Err("Sculpt mesh map PNG has no complete IEND chunk".into())
}

fn png_error(error: impl std::fmt::Display) -> String {
    format!("invalid Sculpt mesh map PNG: {error}")
}

#[cfg(test)]
mod tests;
