use serde::{Deserialize, Serialize};

use super::{
    MAX_RASTER_EDIT_PIXELS, decode_rgba, digest, encode_image, pixel_count, validate_dimensions,
};
use crate::Document;

mod lens;
mod perspective;
pub use lens::{PhotoLensEdge, PhotoLensReport, PhotoRadialLens};
pub use perspective::{
    PHOTO_PERSPECTIVE_MAX_COORDINATE, PhotoInterpolation, PhotoPerspectiveCrop,
    PhotoPerspectiveReport,
};

const METERS_PER_INCH: f64 = 0.0254;
pub const PHOTO_MIN_PPI: f64 = 1.0;
pub const PHOTO_MAX_PPI: f64 = 10_000.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DensityUnit {
    Unknown,
    Meter,
}

/// PNG density expressed in the original integer units on each axis.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrintDensity {
    pub x_ppu: u32,
    pub y_ppu: u32,
    pub unit: DensityUnit,
}

impl PrintDensity {
    pub(crate) fn from_png(pixels: png::PixelDimensions) -> Option<Self> {
        let value = Self {
            x_ppu: pixels.xppu,
            y_ppu: pixels.yppu,
            unit: match pixels.unit {
                png::Unit::Unspecified => DensityUnit::Unknown,
                png::Unit::Meter => DensityUnit::Meter,
            },
        };
        value.validate().ok().map(|()| value)
    }

    pub(crate) fn validate(self) -> Result<(), String> {
        if self.x_ppu == 0 || self.y_ppu == 0 {
            return Err("Both PNG density axes must be positive integers".into());
        }
        Ok(())
    }

    pub(crate) fn png(self, scale: f64) -> Result<png::PixelDimensions, String> {
        let (unit, multiplier) = match self.unit {
            DensityUnit::Unknown => (png::Unit::Unspecified, 1.0),
            DensityUnit::Meter => (png::Unit::Meter, scale),
        };
        let scale_axis = |value: u32| {
            let scaled = (f64::from(value) * multiplier).round().max(1.0);
            (scaled <= f64::from(u32::MAX))
                .then_some(scaled as u32)
                .ok_or("PNG density exceeds the format limit at this export scale")
        };
        Ok(png::PixelDimensions {
            xppu: scale_axis(self.x_ppu)?,
            yppu: scale_axis(self.y_ppu)?,
            unit,
        })
    }

