use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError, Weak},
};

use super::super::{
    Document, EvaluatedMesh, MaterialSurface, Point, Sculpt, SculptMeshMap, Uv,
    texture::{Channel, Texture},
};
use super::{View, ink::Ink, material::Lighting};
use crate::raster::decode_texture_png;

#[derive(Default)]
pub(super) struct Sampler {
    images: Vec<Image>,
    maps: Vec<MapImage>,
    slots: Vec<Vec<Slot>>,
    surfaces: Vec<MaterialSurface>,
    pub(super) lighting: Option<Box<Lighting>>,
    pub(super) ink: Option<Ink>,
}

struct Slot {
    tile: u32,
    color: Option<usize>,
    planes: [Option<Vec<u16>>; 2],
    maps: [Option<usize>; 2],
    width: usize,
    height: usize,
}

struct MapImage {
    values: Vec<u16>,
    width: usize,
    height: usize,
}

pub(super) struct MaterialSample {
    pub(super) color: Point,
    pub(super) scalars: [f64; 2],
    pub(super) normal: Option<Point>,
    pub(super) ao: f64,
}

pub(in crate::sculpt) struct Image {
    width: usize,
    height: usize,
    rgba: Arc<Vec<u8>>,
}

/// Decoded pictures that some render still uses, by the digest of the PNG.
/// The frames of a moving picture share them.
fn decoded_pictures() -> &'static Mutex<HashMap<String, Weak<Vec<u8>>>> {
    static DECODED: OnceLock<Mutex<HashMap<String, Weak<Vec<u8>>>>> = OnceLock::new();
    DECODED.get_or_init(Mutex::default)
}

impl Document {
    /// The decoded color textures of the scene. While the caller holds them,
    /// a render does not decode them again.
    pub(crate) fn hold_sculpt_textures(&self) -> Result<Vec<Arc<Vec<u8>>>, String> {
        self.sculpt_states()
            .flat_map(|sculpt| &sculpt.textures)
            .map(|texture| Image::load(self, texture).map(|image| image.rgba))
            .collect()
    }
}

impl Sampler {
    pub(super) fn new(ink: Option<Ink>) -> Self {
        Self {
            ink,
            ..Self::default()
        }
    }

    pub(super) fn load(
        document: &Document,
        sculpt: &Sculpt,
        mesh: &EvaluatedMesh<'_>,
        view: View,
    ) -> Result<Self, String> {
        let mut sampler = Self::default();
        sampler.slots.resize_with(mesh.materials.len(), Vec::new);
        sampler.surfaces = mesh
            .materials
            .iter()
            .map(|material| sculpt.surface(material))
            .collect();
        if sculpt.textures.is_empty() && (view != View::Material || sculpt.mesh_maps.is_empty()) {
            return Ok(sampler);
        }
        let mut decoded = HashMap::new();
        for texture in &sculpt.textures {
            let material = mesh
                .materials
                .iter()
                .position(|name| name == &texture.material)
                .ok_or("Sculpt texture refers to an unknown material")?;
            let cutout = sampler.surfaces[material].cutout.is_some();
            let color = if cutout
                || matches!(
                    view,
                    View::Shaded | View::Color | View::Material | View::Ink
                ) {
                let index = if let Some(&index) = decoded.get(texture.asset.as_str()) {
                    index
                } else {
                    let image = Image::load(document, texture)?;
                    let index = sampler.images.len();
                    sampler.images.push(image);
                    decoded.insert(texture.asset.as_str(), index);
                    index
                };
                Some(index)
            } else {
                None
            };
            let planes = [
                if matches!(view, View::Material | View::Roughness) {
                    texture.evaluate_scalar_channel(&document.assets, Channel::Roughness)?
                } else {
                    None
                },
                if matches!(view, View::Material | View::Metallic) {
                    texture.evaluate_scalar_channel(&document.assets, Channel::Metallic)?
                } else {
                    None
                },
            ];
            if color.is_some() || planes.iter().any(Option::is_some) {
                sampler.slots[material].push(Slot {
                    tile: texture.tile,
                    color,
                    planes,
                    maps: [None; 2],
                    width: texture.width as usize,
                    height: texture.height as usize,
                });
            }
        }
        if view == View::Material {
            let mut maps = HashMap::new();
            for map in &sculpt.mesh_maps {
                let material = mesh
                    .materials
                    .iter()
                    .position(|name| name == &map.material)
                    .ok_or("Sculpt mesh map refers to an unknown material")?;
                let key = (map.map, map.asset.as_str(), map.low_asset.as_deref());
                let index = if let Some(&index) = maps.get(&key) {
                    index
                } else {
                    let index = sampler.maps.len();
                    sampler.maps.push(MapImage {
                        values: map.samples(&document.assets)?,
                        width: map.width as usize,
                        height: map.height as usize,
                    });
                    maps.insert(key, index);
                    index
                };
                let slots = &mut sampler.slots[material];
                let slot = if let Some(index) = slots.iter().position(|slot| slot.tile == map.tile)
                {
                    &mut slots[index]
                } else {
                    slots.push(Slot {
                        tile: map.tile,
                        color: None,
                        planes: [None, None],
                        maps: [None; 2],
                        width: 1,
                        height: 1,
                    });
                    slots.last_mut().expect("new mesh map slot")
                };
                slot.maps[usize::from(map.map == SculptMeshMap::AmbientOcclusion)] = Some(index);
            }
        }
        for slots in &mut sampler.slots {
            slots.sort_unstable_by_key(|slot| slot.tile);
        }
        Ok(sampler)
    }

