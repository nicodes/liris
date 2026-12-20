use serde::Deserialize;

use super::{
    Document, MAX_RASTER_EDIT_PIXELS,
    brush::{BrushPoint, DabSettings, HealMask, source_over},
    decode_rgba, encode_image,
};

mod matching;
mod periodic;
mod structure;
mod variants;

const MAX_SEARCH_WORK: u64 = 12_000_000;
const TILE: usize = 32;
const FULL_PATCH: usize = 56;

/// Spot repair methods accepted by the CLI and batch edits.
pub const PHOTO_REPAIR_METHODS: [&str; 3] = ["content-aware", "proximity", "texture"];

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RepairMethod {
    #[default]
    ContentAware,
    Proximity,
    Texture,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairStroke {
    pub(crate) id: String,
    points: Vec<BrushPoint>,
    #[serde(default)]
    method: RepairMethod,
    #[serde(default)]
    preserve_edges: bool,
    #[serde(default)]
    stroke_smoothing: f64,
    #[serde(flatten)]
    settings: DabSettings,
}

impl Document {
    pub(crate) fn repair_raster(
        &mut self,
        stroke: RepairStroke,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        if stroke.preserve_edges && !matches!(stroke.method, RepairMethod::Texture) {
            return Err("Preserve edges requires the texture repair method".into());
        }
        let index = self.unlocked_index(&stroke.id)?;
        let raster = self.layers[index]
            .raster
            .as_ref()
            .ok_or_else(|| format!("layer {:?} is not a raster", stroke.id))?;
        raster.require_editable_pixels()?;
        stroke.settings.validate()?;
        let dabs = stroke
            .settings
            .dabs(&stroke.points, stroke.stroke_smoothing)?;
        let size = [raster.width as usize, raster.height as usize];
        let Some(mask) =
            stroke
                .settings
                .sampled_mask(dabs, size, size, [0, 0], processed_pixels, "repair")?
        else {
            return Ok(());
        };
        let original = self
            .assets
            .0
            .get(&raster.asset)
            .ok_or_else(|| format!("missing raster asset {:?}", raster.asset))?;
        let (_, _, pixels) = decode_rgba(&original.png, true)?;
        let repair = Repair::new(size, &pixels, &mask);
        let mut output = pixels.clone();
        let mut budget = Work {
            used: 0,
            batch: processed_pixels,
        };
        let changed = repair.fill_with_method(
            stroke.method,
            stroke.preserve_edges,
            &mut output,
            stroke.settings.opacity,
            &mut budget,
        )?;
        if changed {
            drop(pixels);
            drop(mask);
            let image = encode_image(raster.width, raster.height, output)?;
            let previous = self.install_raster_image(index, image);
            self.prune_raster_asset(&previous);
        }
        Ok(())
    }
}

struct Work<'a> {
    used: u64,
    batch: &'a mut u64,
}

impl Work<'_> {
    fn remaining(&self) -> usize {
        (MAX_SEARCH_WORK - self.used).min(MAX_RASTER_EDIT_PIXELS - *self.batch) as usize
    }

    fn charge(&mut self, count: usize) -> Result<(), String> {
        let count = count as u64;
        if self.used + count > MAX_SEARCH_WORK || *self.batch + count > MAX_RASTER_EDIT_PIXELS {
            return Err("spot repair exceeds the bounded search or batch pixel work limit".into());
        }
        self.used += count;
        *self.batch += count;
        Ok(())
    }
}

type Point = [i32; 2];
type Color = [f64; 4];

#[derive(Clone, Copy)]
struct Region {
    min: Point,
    max: Point,
}

impl Region {
    fn points(self) -> impl Iterator<Item = Point> {
        (self.min[1]..self.max[1])
            .flat_map(move |y| (self.min[0]..self.max[0]).map(move |x| [x, y]))
    }
    fn shifted(self, [x, y]: Point) -> Self {
        Self {
            min: [self.min[0] + x, self.min[1] + y],
            max: [self.max[0] + x, self.max[1] + y],
        }
    }
}

struct AxisModel {
    axis: usize,
    start: i32,
    colors: Vec<Option<Color>>,
}

