//! Editable Draw interchange for bounded Animate timelines and SVG artwork.

use serde_json::{Value, json};

use crate::{Document, timeline::Timeline};

mod package;
mod svg;
mod xfl;

pub const DRAW_ANIMATION_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_XML_BYTES: usize = 4 * 1024 * 1024;
const MAX_INPUT_PARTS: usize = 256;
const MAX_IMPORTED_FRAMES: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawAnimationFormat {
    Fla,
    Xfl,
    Svg,
}

impl DrawAnimationFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "fla" => Some(Self::Fla),
            "xfl" => Some(Self::Xfl),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Fla => "fla",
            Self::Xfl => "xfl",
            Self::Svg => "svg",
        }
    }
}

/// Checked editable artwork and its losses, ready for project creation or a guarded update.
pub struct PreparedDrawAnimation {
    document: Document,
    report: Value,
}

impl PreparedDrawAnimation {
    /// Reads a zipped FLA, a packaged XFL tree, or SVG drawing data.
    pub fn read(
        bytes: &[u8],
        format: DrawAnimationFormat,
        scene: usize,
        svg_fps: Option<f64>,
    ) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > DRAW_ANIMATION_MAX_BYTES {
            return Err("Draw animation input must contain 1 byte through 16 MiB".into());
        }
        let (document, report) = match format {
            DrawAnimationFormat::Svg => {
                if scene != 1 {
                    return Err("SVG drawing input has one scene".into());
                }
                svg::read(bytes, svg_fps.unwrap_or(24.0))?
            }
            DrawAnimationFormat::Fla | DrawAnimationFormat::Xfl => {
                if svg_fps.is_some() {
                    return Err("Animate projects supply their own frame rate".into());
                }
                if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
                    return Err("legacy binary FLA is outside editable Draw import; supply an XFL project or a ZIP-based FLA".into());
                }
                if bytes.starts_with(b"PK\x03\x04") {
                    let mut package = package::Archive::read(bytes)?;
                    xfl::read(&mut package, scene)?
                } else if format == DrawAnimationFormat::Xfl
                    && bytes.first().is_some_and(|first| {
                        *first == b'<' || first.is_ascii_whitespace() || *first == 0xef
                    })
                {
                    let mut package = package::SingleXml(bytes);
                    xfl::read(&mut package, scene)?
                } else {
                    return Err("select the XFL project folder or a ZIP-based FLA containing DOMDocument.xml".into());
                }
            }
        };
        Self::finish(document, report, format)
    }

    /// Reads the browser-selected XFL tree as explicitly supplied XML parts.
    pub fn read_xfl_parts(parts: Vec<(String, Vec<u8>)>, scene: usize) -> Result<Self, String> {
        let mut package = package::Parts::read(parts)?;
        let (document, report) = xfl::read(&mut package, scene)?;
        Self::finish(document, report, DrawAnimationFormat::Xfl)
    }

    fn finish(
        document: Document,
        mut report: Value,
        format: DrawAnimationFormat,
    ) -> Result<Self, String> {
        document.validate()?;
        report["format"] = json!(format.name());
        Ok(Self { document, report })
    }

    pub fn report(&self) -> &Value {
        &self.report
    }

    pub fn preview_svg(&self, frame: u32) -> Result<String, String> {
        self.document.at_frame(frame)?.svg()
    }

    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        if !allow_loss
            && self.report["warnings"]
                .as_array()
                .is_some_and(|warnings| !warnings.is_empty())
        {
            return Err(
                "animation import has reported losses; inspect the preview and confirm them first"
                    .into(),
            );
        }
        Ok(self.document)
    }
}

fn timeline(fps: f64, frames: u32) -> Result<Timeline, String> {
    if frames > MAX_IMPORTED_FRAMES {
        return Err(format!(
            "editable animation import accepts at most {MAX_IMPORTED_FRAMES} frames per timeline"
        ));
    }
    let timeline = Timeline { fps, frames };
    timeline.validate()?;
    Ok(timeline)
}

fn xml(source: &[u8]) -> Result<roxmltree::Document<'_>, String> {
    if source.len() > MAX_XML_BYTES {
        return Err("animation XML exceeds 4 MiB".into());
    }
    let text = std::str::from_utf8(source).map_err(|_| "animation XML must be UTF-8")?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 45_000,
        ..Default::default()
    };
    let tree = roxmltree::Document::parse_with_options(text, options)
        .map_err(|error| format!("invalid animation XML: {error}"))?;
    if tree.descendants().any(|node| node.is_pi()) {
        return Err("XML processing instructions are outside animation import".into());
    }
    Ok(tree)
}
