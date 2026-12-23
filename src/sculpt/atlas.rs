use std::rc::Rc;

use super::{
    Document, Point, Sculpt, SculptMeshMap, Uv, mesh_map::MeshMap, render::texture::Image,
    texture::Texture,
};
use crate::bounded_output::LimitedOutput;

const MAX_DIMENSION: u32 = 8192;
const MAX_PIXELS: u64 = 33_554_432;

pub(super) struct Atlas {
    min: [i32; 2],
    cells: [u32; 2],
    /// The texture continues outside its square, so coordinates stay as they are.
    wrapped: bool,
    pub(super) png: Option<Vec<u8>>,
    pub(super) packed: Option<Vec<u8>>,
    pub(super) normal: Option<Vec<u8>>,
    pub(super) occlusion: Option<Vec<u8>>,
}

/// The atlases of one export. Materials with the same pictures share one.
pub(super) struct Atlases {
    pixels_left: u64,
    made: Vec<(String, Rc<Atlas>)>,
}

impl Atlases {
    pub(super) fn new() -> Self {
        Self {
            pixels_left: MAX_PIXELS,
            made: Vec::new(),
        }
    }

    /// Takes the pixels of new pictures from the budget.
    fn spend(&mut self, material: &str, layout: &Layout, pictures: u64) -> Result<(), String> {
        let [width, height] = [layout.width, layout.height];
        let pixels = u64::from(width) * u64::from(height) * pictures;
        self.pixels_left = self.pixels_left.checked_sub(pixels).ok_or_else(|| {
            let columns = width / layout.cell_width;
            let rows = height / layout.cell_height;
            let used = MAX_PIXELS - self.pixels_left;
            format!(
                "The textures need more than {MAX_PIXELS} pixels in the exported file. Material {material:?} needs {pictures} pictures of {width} x {height} ({columns} x {rows} tiles), which is {pixels} pixels, and the materials before it need {used}. Use smaller textures, or move its texture coordinates into fewer tiles. OBJ has no textures and no such limit"
            )
        })?;
        Ok(())
    }
}

pub(super) struct Options {
    pub(super) bytes_left: usize,
    pub(super) include_mesh_maps: bool,
}

fn tile_xy(tile: u32) -> [i32; 2] {
    let zero = tile - 1001;
    [(zero % 10) as i32, (zero / 10) as i32]
}

struct Layout {
    min: [i32; 2],
    max: [i32; 2],
    cell_width: u32,
    cell_height: u32,
    width: u32,
    height: u32,
}

impl Layout {
    fn samples(&self, tile: u32) -> impl Iterator<Item = (usize, f64, f64)> {
        let [u, v] = tile_xy(tile);
        let x = (u - self.min[0]) as usize * self.cell_width as usize;
        let y = (self.max[1] - v - 1) as usize * self.cell_height as usize;
        (0..self.cell_height as usize).flat_map(move |row| {
            (0..self.cell_width as usize).map(move |column| {
                (
                    (y + row) * self.width as usize + x + column,
                    column as f64 + 0.5,
                    row as f64 + 0.5,
                )
            })
        })
    }
}

impl Atlas {
    pub(super) fn remap(&self, uv: Uv) -> Uv {
        if self.wrapped {
            return uv;
        }
        std::array::from_fn(|axis| {
            ((uv[axis] - f64::from(self.min[axis])) / f64::from(self.cells[axis])).clamp(0.0, 1.0)
        })
    }

