use std::f64::consts::{FRAC_PI_2, PI};

use serde::{Deserialize, Serialize};

pub(super) const WINDOW_FRAMES: u32 = 32;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FadeSide {
    In,
    Out,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FadeShape {
    #[default]
    Linear,
    EqualPower,
    SCurve,
    Exponential,
    Logarithmic,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fade {
    pub(super) length: u32,
    pub(super) shape: FadeShape,
}

impl Fade {
    pub(super) fn gain(self, remaining: u32) -> f64 {
        if remaining >= self.length {
            return 1.0;
        }
        self.shape
            .gain_at(f64::from(remaining) / f64::from(self.length))
    }
}

impl FadeShape {
    pub(crate) fn gain_at(self, t: f64) -> f64 {
        match self {
            FadeShape::Linear => t,
            FadeShape::EqualPower => (FRAC_PI_2 * t).sin(),
            FadeShape::SCurve => (1.0 - (PI * t).cos()) / 2.0,
            FadeShape::Exponential => t.powi(3),
            FadeShape::Logarithmic => 1.0 - (1.0 - t).powi(3),
        }
    }
}
