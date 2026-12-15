//! Layout values shared by the raster and editable PowerPoint outputs.

use super::{SlideLayout, SlideTheme};

pub(super) const WIDTH: u32 = 960;
pub(super) const HEIGHT: u32 = 540;
pub(super) const SIDES: f64 = 76.8;
pub(super) const TOP: f64 = 67.2;
pub(super) const WIDE: f64 = WIDTH as f64 - SIDES * 2.0;
pub(super) const BOTTOM: f64 = HEIGHT as f64 - TOP;
pub(super) const COLUMN_GAP: f64 = 38.4;
pub(super) const TEXT_GAP: f64 = 28.8;

pub(super) struct Palette {
    pub(super) name: &'static str,
    pub(super) background: &'static str,
    pub(super) ink: &'static str,
    pub(super) accent: &'static str,
}

impl From<SlideTheme> for Palette {
    fn from(value: SlideTheme) -> Self {
        match value {
            SlideTheme::Paper => Self {
                name: "Paper",
                background: "F7F1E5",
                ink: "26263F",
                accent: "754A42",
            },
            SlideTheme::Midnight => Self {
                name: "Midnight",
                background: "171D32",
                ink: "F5F6FF",
                accent: "A5B8FF",
            },
            SlideTheme::Citrus => Self {
                name: "Citrus",
                background: "F1F5A9",
                ink: "1F3022",
                accent: "4D6943",
            },
        }
    }
}

pub(super) struct Artwork {
    pub(super) background: &'static str,
    pub(super) ink: &'static str,
    pub(super) body_ink: &'static str,
    pub(super) title_size: f64,
    pub(super) body_size: f64,
    pub(super) centered: bool,
    pub(super) columns: bool,
    pub(super) has_body: bool,
    pub(super) blank: bool,
}

impl Artwork {
    pub(super) fn new(layout: SlideLayout, palette: &Palette) -> Self {
        let reversed = matches!(layout, SlideLayout::Section | SlideLayout::TitleOnly);
        let (background, ink) = if reversed {
            (palette.ink, palette.background)
        } else {
            (palette.background, palette.ink)
        };
        let large = matches!(layout, SlideLayout::Title | SlideLayout::Section);
        Self {
            background,
            ink,
            body_ink: if matches!(layout, SlideLayout::Title) {
                palette.accent
            } else {
                ink
            },
            title_size: if large { 72.96 } else { 51.84 },
            body_size: 25.44,
            centered: large || matches!(layout, SlideLayout::TitleOnly),
            columns: matches!(layout, SlideLayout::TwoColumn),
            has_body: !matches!(layout, SlideLayout::TitleOnly | SlideLayout::Blank),
            blank: matches!(layout, SlideLayout::Blank),
        }
    }

    pub(super) fn body_width(&self) -> f64 {
        if self.columns {
            (WIDE - COLUMN_GAP) * 0.5
        } else {
            WIDE
        }
    }
}