    pub(super) fn build(
        document: &Document,
        sculpt: &Sculpt,
        material: &str,
        fallback: Point,
        uvs: impl Iterator<Item = Uv>,
        atlases: &mut Atlases,
        options: Options,
    ) -> Result<Option<Rc<Self>>, String> {
        let textures: Vec<_> = sculpt
            .textures
            .iter()
            .filter(|texture| texture.material == material)
            .collect();
        let maps: Vec<_> = sculpt
            .mesh_maps
            .iter()
            .filter(|map| options.include_mesh_maps && map.material == material)
            .collect();
        if textures.is_empty() && maps.is_empty() {
            return Ok(None);
        }
        let surface = sculpt.surface(material);
        let wrapped = surface.wrap.is_some();
        let mut min = [i32::MAX; 2];
        let mut max = [i32::MIN; 2];
        for uv in uvs.filter(|_| !wrapped) {
            for axis in 0..2 {
                min[axis] = min[axis].min(uv[axis].floor() as i32);
                max[axis] = max[axis].max(uv[axis].ceil() as i32);
            }
        }
        for tile in textures
            .iter()
            .map(|slot| slot.tile)
            .chain(maps.iter().map(|map| map.tile))
        {
            let [u, v] = tile_xy(tile);
            min[0] = min[0].min(u);
            max[0] = max[0].max(u + 1);
            min[1] = min[1].min(v);
            max[1] = max[1].max(v + 1);
        }
        let cells = std::array::from_fn(|axis| (max[axis] - min[axis]).max(1) as u32);
        let cell_width = textures
            .iter()
            .map(|slot| slot.width)
            .chain(maps.iter().map(|map| map.width))
            .max()
            .expect("textured material");
        let cell_height = textures
            .iter()
            .map(|slot| slot.height)
            .chain(maps.iter().map(|map| map.height))
            .max()
            .expect("textured material");
        let dimension = |cells: u32, cell: u32| {
            cells
                .checked_mul(cell)
                .filter(|&size| size <= MAX_DIMENSION)
                .ok_or_else(|| {
                    format!(
                        "Sculpt texture atlas for {material:?} exceeds {MAX_DIMENSION}px per side"
                    )
                })
        };
        let width = dimension(cells[0], cell_width)?;
        let height = dimension(cells[1], cell_height)?;
        let count = width as usize * height as usize;
        let has_color = !textures.is_empty();
        let has_channels = textures.iter().any(|slot| slot.has_scalar_channels());
        let normals: Vec<_> = maps
            .iter()
            .copied()
            .filter(|map| map.map == SculptMeshMap::Normal)
            .collect();
        let occlusion: Vec<_> = maps
            .iter()
            .copied()
            .filter(|map| map.map == SculptMeshMap::AmbientOcclusion)
            .collect();
        // A picture that fills the whole atlas goes out as it is, without a copy of its pixels.
        let original = match textures[..] {
            [slot] if cells == [1, 1] => {
                original_picture(document, slot, surface.cutout.is_some())?
            }
            _ => None,
        };
        let layout = Layout {
            min,
            max,
            cell_width,
            cell_height,
            width,
            height,
        };
        let mut bytes_left = options.bytes_left;
        let key = {
            let mut textures: Vec<_> = textures.iter().copied().cloned().collect();
            let mut maps: Vec<_> = maps.iter().copied().cloned().collect();
            textures.iter_mut().for_each(|slot| slot.material.clear());
            maps.iter_mut().for_each(|map| map.material.clear());
            let color = original
                .is_none()
                .then_some((surface.cutout.is_some(), fallback));
            serde_json::to_string(&(textures, maps, min, max, wrapped, color))
                .map_err(|error| error.to_string())?
        };
        if let Some((_, atlas)) = atlases.made.iter().find(|(made, _)| *made == key) {
            return Ok(Some(atlas.clone()));
        }
        let planes = [
            has_color && original.is_none(),
            has_channels,
            !normals.is_empty(),
            !occlusion.is_empty(),
        ];
        let pictures = planes.into_iter().filter(|plane| *plane).count() as u64;
        atlases.spend(material, &layout, pictures)?;
        let png = if let Some(original) = original {
            bytes_left = bytes_left.checked_sub(original.len()).ok_or_else(|| {
                format!("The texture of material {material:?} makes the exported file too large")
            })?;
            Some(original.to_vec())
        } else if has_color {
            let channels = if surface.cutout.is_some() { 4 } else { 3 };
            let [r, g, b] = fallback.map(to_byte);
            let mut rgb_data = [r, g, b, 255][..channels].repeat(count);
            for slot in &textures {
                let image = Image::load(document, slot)?;
                for (pixel, u, v) in layout.samples(slot.tile) {
                    let rgb =
                        image.bilinear(u / f64::from(cell_width), 1.0 - v / f64::from(cell_height));
                    let pixel = &mut rgb_data[channels * pixel..][..channels];
                    if let [r, g, b, alpha] = pixel {
                        // Holes stay open, and solid pixels keep their own color.
                        *alpha = to_byte(rgb[3]);
                        for (value, color) in [r, g, b].into_iter().zip(rgb) {
                            *value = to_byte(color / rgb[3].max(1e-6));
                        }
                    } else {
                        for axis in 0..3 {
                            pixel[axis] = to_byte(rgb[axis] + fallback[axis] * (1.0 - rgb[3]));
                        }
                    }
                }
            }
            let png = encode_png(width, height, &rgb_data, bytes_left, true)?;
            bytes_left -= png.len();
            Some(png)
        } else {
            None
        };
        let packed = if has_channels {
            let mut data = [255u8, 128, 0].repeat(count);
            for slot in textures
                .into_iter()
                .filter(|slot| slot.has_scalar_channels())
            {
                let maps = slot.evaluate_scalar_channels(&document.assets)?;
                for (pixel, u, v) in layout.samples(slot.tile) {
                    let px = u * f64::from(slot.width) / f64::from(cell_width) - 0.5;
                    let py = v * f64::from(slot.height) / f64::from(cell_height) - 0.5;
                    for (index, map) in maps.iter().enumerate() {
                        data[3 * pixel + index + 1] =
                            to_byte(bilinear((slot.width, slot.height), px, py, |i| map[i]));
                    }
                }
            }
            let png = encode_png(width, height, &data, bytes_left, false)?;
            bytes_left -= png.len();
            Some(png)
        } else {
            None
        };
        let normal = mesh_map(
            document,
            &layout,
            &normals,
            [32768, 32768, 65535],
            bytes_left,
        )?;
        bytes_left -= normal.as_ref().map_or(0, Vec::len);
        let occlusion = mesh_map(document, &layout, &occlusion, [65535], bytes_left)?;
        let atlas = Rc::new(Self {
            min,
            cells,
            wrapped,
            png,
            packed,
            normal,
            occlusion,
        });
        atlases.made.push((key, atlas.clone()));
        Ok(Some(atlas))
    }
}

