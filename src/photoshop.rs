//! Editable 8-bit RGB Photoshop raster layer interchange.

use crate::{Blend, Document, PNG_MAX_DIMENSION, PNG_MAX_PIXELS};

mod packbits;
mod read;
mod write;

#[cfg(test)]
mod tests;

/// Maximum encoded size for a Photoshop PSD or PSB file.
pub const PHOTOSHOP_MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_LAYERS: usize = 128;
const MAX_LAYER_PIXELS: u64 = 16_000_000;
const MAGIC: &[u8; 4] = b"8BPS";
const BLEND_MODES: &[([u8; 4], Blend)] = &[
    (*b"norm", Blend::Normal),
    (*b"mul ", Blend::Multiply),
    (*b"scrn", Blend::Screen),
    (*b"over", Blend::Overlay),
    (*b"dark", Blend::Darken),
    (*b"lite", Blend::Lighten),
    (*b"div ", Blend::ColorDodge),
    (*b"idiv", Blend::ColorBurn),
    (*b"hLit", Blend::HardLight),
    (*b"sLit", Blend::SoftLight),
    (*b"diff", Blend::Difference),
    (*b"smud", Blend::Exclusion),
    (*b"hue ", Blend::Hue),
    (*b"sat ", Blend::Saturation),
    (*b"colr", Blend::Color),
    (*b"lum ", Blend::Luminosity),
];

/// Photoshop document version to read or write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhotoshopFormat {
    /// Standard Photoshop document.
    Psd,
    /// Photoshop large document.
    Psb,
}

impl PhotoshopFormat {
    pub(crate) fn version(self) -> u16 {
        match self {
            Self::Psd => 1,
            Self::Psb => 2,
        }
    }
}

impl Document {
    /// Imports an 8-bit RGB Photoshop document as native editable raster layers.
    pub fn from_photoshop(bytes: &[u8], format: PhotoshopFormat) -> Result<Self, String> {
        if bytes.len() > PHOTOSHOP_MAX_BYTES {
            return Err("Photoshop input exceeds the 32 MiB file limit".into());
        }
        read::document(bytes, format)
    }

    /// Exports the editable raster layers and a composite preview.
    pub fn export_photoshop(&self, format: PhotoshopFormat) -> Result<Vec<u8>, String> {
        self.export_photoshop_cancellable(format, || false)
    }

    /// Exports Photoshop layers, checking for cancellation between layers and rows.
    pub fn export_photoshop_cancellable(
        &self,
        format: PhotoshopFormat,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.require_flattenable_export()?;
        if !self.board_color_modes.is_empty() {
            return Err("Editable PSD and PSB cannot preserve artboard color modes. Export a rendered image to keep the current colors.".into());
        }
        write::document(self, format, &mut cancelled)
    }
}

#[derive(Clone, Copy)]
struct Size {
    width: u32,
    height: u32,
}

impl Size {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        if !(1..=PNG_MAX_DIMENSION).contains(&width)
            || !(1..=PNG_MAX_DIMENSION).contains(&height)
            || u64::from(width) * u64::from(height) > PNG_MAX_PIXELS
        {
            return Err(format!(
                "Photoshop dimensions require 1 to {PNG_MAX_DIMENSION} pixels per axis and at most {PNG_MAX_PIXELS} pixels"
            ));
        }
        Ok(Self { width, height })
    }

    fn pixels(self) -> usize {
        self.width as usize * self.height as usize
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Bounds {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
}

impl Bounds {
    fn size(self) -> Result<Size, String> {
        let width = self.right.abs_diff(self.left);
        let height = self.bottom.abs_diff(self.top);
        if self.bottom <= self.top || self.right <= self.left {
            return Err("Photoshop layer or mask bounds must have positive area".into());
        }
        Size::new(width, height)
    }

    fn contains(self, other: Self) -> bool {
        self.top <= other.top
            && self.left <= other.left
            && self.bottom >= other.bottom
            && self.right >= other.right
    }

    fn shifted(self, layer: Self) -> Result<Self, String> {
        let translate = |coord: i32, origin| {
            coord
                .checked_add(origin)
                .ok_or("Photoshop mask offset exceeds signed 32-bit coordinates")
        };
        Ok(Self {
            top: translate(self.top, layer.top)?,
            left: translate(self.left, layer.left)?,
            bottom: translate(self.bottom, layer.top)?,
            right: translate(self.right, layer.left)?,
        })
    }
}

fn charge(pixels: &mut u64, size: Size, mask: bool) -> Result<(), String> {
    *pixels += size.pixels() as u64 * if mask { 2 } else { 1 };
    if *pixels > MAX_LAYER_PIXELS {
        return Err(format!(
            "Photoshop layers and masks exceed the {MAX_LAYER_PIXELS} decoded pixel budget"
        ));
    }
    Ok(())
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("Photoshop export cancelled".into())
    } else {
        Ok(())
    }
}
