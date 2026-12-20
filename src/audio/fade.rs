use std::f64::consts::{FRAC_PI_2, PI};

use serde::{Deserialize, Serialize};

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
    // Distance already elapsed in the original curve, measured from this clip edge.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    pub(super) phase: Option<u32>,
}

impl Fade {
    pub(super) fn retain(self, shift: u32, length: u32, first: u32) -> Option<Self> {
        let phase = self.phase.unwrap_or(0) + shift;
        if shift == 0 && self.phase.is_none() && self.length <= length {
            return Some(self);
        }
        (phase + first < self.length).then_some(Self {
            phase: (phase != 0 || self.length > length).then_some(phase),
            ..self
        })
    }

    pub(super) fn active_span(self) -> u32 {
        self.length - self.phase.unwrap_or(0)
    }

    pub(super) fn gain(self, distance: u32) -> f64 {
        let remaining = distance + self.phase.unwrap_or(0);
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