struct Repair<'a> {
    original: &'a [u8],
    size: Point,
    mask: &'a HealMask,
    bounds: Region,
    occupied: Vec<u32>,
}

impl<'a> Repair<'a> {
    fn new(size: [usize; 2], original: &'a [u8], mask: &'a HealMask) -> Self {
        let bounds = Region {
            min: mask.origin.map(|value| value as i32),
            max: [
                (mask.origin[0] + mask.width as isize) as i32,
                (mask.origin[1] + mask.height as isize) as i32,
            ],
        };
        let pitch = mask.width + 1;
        let mut occupied = vec![0; pitch * (mask.height + 1)];
        for y in 0..mask.height {
            let mut row = 0;
            for x in 0..mask.width {
                row += u32::from(mask.cover[y * mask.width + x] > 0.0);
                occupied[(y + 1) * pitch + x + 1] = row + occupied[y * pitch + x + 1];
            }
        }
        Self {
            original,
            size: size.map(|value| value as i32),
            mask,
            bounds,
            occupied,
        }
    }

    fn fill(&self, output: &mut [u8], opacity: f64, work: &mut Work<'_>) -> Result<bool, String> {
        let mut changed = false;
        if let Some(model) = self.axis_background(work)? {
            for point in self
                .bounds
                .points()
                .filter(|&point| self.coverage(point) > 0.0)
            {
                let background = model.colors[(point[model.axis] - model.start) as usize]
                    .expect("validated axis background");
                changed |= self.blend(output, point, background, opacity);
            }
            return Ok(changed);
        }
        if let Some(model) = self.continued_structure(work)? {
            for point in self
                .bounds
                .points()
                .filter(|&point| self.coverage(point) > 0.0)
            {
                changed |= self.blend(output, point, model.color(point), opacity);
            }
            return Ok(changed);
        }
        let step = if self.mask.width.max(self.mask.height) <= FULL_PATCH {
            FULL_PATCH
        } else {
            TILE
        };
        for y in (self.bounds.min[1]..self.bounds.max[1]).step_by(step) {
            for x in (self.bounds.min[0]..self.bounds.max[0]).step_by(step) {
                let tile = Region {
                    min: [x, y],
                    max: [
                        (x + step as i32).min(self.bounds.max[0]),
                        (y + step as i32).min(self.bounds.max[1]),
                    ],
                };
                let Some(tile) = self.covered_bounds(tile) else {
                    continue;
                };
                let patch = self.find_patch(tile, work)?;
                for point in tile.points().filter(|&point| self.coverage(point) > 0.0) {
                    let neighbor = if let Some(patch) = patch.filter(|p| p.score <= 5.0) {
                        patch.color(self, point)
                    } else {
                        let estimate = self.directional(point, work)?;
                        match (patch, estimate) {
                            (_, Some((score, color))) if score < -40.0 => color,
                            (Some(patch), _) if patch.score <= 100.0 => patch.color(self, point),
                            (_, Some((_, color))) => color,
                            (Some(patch), None) => patch.color(self, point),
                            (None, None) => {
                                return Err(
                                    "spot repair has insufficient clean nearby context".into()
                                );
                            }
                        }
                    };
                    changed |= self.blend(output, point, neighbor, opacity);
                }
            }
        }
        Ok(changed)
    }