    pub(super) fn append(&mut self, mut other: Self) {
        let image_offset = self.images.len();
        let map_offset = self.maps.len();
        for slot in other.slots.iter_mut().flatten() {
            slot.color = slot.color.map(|index| index + image_offset);
            slot.maps = slot.maps.map(|index| index.map(|index| index + map_offset));
        }
        self.images.append(&mut other.images);
        self.maps.append(&mut other.maps);
        self.slots.append(&mut other.slots);
        self.surfaces.append(&mut other.surfaces);
    }

    pub(super) fn has_material(&self, material: usize) -> bool {
        self.slots
            .get(material)
            .is_some_and(|slots| !slots.is_empty())
    }

    pub(super) fn single_sided(&self, material: usize) -> bool {
        self.surfaces
            .get(material)
            .is_some_and(|surface| surface.single_sided)
    }

    pub(super) fn has_cutout(&self, material: usize) -> bool {
        self.surfaces
            .get(material)
            .is_some_and(|surface| surface.cutout.is_some())
    }

    /// Whether the material is open at this point of its color texture.
    pub(super) fn is_hole(&self, material: usize, uv: Uv) -> bool {
        let Some(cutout) = self
            .surfaces
            .get(material)
            .and_then(|surface| surface.cutout)
        else {
            return false;
        };
        self.slot_uv(material, uv)
            .and_then(|(slot, [u, v])| Some(self.images[slot.color?].alpha(u, v) < cutout))
            .unwrap_or(false)
    }

    /// Roughness and metallic where the material has no texture for them.
    fn scalar_defaults(&self, material: usize) -> [f64; 2] {
        self.surfaces
            .get(material)
            .copied()
            .unwrap_or_default()
            .scalars()
    }

    fn slot_uv(&self, material: usize, [u, v]: Uv) -> Option<(&Slot, Uv)> {
        let wrap = self.surfaces.get(material).and_then(|surface| surface.wrap);
        let (tile, local) = match wrap {
            Some([wrap_u, wrap_v]) => (1001, [wrap_u.apply(u), wrap_v.apply(v)]),
            None => texture_tile_uv([u, v])?,
        };
        let slots = self.slots.get(material)?;
        let index = slots.binary_search_by_key(&tile, |slot| slot.tile).ok()?;
        Some((&slots[index], local))
    }

    pub(super) fn color(&self, material: usize, uv: Uv, fallback: Point) -> Point {
        self.slot_uv(material, uv)
            .map_or(fallback, |(slot, [u, v])| {
                self.sample_color(material, slot, [u, v], fallback, |value| {
                    f64::from(value) / 255.0
                })
            })
    }

    pub(super) fn has_normal_map(&self, material: usize) -> bool {
        self.slots
            .get(material)
            .is_some_and(|slots| slots.iter().any(|slot| slot.maps[0].is_some()))
    }

