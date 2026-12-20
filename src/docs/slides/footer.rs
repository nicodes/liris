use serde::{Deserialize, Serialize};

use super::{Deck, Document, Slide, SlideLayout};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SlideFooter {
    pub text: String,
    pub numbers: bool,
    pub skip_title: bool,
}

impl SlideFooter {
    pub(super) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if self.text.chars().count() > 64
            || self
                .text
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
            || (!self.text.is_empty() && self.text.trim().is_empty())
        {
            return Err("Slide footer must be empty or one line of up to 64 characters".into());
        }
        Ok(())
    }

    pub(super) fn visible_on(&self, title: bool) -> bool {
        !(self.skip_title && title)
    }
}

impl Deck {
    pub(super) fn is_title_slide(&self, slide: &Slide) -> bool {
        if let Some(local) = &slide.custom {
            self.masters
                .layouts
                .get(&local.layout)
                .is_some_and(|layout| layout.title_slide)
        } else {
            matches!(slide.layout, SlideLayout::Title)
        }
    }
}

impl Document {
    pub(crate) fn set_slide_footer(&mut self, footer: SlideFooter) -> Result<(), String> {
        footer.validate()?;
        self.deck_or_create().footer = footer;
        Ok(())
    }
}

pub(super) const TOP: f64 = 500.0;
pub(super) const HEIGHT: f64 = 20.0;
pub(super) const SIZE: f64 = 14.0;
pub(super) const TEXT_FRAME: [f64; 2] = [130.0, 700.0];
pub(super) const NUMBER_FRAME: [f64; 2] = [830.0, 54.0];

pub(super) fn ink([red, green, blue]: [f32; 3]) -> &'static str {
    let linear = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    let brightness = 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue);
    if brightness > 0.179 {
        "000000"
    } else {
        "FFFFFF"
    }
}
