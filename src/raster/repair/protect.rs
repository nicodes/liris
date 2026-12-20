use serde::Serialize;

use super::{HealMask, Region};

pub const MAX_PHOTO_REPAIR_PROTECTED_AREAS: usize = 8;

pub(super) type Rect = [u32; 4];

#[derive(Clone, Debug, Serialize)]
pub struct RepairProtection {
    pub protected_rects: Vec<Rect>,
    pub requested_pixels: usize,
    pub protected_pixels: usize,
    pub effective_pixels: usize,
    pub context_is_bounded: bool,
}

pub(super) struct Footprint {
    pub(super) effective: Region,
    pub(super) report: RepairProtection,
    offsets: Vec<usize>,
}

pub(super) fn validate(rects: &[Rect], size: [usize; 2]) -> Result<(), String> {
    if rects.len() > MAX_PHOTO_REPAIR_PROTECTED_AREAS {
        return Err(format!(
            "Repair supports up to {MAX_PHOTO_REPAIR_PROTECTED_AREAS} protected rectangles"
        ));
    }
    for (index, &[x, y, width, height]) in rects.iter().enumerate() {
        if width == 0
            || height == 0
            || x.checked_add(width)
                .is_none_or(|right| right as usize > size[0])
            || y.checked_add(height)
                .is_none_or(|bottom| bottom as usize > size[1])
        {
            return Err(format!(
                "Protected rectangle {} needs positive dimensions inside the source layer",
                index + 1
            ));
        }
    }
    Ok(())
}

pub(super) fn contains(rects: &[Rect], x: usize, y: usize) -> bool {
    rects.iter().any(|&[left, top, width, height]| {
        let (left, top) = (left as usize, top as usize);
        x >= left && x - left < width as usize && y >= top && y - top < height as usize
    })
}

impl Footprint {
    pub(super) fn measure(
        rects: &[Rect],
        size: [usize; 2],
        mask: &HealMask,
        bounded: bool,
    ) -> Result<Self, String> {
        let mut offsets = Vec::new();
        let mut total = 0;
        let mut min = [size[0] as i32, size[1] as i32];
        let mut max = [0, 0];
        let [left, top] = mask.origin.map(|value| value as usize);
        for (index, &cover) in mask.cover.iter().enumerate() {
            if cover <= 0.0 {
                continue;
            }
            total += 1;
            let x = left + index % mask.width;
            let y = top + index / mask.width;
            if contains(rects, x, y) {
                continue;
            }
            offsets.push((y * size[0] + x) * 4);
            min = [min[0].min(x as i32), min[1].min(y as i32)];
            max = [max[0].max(x as i32 + 1), max[1].max(y as i32 + 1)];
        }
        if offsets.is_empty() {
            return Err(if total == 0 {
                "The repair stroke affects no source pixels"
            } else {
                "The protected areas cover the entire repair footprint"
            }
            .into());
        }
        Ok(Self {
            effective: Region { min, max },
            report: RepairProtection {
                protected_rects: rects.to_vec(),
                requested_pixels: total,
                protected_pixels: total - offsets.len(),
                effective_pixels: offsets.len(),
                context_is_bounded: bounded,
            },
            offsets,
        })
    }

    pub(super) fn copy_candidate(self, source: &mut [u8], candidate: &[u8]) -> bool {
        let mut changed = false;
        for offset in self.offsets {
            let range = offset..offset + 4;
            if source[range.clone()] != candidate[range.clone()] {
                source[range.clone()].copy_from_slice(&candidate[range]);
                changed = true;
            }
        }
        changed
    }
}