    pub(super) fn material(&self, material: usize, uv: Uv, fallback: Point) -> MaterialSample {
        let mut result = MaterialSample {
            color: fallback,
            scalars: self.scalar_defaults(material),
            normal: None,
            ao: 1.0,
        };
        if let Some((slot, uv)) = self.slot_uv(material, uv) {
            let table = &self.lighting.as_ref().expect("material lighting").linear;
            result.color =
                self.sample_color(material, slot, uv, fallback, |value| table[value as usize]);
            result.scalars = slot.scalars(uv, result.scalars);
            result.normal = slot.maps[0].map(|index| self.maps[index].normal(uv));
            result.ao = slot.maps[1].map_or(1.0, |index| self.maps[index].occlusion(uv));
        }
        result
    }

    pub(super) fn scalar(&self, material: usize, uv: Uv, view: View) -> f64 {
        let plane = usize::from(view == View::Metallic);
        let default = self.scalar_defaults(material)[plane];
        self.slot_uv(material, uv)
            .map_or(default, |(slot, uv)| slot.scalar(plane, uv, default))
    }

    fn sample_color(
        &self,
        material: usize,
        slot: &Slot,
        [u, v]: Uv,
        fallback: Point,
        transfer: impl Fn(u8) -> f64,
    ) -> Point {
        let Some(index) = slot.color else {
            return fallback;
        };
        let [r, g, b, a] = self.images[index].bilinear_with(u, v, transfer);
        // At the edge of a hole the color is that of the solid pixels.
        if self.has_cutout(material) {
            return if a > 0.0 {
                [r / a, g / a, b / a]
            } else {
                fallback
            };
        }
        std::array::from_fn(|axis| [r, g, b][axis] + fallback[axis] * (1.0 - a))
    }
}

impl MapImage {
    fn normal(&self, uv: Uv) -> Point {
        let (indices, weights) = footprint(self.width, self.height, uv);
        std::array::from_fn(|channel| {
            let value: f64 = indices
                .into_iter()
                .zip(weights)
                .map(|(i, w)| f64::from(self.values[i * 3 + channel]) * w)
                .sum();
            // Preserve neutral tangent components in both supported input depths.
            if (value - 32768.0).abs() <= 1e-8 || (value - 32896.0).abs() <= 1e-8 {
                0.0
            } else {
                value * (2.0 / 65535.0) - 1.0
            }
        })
    }

    fn occlusion(&self, uv: Uv) -> f64 {
        let (indices, weights) = footprint(self.width, self.height, uv);
        let anchor = f64::from(self.values[indices[0]]);
        let delta: f64 = indices
            .into_iter()
            .zip(weights)
            .skip(1)
            .map(|(index, weight)| (f64::from(self.values[index]) - anchor) * weight)
            .sum();
        ((anchor + delta) / 65535.0).clamp(0.0, 1.0)
    }
}

impl Slot {
    fn scalar(&self, plane: usize, uv: Uv, default: f64) -> f64 {
        self.planes[plane].as_ref().map_or(default, |values| {
            let (indices, weights) = footprint(self.width, self.height, uv);
            sample_plane(values, indices, weights)
        })
    }

    fn scalars(&self, uv: Uv, default: [f64; 2]) -> [f64; 2] {
        if self.planes.iter().all(Option::is_none) {
            return default;
        }
        let (indices, weights) = footprint(self.width, self.height, uv);
        std::array::from_fn(|plane| {
            self.planes[plane]
                .as_ref()
                .map_or(default[plane], |values| {
                    sample_plane(values, indices, weights)
                })
        })
    }
}

pub(super) fn texture_tile_uv([u, v]: Uv) -> Option<(u32, Uv)> {
    if !(0.0..10.0).contains(&u) || !(0.0..1_000_000.0).contains(&v) {
        return None;
    }
    let tile_u = u.floor();
    let tile_v = v.floor();
    let tile = 1001 + tile_u as u32 + 10 * tile_v as u32;
    Some((tile, [u - tile_u, v - tile_v]))
}

fn sample_plane(values: &[u16], indices: [usize; 4], weights: [f64; 4]) -> f64 {
    let value: f64 = indices
        .into_iter()
        .zip(weights)
        .map(|(index, weight)| f64::from(values[index]) * weight)
        .sum();
    value / 65535.0
}

