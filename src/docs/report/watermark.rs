use serde::{Deserialize, Serialize};

use super::{ReportPaper, check_text, within};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WatermarkTypeface {
    #[default]
    Sans,
    Inter,
}

impl WatermarkTypeface {
    pub(super) fn word_name(self) -> &'static str {
        match self {
            Self::Sans => "DejaVu Sans",
            Self::Inter => "Inter",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportWatermark {
    pub text: String,
    pub color: String,
    pub opacity: f32,
    pub diagonal: bool,
    #[serde(default)]
    pub typeface: WatermarkTypeface,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_points: Option<[f32; 2]>,
}

impl ReportWatermark {
    pub(super) fn validate(&self) -> Result<(), String> {
        check_text(&self.text, 512)?;
        if self.text.trim().is_empty()
            || self.text.chars().count() > 128
            || self
                .text
                .chars()
                .any(|ch| matches!(ch, '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}'))
        {
            return Err("report watermark needs between 1 and 128 characters on one line".into());
        }
        if self.color.len() != 7
            || !self.color.starts_with('#')
            || !self.color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err("report watermark color must be #RRGGBB".into());
        }
        if !within(self.opacity, 0.0, 1.0) {
            return Err("report watermark opacity must be between 0 and 1".into());
        }
        if self.box_points.is_some_and(|dimensions| {
            !dimensions
                .into_iter()
                .all(|value| within(value, 1.0, 2000.0))
        }) {
            return Err("report watermark box dimensions must be 1–2000 points".into());
        }
        Ok(())
    }

    pub(super) fn dimensions(&self, paper: &ReportPaper) -> [f32; 2] {
        self.box_points.unwrap_or_else(|| {
            let width = if self.diagonal {
                paper.width.min(paper.height) * 0.82
            } else {
                paper.width / 2.0
            };
            [width, width / 5.5]
        })
    }
}
