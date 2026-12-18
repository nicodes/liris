use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use super::{
    FontRef, LocationRef, MAX_OUTLINE_BYTES, MAX_SEGMENTS, MetadataProvider, Outline, PathData,
    ShaperFont, Size, pay,
    pool::{EmbeddedFont, FontPool},
    shape_line,
};
use skrifa::outline::{DrawSettings, OutlineGlyphCollection};
use skrifa::raw::TableProvider;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StoryAlign {
    #[default]
    Left,
    Center,
    Right,
}

pub(crate) struct StoryInk {
    pub(crate) path: PathData,
    pub(crate) width: f64,
}

pub(crate) struct StoryFont<'a> {
    font: &'a EmbeddedFont,
    outlines: OutlineGlyphCollection<'a>,
    scale: f64,
    baseline: f64,
    typographic_ascent: f64,
    cap_height: f64,
    em_box_top: f64,
    x_height: f64,
    pub(crate) height: f64,
}

impl<'a> StoryFont<'a> {
    pub(crate) fn family(&self) -> &str {
        &self.font.family
    }

    pub(crate) fn new(fonts: &'a FontPool, id: Option<&str>, size: f64) -> Result<Self, String> {
        static DEFAULT: OnceLock<Result<EmbeddedFont, String>> = OnceLock::new();
        let font = match id {
            Some(id) => fonts.get(id)?,
            None => DEFAULT
                .get_or_init(|| {
                    EmbeddedFont::new(
                        include_bytes!("../docs/slides/fonts/DejaVuSans.ttf").to_vec(),
                    )
                })
                .as_ref()
                .map_err(Clone::clone)?,
        };
        let face = FontRef::new(&font.bytes).map_err(|_| "cannot parse embedded story font")?;
        let metrics = face.metrics(Size::unscaled(), LocationRef::default());
        let scale = size / f64::from(metrics.units_per_em);
        let baseline = f64::from(metrics.ascent) * scale;
        let height = (f64::from(metrics.ascent) - f64::from(metrics.descent)) * scale;
        if !scale.is_finite() || scale <= 0.0 || !height.is_finite() || height <= 0.0 {
            return Err("story font has invalid text metrics".into());
        }
        let glyphs = face.glyph_metrics(Size::unscaled(), LocationRef::default());
        let charmap = face.charmap();
        let glyph_height = |character| {
            glyphs
                .bounds(charmap.map(character as u32)?)
                .map(|bounds| bounds.y_max)
        };
        let resolve_height = |metric: Option<f32>, character| {
            baseline_height(metric, || glyph_height(character), scale, baseline)
        };
        let typo = face
            .os2()
            .ok()
            .map(|table| f32::from(table.s_typo_ascender()));
        let cap_height = resolve_height(metrics.cap_height, 'H');
        Ok(Self {
            font,
            outlines: face.outline_glyphs(),
            scale,
            baseline,
            typographic_ascent: resolve_height(typo, 'd'),
            cap_height,
            em_box_top: (size + cap_height) * 0.5,
            x_height: resolve_height(metrics.x_height, 'x'),
            height,
        })
    }

    pub(crate) fn width(&self, text: &str, work: &mut usize) -> Result<f64, String> {
        self.width_scaled(text, 1.0, work)
    }

    pub(crate) fn width_scaled(
        &self,
        text: &str,
        ratio: f64,
        work: &mut usize,
    ) -> Result<f64, String> {
        pay(work, text.len())?;
        let line = shape_line(
            &ShaperFont::new(&self.font.shaper),
            text,
            self.scale * ratio,
            0.0,
        )?;
        pay(work, line.glyphs.len())?;
        Ok(line.width)
    }

    pub(crate) fn outline(&self, text: &str, work: &mut usize) -> Result<Option<StoryInk>, String> {
        self.outline_scaled(text, 1.0, work)
    }

    pub(crate) fn baseline(&self) -> f64 {
        self.baseline
    }

    pub(crate) fn typographic_ascent(&self) -> f64 {
        self.typographic_ascent
    }

    pub(crate) fn cap_height(&self) -> f64 {
        self.cap_height
    }

    pub(crate) fn em_box_top(&self) -> f64 {
        self.em_box_top
    }

    pub(crate) fn x_height(&self) -> f64 {
        self.x_height
    }

    pub(crate) fn outline_scaled(
        &self,
        text: &str,
        ratio: f64,
        work: &mut usize,
    ) -> Result<Option<StoryInk>, String> {
        if text.chars().all(char::is_whitespace) {
            return Ok(None);
        }
        pay(work, text.len())?;
        let scale = self.scale * ratio;
        let line = shape_line(&ShaperFont::new(&self.font.shaper), text, scale, 0.0)?;
        pay(work, line.glyphs.len())?;
        let mut outline = Outline {
            scale,
            paint: true,
            ..Outline::default()
        };
        for glyph in line.glyphs {
            let count = self
                .font
                .glyph_work
                .get(glyph.id.to_u32() as usize)
                .ok_or("story glyph is outside the embedded font")?;
            pay(work, *count)?;
            outline.x = glyph.position + glyph.x_offset;
            outline.y = self.baseline * ratio - glyph.y;
            self.outlines
                .get(glyph.id)
                .ok_or("story glyph has no readable outline")?
                .draw(
                    DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                    &mut outline,
                )
                .map_err(|error| format!("invalid story font outline: {error}"))?;
            if outline.invalid
                || outline.segments > MAX_SEGMENTS
                || outline.path.len() > MAX_OUTLINE_BYTES
            {
                return Err("story outline exceeds the supported range".into());
            }
        }
        if !outline.drawable {
            return Ok(None);
        }
        let path = PathData::try_from(outline.path)?;
        Ok(Some(StoryInk {
            path,
            width: line.width,
        }))
    }
}

fn baseline_height(
    metric: Option<f32>,
    glyph: impl FnOnce() -> Option<f32>,
    scale: f64,
    fallback: f64,
) -> f64 {
    metric
        .filter(|value| *value > 0.0)
        .or_else(|| glyph().filter(|value| *value > 0.0))
        .map_or(fallback, |value| f64::from(value) * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn story_baseline_metrics_use_the_embedded_face_or_glyph_fallback() {
        let mut fonts = FontPool::default();
        let bold = STANDARD.encode(include_bytes!("../docs/slides/fonts/DejaVuSerif-Bold.ttf"));
        let id = fonts.add_base64(&bold).unwrap();
        let sans = StoryFont::new(&fonts, None, 32.0).unwrap();
        let serif = StoryFont::new(&fonts, Some(&id), 32.0).unwrap();
        assert_eq!(sans.typographic_ascent(), 1556.0 / 64.0);
        assert_eq!(serif.typographic_ascent(), 1556.0 / 64.0);
        assert_ne!(serif.baseline(), sans.baseline());
        assert_eq!(sans.x_height(), 1120.0 / 64.0);
        assert_eq!(serif.x_height(), 1063.0 / 64.0);
        assert_eq!(baseline_height(None, || Some(8.0), 2.0, 27.0), 16.0);
        assert_eq!(baseline_height(Some(0.0), || None, 2.0, 27.0), 27.0);
    }
}