fn footprint(width: usize, height: usize, [u, v]: Uv) -> ([usize; 4], [f64; 4]) {
    let x = (u * width as f64 - 0.5).clamp(0.0, (width - 1) as f64);
    let y = ((1.0 - v) * height as f64 - 0.5).clamp(0.0, (height - 1) as f64);
    let left = x as usize;
    let top = y as usize;
    let right = (left + 1).min(width - 1);
    let bottom = (top + 1).min(height - 1);
    let tx = x - left as f64;
    let ty = y - top as f64;
    (
        [
            top * width + left,
            top * width + right,
            bottom * width + left,
            bottom * width + right,
        ],
        [
            (1.0 - tx) * (1.0 - ty),
            tx * (1.0 - ty),
            (1.0 - tx) * ty,
            tx * ty,
        ],
    )
}

impl Image {
    pub(in crate::sculpt) fn load(document: &Document, slot: &Texture) -> Result<Self, String> {
        let bytes = document
            .asset_png(&slot.asset)
            .ok_or_else(|| format!("missing Sculpt texture asset {:?}", slot.asset))?;
        let pictures = || {
            decoded_pictures()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let known = pictures().get(&slot.asset).and_then(Weak::upgrade);
        let rgba = match known {
            Some(rgba) => rgba,
            None => {
                let rgba = Arc::new(decode_texture_png(bytes)?);
                let mut pictures = pictures();
                pictures.retain(|_, picture| picture.strong_count() > 0);
                pictures.insert(slot.asset.clone(), Arc::downgrade(&rgba));
                rgba
            }
        };
        Ok(Self {
            width: slot.width as usize,
            height: slot.height as usize,
            rgba,
        })
    }

    pub(in crate::sculpt) fn is_opaque(&self) -> bool {
        self.rgba.chunks_exact(4).all(|pixel| pixel[3] == 255)
    }

    pub(in crate::sculpt) fn bilinear(&self, u: f64, v: f64) -> [f64; 4] {
        self.bilinear_with(u, v, |value| f64::from(value) / 255.0)
    }

    fn alpha(&self, u: f64, v: f64) -> f64 {
        let (pixels, weights) = footprint(self.width, self.height, [u, v]);
        pixels
            .into_iter()
            .zip(weights)
            .map(|(pixel, weight)| f64::from(self.rgba[pixel * 4 + 3]) / 255.0 * weight)
            .sum()
    }

    fn bilinear_with(&self, u: f64, v: f64, transfer: impl Fn(u8) -> f64) -> [f64; 4] {
        let (pixels, weights) = footprint(self.width, self.height, [u, v]);
        let mut result = [0.0; 4];
        for (pixel, weight) in pixels.into_iter().map(|index| index * 4).zip(weights) {
            let alpha_weight = f64::from(self.rgba[pixel + 3]) / 255.0 * weight;
            for (channel, result) in result[..3].iter_mut().enumerate() {
                *result += transfer(self.rgba[pixel + channel]) * alpha_weight;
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
    fn scalar_footprint_interpolates_in_uv_without_gamma_and_flips_rows() {
        let tile = Slot {
            tile: 1001,
            color: None,
            planes: [Some(vec![0, u16::MAX, u16::MAX, 0]), None],
            maps: [None; 2],
            width: 2,
            height: 2,
        };
        assert_eq!(
            tile.scalars([0.25, 0.75], MaterialSurface::SCALARS),
            [0.0, 0.0]
        );
        assert_eq!(
            tile.scalars([0.25, 0.25], MaterialSurface::SCALARS),
            [1.0, 0.0]
        );
        assert_eq!(
            tile.scalars([0.375, 0.75], MaterialSurface::SCALARS),
            [0.25, 0.0]
        );
    }

    #[test]
    fn bilinear_texture_edges_filter_premultiplied_channels() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: Arc::new(vec![255, 0, 0, 255, 0, 0, 255, 0]),
        };
        assert_eq!(image.bilinear(0.5, 0.5), [0.5, 0.0, 0.0, 0.5]);
        assert_eq!(image.bilinear(0.0, 0.0), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(image.bilinear(1.0, 1.0), [0.0; 4]);
    }
}
