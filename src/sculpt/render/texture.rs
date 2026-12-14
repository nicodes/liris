use std::collections::HashMap;

use super::super::{Document, EvaluatedMesh, Point, Uv, texture::Texture};
use crate::raster::decode_texture_png;

#[derive(Default)]
pub(super) struct Sampler {
    images: Vec<Image>,
    slots: Vec<Vec<(u32, usize)>>,
}

pub(in crate::sculpt) struct Image {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Sampler {
    pub(super) fn load(document: &Document, mesh: &EvaluatedMesh<'_>) -> Result<Self, String> {
        let mut sampler = Self::default();
        let Some(sculpt) = document.sculpt.as_ref() else {
            return Ok(sampler);
        };
        if sculpt.textures.is_empty() {
            return Ok(sampler);
        }
        sampler.slots.resize_with(mesh.materials.len(), Vec::new);
        let mut decoded = HashMap::new();
        for slot in &sculpt.textures {
            let material = mesh
                .materials
                .iter()
                .position(|name| name == &slot.material)
                .ok_or("Sculpt texture refers to an unknown material")?;
            let index = if let Some(&index) = decoded.get(slot.asset.as_str()) {
                index
            } else {
                let image = Image::load(document, slot)?;
                let index = sampler.images.len();
                sampler.images.push(image);
                decoded.insert(slot.asset.as_str(), index);
                index
            };
            sampler.slots[material].push((slot.tile, index));
        }
        for slots in &mut sampler.slots {
            slots.sort_unstable_by_key(|&(tile, _)| tile);
        }
        Ok(sampler)
    }

    pub(super) fn has_material(&self, material: usize) -> bool {
        self.slots
            .get(material)
            .is_some_and(|slots| !slots.is_empty())
    }

    pub(super) fn color(&self, material: usize, [u, v]: Uv, fallback: Point) -> Point {
        let slots = &self.slots[material];
        if !(0.0..10.0).contains(&u) || !(0.0..1_000_000.0).contains(&v) {
            return fallback;
        }
        let tile_u = u.floor();
        let tile_v = v.floor();
        let tile = 1001 + tile_u as u32 + 10 * tile_v as u32;
        let Ok(index) = slots.binary_search_by_key(&tile, |&(key, _)| key) else {
            return fallback;
        };
        let [r, g, b, a] = self.images[slots[index].1].bilinear(u - tile_u, v - tile_v);
        std::array::from_fn(|axis| [r, g, b][axis] + fallback[axis] * (1.0 - a))
    }
}

impl Image {
    pub(in crate::sculpt) fn load(document: &Document, slot: &Texture) -> Result<Self, String> {
        let bytes = document
            .asset_png(&slot.asset)
            .ok_or_else(|| format!("missing Sculpt texture asset {:?}", slot.asset))?;
        Ok(Self {
            width: slot.width as usize,
            height: slot.height as usize,
            rgba: decode_texture_png(bytes)?,
        })
    }

    pub(in crate::sculpt) fn bilinear(&self, u: f64, v: f64) -> [f64; 4] {
        let x = (u * self.width as f64 - 0.5).clamp(0.0, (self.width - 1) as f64);
        let y = ((1.0 - v) * self.height as f64 - 0.5).clamp(0.0, (self.height - 1) as f64);
        let left = x as usize;
        let top = y as usize;
        let right = (left + 1).min(self.width - 1);
        let bottom = (top + 1).min(self.height - 1);
        let tx = x - left as f64;
        let ty = y - top as f64;
        let offset = |column, row| 4 * (row * self.width + column);
        let [a, b, c, d] = [
            offset(left, top),
            offset(right, top),
            offset(left, bottom),
            offset(right, bottom),
        ];
        let weight = [
            (1.0 - tx) * (1.0 - ty),
            tx * (1.0 - ty),
            (1.0 - tx) * ty,
            tx * ty,
        ];
        let mut result = [0.0; 4];
        for (pixel, weight) in [a, b, c, d].into_iter().zip(weight) {
            let alpha_weight = f64::from(self.rgba[pixel + 3]) / 255.0 * weight;
            for (channel, result) in result[..3].iter_mut().enumerate() {
                *result += f64::from(self.rgba[pixel + channel]) / 255.0 * alpha_weight;
            }
            result[3] += alpha_weight;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_texture_edges_filter_premultiplied_channels() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 0],
        };
        assert_eq!(image.bilinear(0.5, 0.5), [0.5, 0.0, 0.0, 0.5]);
        assert_eq!(image.bilinear(0.0, 0.0), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(image.bilinear(1.0, 1.0), [0.0; 4]);
    }
}