/// The saved picture of a texture, if an export can use it without a change. An export of a
/// surface without a cutout has no transparent pixels, so there the picture has none too.
fn original_picture<'a>(
    document: &'a Document,
    slot: &Texture,
    cutout: bool,
) -> Result<Option<&'a [u8]>, String> {
    if !cutout && !Image::load(document, slot)?.is_opaque() {
        return Ok(None);
    }
    document
        .asset_png(&slot.asset)
        .map(Some)
        .ok_or_else(|| format!("missing Sculpt texture asset {:?}", slot.asset))
}

fn mesh_map<const N: usize>(
    document: &Document,
    layout: &Layout,
    maps: &[&MeshMap],
    fallback: [u16; N],
    bytes_left: usize,
) -> Result<Option<Vec<u8>>, String> {
    if maps.is_empty() {
        return Ok(None);
    }
    let fill: Vec<_> = fallback.into_iter().flat_map(u16::to_be_bytes).collect();
    let mut data = fill.repeat(layout.width as usize * layout.height as usize);
    for map in maps {
        let samples = map.samples(&document.assets)?;
        for (pixel, u, v) in layout.samples(map.tile) {
            let px = u * f64::from(map.width) / f64::from(layout.cell_width) - 0.5;
            let py = v * f64::from(map.height) / f64::from(layout.cell_height) - 0.5;
            for channel in 0..N {
                let value = bilinear((map.width, map.height), px, py, |i| {
                    samples[N * i + channel]
                });
                let offset = 2 * (N * pixel + channel);
                data[offset..offset + 2]
                    .copy_from_slice(&((value * 65535.0).round() as u16).to_be_bytes());
            }
        }
    }
    let color = if N == 1 {
        png::ColorType::Grayscale
    } else {
        png::ColorType::Rgb
    };
    encode(
        layout.width,
        layout.height,
        &data,
        bytes_left,
        color,
        png::BitDepth::Sixteen,
        false,
    )
    .map(Some)
}

fn bilinear((width, height): (u32, u32), x: f64, y: f64, sample: impl Fn(usize) -> u16) -> f64 {
    let x = x.clamp(0.0, f64::from(width - 1));
    let y = y.clamp(0.0, f64::from(height - 1));
    let (left, top) = (x as usize, y as usize);
    let (right, bottom) = (
        (left + 1).min(width as usize - 1),
        (top + 1).min(height as usize - 1),
    );
    let (fx, fy) = (x - left as f64, y - top as f64);
    let value = |x, y: usize| f64::from(sample(y * width as usize + x));
    let lerp = |a: f64, b: f64, t: f64| (b - a).mul_add(t, a);
    lerp(
        lerp(value(left, top), value(right, top), fx),
        lerp(value(left, bottom), value(right, bottom), fx),
        fy,
    ) / 65535.0
}

fn encode_png(
    width: u32,
    height: u32,
    data: &[u8],
    limit: usize,
    srgb: bool,
) -> Result<Vec<u8>, String> {
    encode(
        width,
        height,
        data,
        limit,
        if data.len() == width as usize * height as usize * 4 {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        },
        png::BitDepth::Eight,
        srgb,
    )
}

fn encode(
    width: u32,
    height: u32,
    data: &[u8],
    limit: usize,
    color: png::ColorType,
    depth: png::BitDepth,
    srgb: bool,
) -> Result<Vec<u8>, String> {
    let mut out = LimitedOutput::new(limit as u64, "Sculpt texture PNG");
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    if srgb {
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(data)
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(out.bytes)
}

fn to_byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_budget_names_the_material_and_its_pixels() {
        let layout = Layout {
            min: [0, 0],
            max: [2, 1],
            cell_width: 4096,
            cell_height: 4096,
            width: 8192,
            height: 4096,
        };
        let mut atlases = Atlases::new();
        atlases.spend("Skin", &layout, 1).unwrap();
        let error = atlases.spend("Cloth", &layout, 2).unwrap_err();
        for part in [
            "\"Cloth\" needs 2 pictures of 8192 x 4096 (2 x 1 tiles)",
            "67108864 pixels",
            "before it need 33554432",
        ] {
            assert!(error.contains(part), "{error}");
        }
    }

    #[test]
    fn interpolates_scalar_texel_centers_linearly_and_clamps_edges() {
        let map = [0, u16::MAX, u16::MAX, 0];
        assert_eq!(to_byte(bilinear((2, 2), 0.25, 0.0, |i| map[i])), 64);
        assert_eq!(to_byte(bilinear((2, 2), 0.5, 0.25, |i| map[i])), 128);
        assert_eq!(to_byte(bilinear((2, 2), -0.25, 1.25, |i| map[i])), 255);
    }
}
