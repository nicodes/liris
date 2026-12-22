use super::{HealMask, Region, Repair, RepairStroke, Work};
use crate::raster::brush::MAX_HEAL_REGION;

pub(super) struct RepairArea {
    pub(super) affected: Region,
    pub(super) context: Region,
}

impl RepairArea {
    pub(super) fn new(size: [usize; 2], mask: &HealMask, padding: u32) -> Result<Self, String> {
        let [left, top] = mask.origin.map(|value| value as i32);
        let mut min = [left + mask.width as i32, top + mask.height as i32];
        let mut max = [left, top];
        for (index, &cover) in mask.cover.iter().enumerate() {
            if cover > 0.0 {
                let x = left + (index % mask.width) as i32;
                let y = top + (index / mask.width) as i32;
                min = [min[0].min(x), min[1].min(y)];
                max = [max[0].max(x + 1), max[1].max(y + 1)];
            }
        }
        if min[0] >= max[0] || min[1] >= max[1] {
            return Err("The stroke affects no pixels".into());
        }
        let affected = Region { min, max };
        let pad = padding as i32;
        let context = Region {
            min: std::array::from_fn(|axis| (min[axis] - pad).max(0)),
            max: std::array::from_fn(|axis| (max[axis] + pad).min(size[axis] as i32)),
        };
        let area = Self { affected, context };
        let [width, height] = area.size();
        if width * height > MAX_HEAL_REGION {
            return Err(format!(
                "repair context exceeds the {MAX_HEAL_REGION} pixel scratch limit"
            ));
        }
        Ok(area)
    }

    pub(super) fn size(&self) -> [usize; 2] {
        std::array::from_fn(|axis| (self.context.max[axis] - self.context.min[axis]) as usize)
    }

    fn rows(&self, width: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        let [left, top] = self.context.min.map(|v| v as usize);
        let [right, bottom] = self.context.max.map(|v| v as usize);
        (top..bottom).map(move |y| (y * width + left) * 4..(y * width + right) * 4)
    }

    pub(super) fn crop(&self, size: [usize; 2], pixels: &[u8]) -> Vec<u8> {
        let [width, height] = self.size();
        let mut local = Vec::with_capacity(width * height * 4);
        for row in self.rows(size[0]) {
            local.extend_from_slice(&pixels[row]);
        }
        local
    }

    pub(super) fn fill(
        self,
        stroke: &RepairStroke,
        size: [usize; 2],
        pixels: &[u8],
        mask: HealMask,
        output: &mut [u8],
        work: &mut Work<'_>,
    ) -> Result<bool, String> {
        let [width, height] = self.size();
        work.charge(width * height * 3)?;
        let local = self.crop(size, pixels);
        let mut result = local.clone();
        let [left, top, affected_width, affected_height] = self.affected.rect();
        let width_in_mask = affected_width as usize;
        let height_in_mask = affected_height as usize;
        let x = (left as isize - mask.origin[0]) as usize;
        let y = (top as isize - mask.origin[1]) as usize;
        let mut cover = Vec::with_capacity(width_in_mask * height_in_mask);
        for row in y..y + height_in_mask {
            let start = row * mask.width + x;
            cover.extend_from_slice(&mask.cover[start..start + width_in_mask]);
        }
        let local_mask = HealMask {
            origin: [
                (left - self.context.min[0]) as isize,
                (top - self.context.min[1]) as isize,
            ],
            width: width_in_mask,
            height: height_in_mask,
            cover,
            dab_count: mask.dab_count,
        };
        let mut repair = Repair::new([width, height], &local, &local_mask);
        repair.preserve_alpha = true;
        repair.texture_origin = self.context.min;
        let changed = repair.fill_with_method(
            stroke.method,
            stroke.preserve_edges,
            &mut result,
            stroke.settings.opacity,
            work,
        )?;
        if changed {
            for (global, row) in self.rows(size[0]).zip(result.chunks_exact(width * 4)) {
                output[global].copy_from_slice(row);
            }
        }
        Ok(changed)
    }

    pub(super) fn preview(
        &self,
        size: [usize; 2],
        pixels: &[u8],
        mask: &HealMask,
        protected: &[super::protect::Rect],
    ) -> Vec<u8> {
        let [width, height] = self.size();
        let mut visual = self.crop(size, pixels);
        for (index, pixel) in visual.chunks_exact_mut(4).enumerate() {
            let (x, y) = (index % width, index / width);
            let dx = x as isize + self.context.min[0] as isize - mask.origin[0];
            let dy = y as isize + self.context.min[1] as isize - mask.origin[1];
            let affected = dx >= 0
                && dy >= 0
                && (dx as usize) < mask.width
                && (dy as usize) < mask.height
                && mask.cover[dy as usize * mask.width + dx as usize] > 0.0;
            let protected = super::protect::contains(
                protected,
                x + self.context.min[0] as usize,
                y + self.context.min[1] as usize,
            );
            let (color, weight) = if protected {
                ([235, 87, 194], 170)
            } else if affected {
                ([42, 214, 249], 156)
            } else if x == 0 || y == 0 || x + 1 == width || y + 1 == height {
                ([255, 183, 53], 255)
            } else {
                ([255, 183, 53], 40)
            };
            let alpha = u32::from(pixel[3]);
            for channel in 0..3 {
                let photo = (u32::from(pixel[channel]) * alpha + 58 * (255 - alpha) + 127) / 255;
                pixel[channel] =
                    ((photo * (255 - weight) + color[channel] * weight + 127) / 255) as u8;
            }
            pixel[3] = 255;
        }
        visual
    }
}
