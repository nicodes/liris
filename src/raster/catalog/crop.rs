//! Integer pixel crops on the full developed catalog raster.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CropRect {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Crop {
    pub(super) rect: CropRect,
    pub(super) source_size: [u32; 2],
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reset {
    reset: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum Edit {
    Rect(CropRect),
    Reset(Reset),
}

/// Integer result rectangle or an explicit crop-only reset.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(transparent)]
pub struct PhotoCatalogCropEdit(Edit);

impl PhotoCatalogCropEdit {
    pub(super) fn resolve(self, source_size: [u32; 2]) -> Result<Option<Crop>, String> {
        let rect = match self.0 {
            Edit::Rect(rect) => rect,
            Edit::Reset(Reset { reset: true }) => return Ok(None),
            Edit::Reset(Reset { reset: false }) => {
                return Err("A catalog crop reset must be true".into());
            }
        };
        let crop = Crop { rect, source_size };
        if crop.is_full() {
            return Ok(None);
        }
        crop.validate()?;
        Ok(Some(crop))
    }
}

impl Crop {
    fn is_full(self) -> bool {
        self.rect.x == 0 && self.rect.y == 0 && self.result_size() == self.source_size
    }

    pub(super) fn result_size(self) -> [u32; 2] {
        [self.rect.width, self.rect.height]
    }

    pub(super) fn pixels(self) -> u64 {
        u64::from(self.rect.width) * u64::from(self.rect.height)
    }

    pub(super) fn validate(self) -> Result<(), String> {
        let [width, height] = self.source_size;
        crate::raster::validate_dimensions(width, height)?;
        let r = self.rect;
        if r.width == 0
            || r.height == 0
            || self.is_full()
            || r.x.checked_add(r.width).is_none_or(|right| right > width)
            || r.y
                .checked_add(r.height)
                .is_none_or(|bottom| bottom > height)
        {
            return Err(
                "Catalog crop must be a positive integer rectangle inside the full developed frame"
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn extract(self, rgba: &[u8]) -> Result<Vec<u8>, String> {
        self.validate()?;
        let [width, height] = self.source_size;
        let stride = width as usize * 4;
        if rgba.len() != stride * height as usize {
            return Err("Catalog crop source does not match its declared dimensions".into());
        }
        let mut output = Vec::new();
        output
            .try_reserve_exact(self.pixels() as usize * 4)
            .map_err(|_| "Cannot allocate catalog crop pixels")?;
        for row in rgba
            .chunks_exact(stride)
            .skip(self.rect.y as usize)
            .take(self.rect.height as usize)
        {
            let offset = self.rect.x as usize * 4;
            output.extend_from_slice(&row[offset..offset + self.rect.width as usize * 4]);
        }
        Ok(output)
    }
}
