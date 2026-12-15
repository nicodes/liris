use super::{Document, Point, Sculpt, Uv, render::texture::Image};
use crate::bounded_output::LimitedOutput;

const MAX_DIMENSION: u32 = 8192;
const MAX_PIXELS: u64 = 16_777_216;

pub(super) struct Atlas {
    min: [i32; 2],
    cells: [u32; 2],
    pub(super) png: Vec<u8>,
    pub(super) packed: Option<Vec<u8>>,
}

impl Atlas {
    pub(super) fn remap(&self, uv: Uv) -> Uv {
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
        pixels_left: &mut u64,
        bytes_left: usize,
    ) -> Result<Option<Self>, String> {
        let textures: Vec<_> = sculpt
            .textures
            .iter()
            .filter(|texture| texture.material == material)
            .collect();
        if textures.is_empty() {
            return Ok(None);
        }
        let mut min = [i32::MAX; 2];
        let mut max = [i32::MIN; 2];
        for uv in uvs {
            for axis in 0..2 {
                min[axis] = min[axis].min(uv[axis].floor() as i32);
                max[axis] = max[axis].max(uv[axis].ceil() as i32);
            }
        }
        let tile_xy = |tile: u32| {
            let zero = tile - 1001;
            [(zero % 10) as i32, (zero / 10) as i32]
        };
        for texture in &textures {
            let [u, v] = tile_xy(texture.tile);
            min[0] = min[0].min(u);
            max[0] = max[0].max(u + 1);
            min[1] = min[1].min(v);
            max[1] = max[1].max(v + 1);
        }
        let cells = std::array::from_fn(|axis| (max[axis] - min[axis]).max(1) as u32);
        let cell_width = textures
            .iter()
            .map(|slot| slot.width)
            .max()
            .expect("textured material");
        let cell_height = textures
            .iter()
            .map(|slot| slot.height)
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
        let count = u64::from(width) * u64::from(height);
        let has_channels = textures.iter().any(|slot| slot.has_scalar_channels());
        *pixels_left = pixels_left
            .checked_sub(count * (1 + u64::from(has_channels)))
            .ok_or_else(|| {
                format!("Sculpt texture atlases exceed the {MAX_PIXELS} pixel budget")
            })?;

        let fallback_rgb = fallback.map(to_byte);
        // The output is opaque, so encode RGB instead of spending a byte per pixel on alpha.
        let mut rgba = vec![0; count as usize * 3];
        for pixel in rgba.chunks_exact_mut(3) {
            pixel.copy_from_slice(&fallback_rgb);
        }
        for slot in &textures {
            let image = Image::load(document, slot)?;
            let [u, v] = tile_xy(slot.tile);
            let x = (u - min[0]) as usize * cell_width as usize;
            let y = (max[1] - v - 1) as usize * cell_height as usize;
            for row in 0..cell_height as usize {
                for column in 0..cell_width as usize {
                    let rgb = image.bilinear(
                        (column as f64 + 0.5) / f64::from(cell_width),
                        1.0 - (row as f64 + 0.5) / f64::from(cell_height),
                    );
                    let out = 3 * ((y + row) * width as usize + x + column);
                    for axis in 0..3 {
                        rgba[out + axis] = to_byte(rgb[axis] + fallback[axis] * (1.0 - rgb[3]));
                    }
                }
            }
        }
        let png = encode_png(width, height, &rgba, bytes_left, true)?;
        drop(rgba);
        let packed = if has_channels {
            let mut data = [255u8, 128, 0].repeat(count as usize);
            for slot in textures
                .into_iter()
                .filter(|slot| slot.has_scalar_channels())
            {
                let maps = slot.evaluate_scalar_channels(&document.assets)?;
                let [u, v] = tile_xy(slot.tile);
                let x = (u - min[0]) as usize * cell_width as usize;
                let y = (max[1] - v - 1) as usize * cell_height as usize;
                for row in 0..cell_height as usize {
                    for column in 0..cell_width as usize {
                        let px = (column as f64 + 0.5) * f64::from(slot.width)
                            / f64::from(cell_width)
                            - 0.5;
                        let py = (row as f64 + 0.5) * f64::from(slot.height)
                            / f64::from(cell_height)
                            - 0.5;
                        let out = 3 * ((y + row) * width as usize + x + column);
                        for (index, map) in maps.iter().enumerate() {
                            data[out + index + 1] =
                                to_byte(bilinear(map, (slot.width, slot.height), px, py));
                        }
                    }
                }
            }
            Some(encode_png(
                width,
                height,
                &data,
                bytes_left - png.len(),
                false,
            )?)
        } else {
            None
        };
        Ok(Some(Self {
            min,
            cells,
            png,
            packed,
        }))
    }
}

fn bilinear(map: &[u16], (width, height): (u32, u32), x: f64, y: f64) -> f64 {
    let x = x.clamp(0.0, f64::from(width - 1));
    let y = y.clamp(0.0, f64::from(height - 1));
    let (left, top) = (x as usize, y as usize);
    let (right, bottom) = (
        (left + 1).min(width as usize - 1),
        (top + 1).min(height as usize - 1),
    );
    let (fx, fy) = (x - left as f64, y - top as f64);
    let value = |x, y: usize| f64::from(map[y * width as usize + x]);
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
    let mut out = LimitedOutput::new(limit as u64, "Sculpt texture PNG");
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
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

pub(super) fn pixel_budget() -> u64 {
    MAX_PIXELS
}

fn to_byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_scalar_texel_centers_linearly_and_clamps_edges() {
        let map = [0, u16::MAX, u16::MAX, 0];
        assert_eq!(to_byte(bilinear(&map, (2, 2), 0.25, 0.0)), 64);
        assert_eq!(to_byte(bilinear(&map, (2, 2), 0.5, 0.25)), 128);
        assert_eq!(to_byte(bilinear(&map, (2, 2), -0.25, 1.25)), 255);
    }
}
