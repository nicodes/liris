//! Manual catalog optics on the original-size developed raster.

use serde::{Deserialize, Serialize};

use crate::{PhotoLensEdge, PhotoLensReport, PhotoRadialLens, present, raster::dng};

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Optics {
    pub(super) distortion: f64,
    pub(super) vignetting: f64,
}

impl Optics {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(-100.0..=100.0).contains(&self.distortion)
            || !(-100.0..=100.0).contains(&self.vignetting)
        {
            return Err(
                "Catalog distortion and corner illumination must be between -100 and 100".into(),
            );
        }
        Ok(())
    }

    pub(super) fn render(
        self,
        mut rgba: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        if self.vignetting != 0.0 {
            dng::corner_light(&mut rgba, width, height, self.vignetting);
        }
        if self.distortion == 0.0 {
            return Ok(rgba);
        }
        PhotoLensReport::new(
            [width, height],
            None,
            PhotoRadialLens {
                distortion: self.distortion,
                edge: PhotoLensEdge::Extend,
            },
        )?
        .pixels(&rgba)
    }

    pub(super) fn passes(self) -> u64 {
        (self.vignetting != 0.0) as u64 + (self.distortion != 0.0) as u64
    }
}

/// Partial manual lens settings for a catalog photo.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoOpticsEdit {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    distortion: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    vignetting: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reset: bool,
}

impl PhotoOpticsEdit {
    pub(super) fn apply(self, current: Optics) -> Result<Optics, String> {
        let custom = self.distortion.is_some() || self.vignetting.is_some();
        if self.reset && !custom {
            return Ok(Optics::default());
        }
        if self.reset || !custom {
            return Err(
                "Supply distortion or corner illumination, or reset optics by itself".into(),
            );
        }
        let settings = Optics {
            distortion: self.distortion.unwrap_or(current.distortion),
            vignetting: self.vignetting.unwrap_or(current.vignetting),
        };
        settings.validate()?;
        Ok(settings)
    }
}