    fn metric(self) -> Option<[f64; 2]> {
        (self.unit == DensityUnit::Meter).then(|| [f64::from(self.x_ppu), f64::from(self.y_ppu)])
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoResolution {
    pub x_ppi: f64,
    pub y_ppi: f64,
}

impl PhotoResolution {
    fn density(self) -> Result<PrintDensity, String> {
        let pixels_per_meter = |ppi: f64| {
            if (PHOTO_MIN_PPI..=PHOTO_MAX_PPI).contains(&ppi) {
                Ok((ppi / METERS_PER_INCH).round() as u32)
            } else {
                Err("Use print resolutions from 1 to 10,000 pixels per inch")
            }
        };
        Ok(PrintDensity {
            x_ppu: pixels_per_meter(self.x_ppi)?,
            y_ppu: pixels_per_meter(self.y_ppi)?,
            unit: DensityUnit::Meter,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhotoDimensionEdit {
    SetDensity {
        resolution: PhotoResolution,
        #[serde(default)]
        keep_print_size: bool,
    },
    ClearDensity {},
    Resize {
        width: u32,
        height: u32,
        #[serde(default)]
        resolution: Option<PhotoResolution>,
    },
    Crop {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        #[serde(default)]
        target: Option<[u32; 2]>,
        #[serde(default)]
        resolution: Option<PhotoResolution>,
    },
    PerspectiveCrop {
        crop: PhotoPerspectiveCrop,
    },
    RadialLens {
        lens: PhotoRadialLens,
    },
}

#[derive(Serialize)]
pub struct PhotoDimensions {
    pub width: f64,
    pub height: f64,
    pub density: Option<PrintDensity>,
    pub ppi: Option<[f64; 2]>,
    pub print_mm: Option<[f64; 2]>,
    pub pixel_aspect_ratio: Option<[u32; 2]>,
    pub can_edit_pixels: bool,
}

impl Document {
    pub fn photo_dimensions(&self) -> PhotoDimensions {
        let density = self.print_density;
        let metric = density.and_then(PrintDensity::metric);
        PhotoDimensions {
            width: self.width,
            height: self.height,
            density,
            ppi: metric.map(|[x, y]| [x * METERS_PER_INCH, y * METERS_PER_INCH]),
            print_mm: metric.map(|[x, y]| [self.width * 1000.0 / x, self.height * 1000.0 / y]),
            pixel_aspect_ratio: density.map(|value| [value.y_ppu, value.x_ppu]),
            can_edit_pixels: self.photo_geometry().is_some(),
        }
    }

    fn photo_geometry(&self) -> Option<[u32; 2]> {
        let [layer] = self.layers.as_slice() else {
            return None;
        };
        let raster = layer.raster.as_ref()?;
        let size = [raster.width, raster.height];
        let native = size.map(f64::from);
        if [self.width, self.height] != native
            || [layer.width, layer.height] != native
            || layer.x != 0.0
            || layer.y != 0.0
            || layer.locked
            || layer.transform.is_some()
            || !layer.effects.is_empty()
            || raster.mask.is_some()
            || raster.sequence.is_some()
            || raster.is_smart()
            || self.depth_photo.is_some()
            || self.artboards.is_some()
            || !self.groups.is_empty()
            || self.timeline.is_some()
            || self.audio.is_some()
            || self.docs.is_some()
            || self.pdf.is_some()
            || self.sculpt.is_some()
            || self.sketch.is_some()
            || self.stencil.is_some()
            || self.publication.is_some()
            || self.inspection.is_some()
        {
            return None;
        }
        Some(size)
    }

    pub(crate) fn edit_photo_dimensions(
        &mut self,
        edit: PhotoDimensionEdit,
        processed: &mut u64,
    ) -> Result<(), String> {
        match edit {
            PhotoDimensionEdit::SetDensity {
                resolution,
                keep_print_size,
            } => {
                let density = resolution.density()?;
                if keep_print_size {
                    let previous = self
                        .print_density
                        .and_then(PrintDensity::metric)
                        .ok_or("A known physical density is required to keep the print size")?;
                    let [x, y] = density.metric().expect("new metric density");
                    let [width, height] = self.checked_photo_geometry()?;
                    let target = [
                        (f64::from(width) * x / previous[0]).round() as u32,
                        (f64::from(height) * y / previous[1]).round() as u32,
                    ];
                    self.change_photo_pixels([0, 0, width, height], target, processed)?;
                }
                self.print_density = Some(density);
            }
            PhotoDimensionEdit::ClearDensity {} => self.print_density = None,
            PhotoDimensionEdit::Resize {
                width,
                height,
                resolution,
            } => {
                let [old_width, old_height] = self.checked_photo_geometry()?;
                let density = resolution.map(PhotoResolution::density).transpose()?;
                self.change_photo_pixels(
                    [0, 0, old_width, old_height],
                    [width, height],
                    processed,
                )?;
                self.print_density = density.or(self.print_density);
            }
            PhotoDimensionEdit::Crop {
                x,
                y,
                width,
                height,
                target,
                resolution,
            } => {
                let [old_width, old_height] = self.checked_photo_geometry()?;
                if x.checked_add(width).is_none_or(|right| right > old_width)
                    || y.checked_add(height)
                        .is_none_or(|bottom| bottom > old_height)
                {
                    return Err("The crop must fit inside the current image".into());
                }
                let density = resolution.map(PhotoResolution::density).transpose()?;
                self.change_photo_pixels(
                    [x, y, width, height],
                    target.unwrap_or([width, height]),
                    processed,
                )?;
                self.print_density = density.or(self.print_density);
            }
            PhotoDimensionEdit::RadialLens { lens } => {
                let (report, next) = self.photo_radial_plan(lens, *processed)?;
                if lens.distortion != 0.0 {
                    self.remap_photo_pixels([report.width, report.height], |pixels, _| {
                        report.pixels(pixels)
                    })?;
                    *processed = next;
                }
            }
            PhotoDimensionEdit::PerspectiveCrop { crop } => {
                let (plan, next) = self.photo_perspective_plan(&crop, *processed)?;
                let target = [plan.report.width, plan.report.height];
                self.remap_photo_pixels(target, |pixels, _| plan.pixels(pixels))?;
                self.print_density = plan.report.density;
                *processed = next;
            }
        }
        Ok(())
    }

    /// Checks a correction and returns its geometry without changing the document.
    pub fn preview_photo_radial_lens(
        &self,
        lens: PhotoRadialLens,
    ) -> Result<PhotoLensReport, String> {
        Ok(self.photo_radial_plan(lens, 0)?.0)
    }

    /// Renders the PNG that exporting the applied correction would produce.
    pub fn preview_photo_radial_png(&self, lens: PhotoRadialLens) -> Result<Vec<u8>, String> {
        let mut preview = self.clone();
        preview.edit_photo_dimensions(PhotoDimensionEdit::RadialLens { lens }, &mut 0)?;
        preview.render_png(None, 1, None)
    }

    fn photo_radial_plan(
        &self,
        lens: PhotoRadialLens,
        processed: u64,
    ) -> Result<(PhotoLensReport, u64), String> {
        let size = self.photo_geometry().ok_or(
            "Lens correction requires an unlocked, unmasked, untransformed full-canvas 8-bit raster layer without groups or artboards",
        )?;
        validate_dimensions(size[0], size[1])?;
        let report = PhotoLensReport::new(size, self.print_density, lens)?;
        let originals = self.layers[0]
            .raster
            .as_ref()
            .is_some_and(|raster| raster.original.is_some());
        let cost = if lens.distortion == 0.0 {
            0
        } else {
            2 * pixel_count(size[0], size[1]) * (1 + u64::from(originals))
        };
        let next = processed + cost;
        if next > MAX_RASTER_EDIT_PIXELS {
            return Err("Lens correction exceeds the raster-edit pixel budget".into());
        }
        Ok((report, next))
    }

    /// Checks the crop and returns its output geometry without modifying the document.
    pub fn preview_photo_perspective_crop(
        &self,
        crop: &PhotoPerspectiveCrop,
    ) -> Result<PhotoPerspectiveReport, String> {
        Ok(self.photo_perspective_plan(crop, 0)?.0.report)
    }

    /// Renders the same PNG that exporting this crop after applying it would produce.
    pub fn preview_photo_perspective_png(
        &self,
        crop: PhotoPerspectiveCrop,
    ) -> Result<Vec<u8>, String> {
        let mut preview = self.clone();
        preview.edit_photo_dimensions(PhotoDimensionEdit::PerspectiveCrop { crop }, &mut 0)?;
        preview.render_png(None, 1, None)
    }

    fn photo_perspective_plan(
        &self,
        crop: &PhotoPerspectiveCrop,
        processed: u64,
    ) -> Result<(perspective::Plan, u64), String> {
        let [width, height] = self.photo_geometry().ok_or(
            "Perspective crop requires an unlocked, unmasked, untransformed full-canvas 8-bit raster layer without groups or artboards",
        )?;
        let plan = perspective::Plan::new([width, height], self.print_density, crop)?;
        let originals = self.layers[0]
            .raster
            .as_ref()
            .is_some_and(|raster| raster.original.is_some());
        let cost = (pixel_count(width, height)
            + pixel_count(plan.report.width, plan.report.height))
            * (1 + u64::from(originals));
        let next = processed + cost;
        if next > MAX_RASTER_EDIT_PIXELS {
            return Err("Perspective crop exceeds the raster-edit pixel budget".into());
        }
        Ok((plan, next))
    }

    fn checked_photo_geometry(&self) -> Result<[u32; 2], String> {
        self.photo_geometry().ok_or_else(|| {
            "Crop and resize require an unlocked, unmasked, untransformed full-canvas 8-bit raster layer without groups or artboards".into()
        })
    }

    fn change_photo_pixels(
        &mut self,
        crop: [u32; 4],
        target: [u32; 2],
        processed: &mut u64,
    ) -> Result<(), String> {
        let [x, y, width, height] = crop;
        let [new_width, new_height] = target;
        validate_dimensions(width, height)?;
        validate_dimensions(new_width, new_height)?;
        let raster = self.layers[0]
            .raster
            .as_ref()
            .expect("checked raster canvas");
        if [x, y, width, height] == [0, 0, raster.width, raster.height] && [width, height] == target
        {
            return Ok(());
        }
        let cost = (pixel_count(raster.width, raster.height) + pixel_count(new_width, new_height))
            * (1 + u64::from(raster.original.is_some()));
        let next = *processed + cost;
        if next > MAX_RASTER_EDIT_PIXELS {
            return Err("Crop or resize exceeds the raster-edit pixel budget".into());
        }
        self.remap_photo_pixels(target, |pixels, stride| {
            Ok(sample_pixels(pixels, stride, crop, target))
        })?;
        *processed = next;
        Ok(())
    }

    fn remap_photo_pixels(
        &mut self,
        [new_width, new_height]: [u32; 2],
        remap: impl Fn(&[u8], u32) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let raster = self.layers[0]
            .raster
            .as_ref()
            .expect("checked raster canvas");
        let render_asset = |id: &str| {
            let asset = self
                .assets
                .image(id)
                .ok_or("The current Photo asset is missing")?;
            let (source_width, _, pixels) = decode_rgba(&asset.png, true)?;
            let output = remap(&pixels, source_width)?;
            let image = encode_image(new_width, new_height, output)?;
            Ok::<_, String>((digest(&image.png), image))
        };
        let (current, image) = render_asset(&raster.asset)?;
        let original = raster.original.as_deref().map(render_asset).transpose()?;
        self.assets.insert(current.clone(), image);
        let layer = &mut self.layers[0];
        let raster = layer.raster.as_mut().expect("checked raster canvas");
        raster.asset = current;
        raster.original = original.map(|(id, image)| {
            self.assets.insert(id.clone(), image);
            id
        });
        raster.width = new_width;
        raster.height = new_height;
        layer.width = f64::from(new_width);
        layer.height = f64::from(new_height);
        self.width = layer.width;
        self.height = layer.height;
        Ok(())
    }
}

fn sample_pixels(source: &[u8], stride: u32, crop: [u32; 4], target: [u32; 2]) -> Vec<u8> {
    let [x, y, w, h] = crop;
    let [width, height] = target;
    let sample =
        |coordinate: u32, extent: u32, output: u32| ((2 * coordinate + 1) * extent) / (2 * output);
    let mut pixels = Vec::with_capacity(4 * pixel_count(width, height) as usize);
    for row in 0..height {
        let line = y + sample(row, h, height);
        for column in 0..width {
            let index = 4 * ((line * stride + x + sample(column, w, width)) as usize);
            pixels.extend_from_slice(&source[index..index + 4]);
        }
    }
    pixels
}