    fn axis_background(&self, work: &mut Work<'_>) -> Result<Option<AxisModel>, String> {
        let ring = Region {
            min: [
                (self.bounds.min[0] - 2).max(0),
                (self.bounds.min[1] - 2).max(0),
            ],
            max: [
                (self.bounds.max[0] + 2).min(self.size[0]),
                (self.bounds.max[1] + 2).min(self.size[1]),
            ],
        };
        let mut columns = vec![None; (ring.max[0] - ring.min[0]) as usize];
        let mut rows = vec![None; (ring.max[1] - ring.min[1]) as usize];
        let mut valid = [true; 2];
        let mut known = 0;
        for point in ring.points() {
            work.charge(1)?;
            if self.coverage(point) > 0.0 {
                continue;
            }
            known += 1;
            let color = self.color(point);
            let [x, y] = [
                (point[0] - ring.min[0]) as usize,
                (point[1] - ring.min[1]) as usize,
            ];
            for (invariant, slot) in valid.iter_mut().zip([&mut columns[x], &mut rows[y]]) {
                if slot.is_some_and(|first| first != color) {
                    *invariant = false;
                }
                *slot = Some(color);
            }
            if valid == [false; 2] {
                return Ok(None);
            }
        }
        if known < 4 {
            return Ok(None);
        }
        for point in self
            .bounds
            .points()
            .filter(|&point| self.coverage(point) > 0.0)
        {
            work.charge(1)?;
            let [x, y] = [
                (point[0] - ring.min[0]) as usize,
                (point[1] - ring.min[1]) as usize,
            ];
            valid[0] &= columns[x].is_some();
            valid[1] &= rows[y].is_some();
            if valid == [false; 2] {
                return Ok(None);
            }
        }
        Ok(valid.iter().position(|&valid| valid).map(|axis| AxisModel {
            axis,
            start: ring.min[axis],
            colors: if axis == 0 { columns } else { rows },
        }))
    }

    fn blend(&self, output: &mut [u8], point: Point, neighbor: Color, opacity: f64) -> bool {
        let index = self.index(point);
        let pixel = &mut output[index..][..4];
        let before: [u8; 4] = pixel.try_into().expect("RGBA pixel");
        let color = straight(neighbor);
        if color[3] == 0 || color == before && color[3] == 255 {
            return false;
        }
        let weight = f64::from(self.coverage(point)) * opacity * f64::from(color[3]) / 255.0;
        source_over(pixel, &color, weight);
        pixel != before
    }

    fn covered_bounds(&self, tile: Region) -> Option<Region> {
        let (mut min, mut max) = (tile.max, tile.min);
        for [x, y] in tile.points().filter(|&point| self.coverage(point) > 0.0) {
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x + 1), max[1].max(y + 1)];
        }
        (min[0] < max[0] && min[1] < max[1]).then_some(Region { min, max })
    }

    fn coverage(&self, [x, y]: Point) -> f32 {
        let [left, top] = self.bounds.min;
        if x < left || y < top || x >= self.bounds.max[0] || y >= self.bounds.max[1] {
            return 0.0;
        }
        self.mask.cover[(y - top) as usize * self.mask.width + (x - left) as usize]
    }

    fn occupied(&self, region: Region) -> bool {
        let [left, top] = self.bounds.min;
        let [right, bottom] = self.bounds.max;
        let [x0, y0] = [
            region.min[0].clamp(left, right) - left,
            region.min[1].clamp(top, bottom) - top,
        ];
        let [x1, y1] = [
            region.max[0].clamp(left, right) - left,
            region.max[1].clamp(top, bottom) - top,
        ];
        let pitch = self.mask.width + 1;
        let at = |x: i32, y: i32| self.occupied[y as usize * pitch + x as usize];
        at(x1, y1) + at(x0, y0) > at(x0, y1) + at(x1, y0)
    }

    fn inside(&self, [x, y]: Point) -> bool {
        x >= 0 && y >= 0 && x < self.size[0] && y < self.size[1]
    }
    fn index(&self, [x, y]: Point) -> usize {
        (y as usize * self.size[0] as usize + x as usize) * 4
    }
    fn color(&self, point: Point) -> Color {
        let rgba = &self.original[self.index(point)..][..4];
        let alpha = f64::from(rgba[3]);
        std::array::from_fn(|i| {
            if i == 3 {
                alpha
            } else {
                f64::from(rgba[i]) * alpha / 255.0
            }
        })
    }
}

fn straight(mut color: Color) -> [u8; 4] {
    color[3] = color[3].clamp(0.0, 255.0);
    let scale = if color[3] == 0.0 {
        0.0
    } else {
        255.0 / color[3]
    };
    std::array::from_fn(|i| {
        if i == 3 {
            color[i].round() as u8
        } else {
            (color[i] * scale).round() as u8
        }
    })
}

#[cfg(test)]
mod tests;
