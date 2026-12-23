use std::{collections::HashMap, fmt::Write};

use harfrust::{Buffer, ShapeOptions, ShaperFont, shape};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};

use super::{
    Blend, Document, FillRule, Layer, PathData, Shape, StrokeStyle, default_stroke,
    default_stroke_width, present,
};

mod activation;
pub use activation::FONT_SESSION_MAX_FACES;
mod baseline;
use baseline::{Baseline, BaselinePatch, BaselinePlan};
mod browser;
mod collections;
mod fit;
mod labels;
pub(crate) use labels::{FontLabelEdit, FontLabels};
mod glyf_limits;
mod title_holds;
pub(crate) use collections::{
    AddFont, AddFontCollection, AddFontFamily, FontCollection, SetFontCollection,
    deserialize_collections,
};
pub use collections::{
    FONT_COLLECTION_DEFAULT_COLOR, FONT_COLLECTION_MAX_NAME_CHARS, FONT_MAX_COLLECTIONS,
};
pub use fit::TextReport;
use fit::{FitEdit, TextFit, Vertical};
use title_holds::{ShapedTitle, TitleKey};
mod variations;
pub use browser::{
    FONT_DEFAULT_SAMPLE, FONT_MAX_BYTES, FONT_SAMPLE_MAX_CHARS, inspect_font, preview_font,
    preview_font_with_axes, validate_font_sample,
};
pub use variations::{FONT_MAX_VARIATION_AXES, FontAxes};
mod pool;
mod story;
pub use pool::{FONT_MAX_PROJECT_BYTES, FONT_MAX_PROJECT_FACES};
pub(crate) use pool::{FontPool, FontRecord};
pub(crate) use story::{StoryAlign, StoryFont};

/// Maximum size of an embedded TrueType outline font.
pub const FONT_IMPORT_MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_TEXT_SCALARS: usize = 1024;
const MAX_TEXT_LINES: usize = 64;
const MAX_GLYPHS: usize = 4096;
const MAX_SEGMENTS: usize = 32_768;
const MAX_OUTLINE_BYTES: usize = 1024 * 1024;
const EMPTY_TEXT_PATH: &str = "M0 0 L0 0";
pub(super) const MAX_LAYOUT_WORK: usize = 1_000_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Typography {
    pub(super) text: String,
    pub(super) font: String,
    #[serde(default, skip_serializing_if = "FontAxes::is_empty")]
    axes: FontAxes,
    pub(super) family: String,
    pub(super) style: String,
    pub(super) size: f64,
    pub(super) tracking: f64,
    pub(super) leading: f64,
    align: Align,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    baseline: Option<Baseline>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    overflow: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    fit: Option<TextFit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    title_keys: Vec<TitleKey>,
    #[serde(skip)]
    title_layouts: Vec<ShapedTitle>,
    #[serde(skip)]
    work: usize,
}

impl Typography {
    pub(crate) fn editable_presentation_text(&self) -> bool {
        self.baseline.is_none() && self.tracking == 0.0 && self.axes.is_empty()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AddText {
    pub(super) id: String,
    text: String,
    #[serde(default, deserialize_with = "present")]
    font_data: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
    #[serde(default)]
    axes: FontAxes,
    x: f64,
    y: f64,
    #[serde(default, deserialize_with = "present")]
    size: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    fit_width: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    fit_height: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    max_size: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    vertical: Option<Vertical>,
    #[serde(default)]
    tracking: f64,
    #[serde(default = "default_leading")]
    leading: f64,
    #[serde(default)]
    align: Align,
    #[serde(default = "default_fill")]
    fill: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AddTitle {
    id: String,
    text: String,
    start: u32,
    end: u32,
    x: f64,
    y: f64,
    #[serde(default = "default_size")]
    size: f64,
    #[serde(default)]
    align: Align,
    #[serde(default = "title_fill")]
    fill: String,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font_data: Option<String>,
}

fn title_fill() -> String {
    "#ffffff".into()
}

fn local_video_font() -> Result<&'static (FontPool, String), String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::sync::LazyLock;

    static FACE: LazyLock<Result<(FontPool, String), String>> = LazyLock::new(|| {
        // This is the existing licensed Slides font, shared without copying the asset.
        let bytes = include_bytes!("docs/slides/fonts/DejaVuSans.ttf");
        let mut pool = FontPool::default();
        let id = pool.add_base64(&STANDARD.encode(bytes))?;
        Ok((pool, id))
    });
    FACE.as_ref().map_err(Clone::clone)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TextOnPath {
    pub(super) id: String,
    text: String,
    #[serde(default, deserialize_with = "present")]
    font_data: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
    #[serde(default)]
    axes: FontAxes,
    #[serde(default = "default_size")]
    size: f64,
    #[serde(default)]
    tracking: f64,
    #[serde(default)]
    align: Align,
    #[serde(default = "default_fill")]
    fill: String,
    #[serde(default)]
    start: f64,
    #[serde(default = "default_end")]
    end: f64,
    #[serde(default)]
    offset: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetText {
    pub(super) id: String,
    #[serde(default, deserialize_with = "present")]
    text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font_data: Option<String>,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
    #[serde(default, deserialize_with = "present")]
    axes: Option<FontAxes>,
    #[serde(default, deserialize_with = "present")]
    size: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    tracking: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    leading: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    align: Option<Align>,
    #[serde(default, deserialize_with = "present")]
    baseline: Option<BaselinePatch>,
    #[serde(default, deserialize_with = "present")]
    fit_width: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    fit_height: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    max_size: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    vertical: Option<Vertical>,
}

impl SetText {
    pub(super) fn content(id: String, text: String) -> Self {
        Self {
            id,
            text: Some(text),
            font_data: None,
            font: None,
            axes: None,
            size: None,
            tracking: None,
            leading: None,
            align: None,
            baseline: None,
            fit_width: None,
            fit_height: None,
            max_size: None,
            vertical: None,
        }
    }
}

const FIT_OR_SIZE: &str =
    "text has an exact size or fits a box; use max_size to limit the size in a box";

fn default_size() -> f64 {
    32.0
}

fn default_leading() -> f64 {
    1.2
}

fn default_end() -> f64 {
    1.0
}

fn default_fill() -> String {
    "#000000".into()
}

impl Typography {
    pub(super) fn component_text(&self) -> &str {
        &self.text
    }

    pub(super) fn component_path_bound(&self) -> bool {
        self.baseline.is_some()
    }

    fn validate(&self) -> Result<(), String> {
        if !(0.1..=1296.0).contains(&self.size) {
            return Err("text size must be finite and between 0.1 and 1296 pixels".into());
        }
        if !(-500.0..=5000.0).contains(&self.tracking) {
            return Err("text tracking must be finite and between -500 and 5000".into());
        }
        if !(0.5..=10.0).contains(&self.leading) {
            return Err("text leading must be finite and between 0.5 and 10".into());
        }
        if let Some(fit) = &self.fit {
            fit.validate()?;
        }
        if self.baseline.is_some() && self.text.contains('\n') {
            return Err("text on a path supports a single line".into());
        }
        if self.text.len() > 4 * MAX_TEXT_SCALARS
            || self.text.chars().count() > MAX_TEXT_SCALARS
            || self.text.split('\n').count() > MAX_TEXT_LINES
            || self.text.chars().any(|ch| ch.is_control() && ch != '\n')
        {
            return Err(format!(
                "text supports at most {MAX_TEXT_SCALARS} Unicode scalars and {MAX_TEXT_LINES} LF-separated lines without control characters"
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct LayoutValidation {
    seen: HashMap<[u8; 32], usize>,
    title_layouts: HashMap<[u8; 32], ShapedTitle>,
    work: usize,
}

impl LayoutValidation {
    pub(super) fn validate(
        &mut self,
        layers: &mut [Layer],
        fonts: &FontPool,
    ) -> Result<(), String> {
        for layer in layers {
            let Some(text) = &mut layer.typography else {
                continue;
            };
            if !matches!(layer.kind, Shape::Path) {
                return Err("editable text must use a path layer".into());
            }
            let path = layer
                .d
                .as_ref()
                .ok_or("text layer is missing its outlines")?;
            let width = layer
                .view_width
                .ok_or("text layer is missing its logical width")?;
            let height = layer
                .view_height
                .ok_or("text layer is missing its logical height")?;
            let mut key = Sha256::new();
            let base = text.without_title_keys();
            key.update(
                serde_json::to_vec(base.as_ref().unwrap_or(text))
                    .map_err(|error| error.to_string())?,
            );
            key.update(width.to_le_bytes());
            key.update(height.to_le_bytes());
            key.update(path.as_str());
            let key = key.finalize().into();
            if let Some(&work) = self.seen.get(&key) {
                text.work = work;
            } else {
                let before = self.work;
                let layout = Layout::new(text, fonts, &mut self.work)?;
                let point_bounds_mismatch =
                    text.baseline.is_none() && (layout.width != width || layout.height != height);
                if point_bounds_mismatch
                    || layout.overflow != text.overflow
                    || layout.path.as_str() != path.as_str()
                {
                    return Err(format!(
                        "text layer {:?} does not match its font outlines",
                        layer.id
                    ));
                }
                text.work = self.work - before;
                self.seen.insert(key, text.work);
            }
            self.read_title_layouts(text, fonts)?;
        }
        Ok(())
    }
}

fn pay(work: &mut usize, amount: usize) -> Result<(), String> {
    *work = work.saturating_add(amount);
    if *work > MAX_LAYOUT_WORK {
        return Err("text shaping exceeds the layout work limit".into());
    }
    Ok(())
}

struct Glyph {
    id: GlyphId,
    position: f64,
    x_offset: f64,
    advance: f64,
    y: f64,
}

struct Line {
    width: f64,
    glyphs: Vec<Glyph>,
}

fn shape_line(
    shaper: &ShaperFont<'_, '_>,
    content: &str,
    scale: f64,
    tracking: f64,
) -> Result<Line, String> {
    let mut buffer = Buffer::new();
    if content.is_empty() {
        return Ok(Line {
            width: 0.0,
            glyphs: Vec::new(),
        });
    }
    buffer.push_str(content);
    buffer.guess_segment_properties();
    shape(shaper, &mut buffer, ShapeOptions::new())
        .map_err(|error| format!("cannot shape embedded font: {error}"))?;
    if buffer.len() > MAX_GLYPHS {
        return Err("text exceeds the shaped glyph limit".into());
    }
    let mut previous = None;
    let mut x = 0.0;
    let mut glyphs = Vec::with_capacity(buffer.len());
    for (info, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
        if info.glyph_id == 0 {
            return Err(format!(
                "embedded font is missing a glyph near {content:?} at byte {}",
                info.cluster
            ));
        }
        if previous.is_some_and(|cluster| cluster != info.cluster) {
            x += tracking;
        }
        glyphs.push(Glyph {
            id: GlyphId::new(info.glyph_id),
            position: x,
            x_offset: f64::from(position.x_offset) * scale,
            advance: f64::from(position.x_advance) * scale,
            y: f64::from(position.y_offset) * scale,
        });
        x += f64::from(position.x_advance) * scale;
        previous = Some(info.cluster);
    }
    Ok(Line {
        width: x.max(0.0),
        glyphs,
    })
}

#[derive(Debug)]
struct Layout {
    width: f64,
    height: f64,
    path: PathData,
    overflow: Option<bool>,
}

impl Layout {
    /// The box around the drawn letters, in the coordinates of the layer.
    fn ink(&self) -> kurbo::Rect {
        use kurbo::Shape as _;
        crate::stroke_style::fixed::bez_path(&self.path).bounding_box()
    }

    fn new(text: &Typography, fonts: &FontPool, work: &mut usize) -> Result<Self, String> {
        Self::with_font(text, fonts.get(&text.font)?, work)
    }

    fn with_font(
        text: &Typography,
        font: &pool::EmbeddedFont,
        work: &mut usize,
    ) -> Result<Self, String> {
        Self::shape(text, font, work, false)
    }

    // Only an explicitly empty held value can hide a timed title.
    fn held_value(text: &Typography, fonts: &FontPool, work: &mut usize) -> Result<Self, String> {
        Self::shape(text, fonts.get(&text.font)?, work, text.text.is_empty())
    }

    fn shape(
        text: &Typography,
        font: &pool::EmbeddedFont,
        work: &mut usize,
        allow_empty: bool,
    ) -> Result<Self, String> {
        text.validate()?;
        pay(work, text.text.len())?;
        let face = FontRef::new(&font.bytes).map_err(|_| "cannot parse embedded font")?;
        let normalized = text.axes.location(&face, &font.axes)?;
        let location = LocationRef::new(normalized.coords());
        let metrics = face.metrics(Size::unscaled(), location);
        let scale = text.size / f64::from(metrics.units_per_em);
        let baseline = f64::from(metrics.ascent) * scale;
        let line_height = (f64::from(metrics.ascent) - f64::from(metrics.descent)) * scale;
        let instance = (!normalized.coords().is_empty()).then(|| {
            font.shaper
                .instance_builder()
                .normalized_coords(normalized.coords().iter().copied())
                .build()
        });
        let shaper = ShaperFont::new(instance.as_ref().unwrap_or(&font.shaper));
        let outlines = face.outline_glyphs();
        if !scale.is_finite() || scale <= 0.0 || line_height <= 0.0 {
            return Err("font has invalid text metrics".into());
        }
        let tracking = text.tracking * text.size / 1000.0;
        let mut lines = Vec::new();
        let mut total = 0;
        for content in text.text.split('\n') {
            let line = shape_line(&shaper, content, scale, tracking)?;
            total += line.glyphs.len();
            if total > MAX_GLYPHS {
                return Err("text exceeds the shaped glyph limit".into());
            }
            lines.push(line);
        }
        pay(work, total)?;
        let width = lines
            .iter()
            .map(|line| line.width)
            .fold(text.size / 1000.0, f64::max);
        let height = line_height + (lines.len() - 1) as f64 * text.leading * text.size;
        let path = text
            .baseline
            .as_ref()
            .map(|baseline| BaselinePlan::new(baseline, work))
            .transpose()?;
        let mut overflow = path.as_ref().map(|_| false);
        let mut outline = Outline {
            scale,
            ..Outline::default()
        };
        for (index, line) in lines.into_iter().enumerate() {
            let available = path.as_ref().map_or(width, |path| path.end - path.start);
            let slack = available - line.width;
            let alignment_space = slack.max(0.0);
            let shift = match text.align {
                Align::Left => 0.0,
                Align::Center => alignment_space * 0.5,
                Align::Right => alignment_space,
            };
            if let Some(overflow) = &mut overflow {
                *overflow |= slack < -1e-9;
            }
            let mut end_reached = false;
            for glyph in line.glyphs {
                let glyph_work = font
                    .glyph_work
                    .get(glyph.id.to_u32() as usize)
                    .ok_or("shaped glyph is out of bounds for the embedded font")?;
                pay(work, *glyph_work)?;
                outline.paint = true;
                if let Some(path) = &path {
                    let center_shift = glyph.advance * 0.5;
                    let center = path.start + shift + glyph.position + center_shift;
                    let last = path.start + shift + glyph.position + glyph.advance;
                    let tolerance = 1e-9;
                    if end_reached
                        || last > path.end + tolerance
                        || center < path.start - tolerance
                        || center > path.end + tolerance
                    {
                        *overflow.as_mut().expect("baseline overflow") = true;
                        end_reached = true;
                        outline.paint = false;
                    } else {
                        let (point, tangent) =
                            path.sample(center.clamp(path.start, path.end), work)?;
                        let x = glyph.x_offset - center_shift;
                        let y = path.offset - glyph.y;
                        outline.x = point.x + tangent.x * x - tangent.y * y;
                        outline.y = point.y + tangent.y * x + tangent.x * y;
                        outline.tangent = Some([tangent.x, tangent.y]);
                    }
                } else {
                    outline.x = shift + (glyph.position + glyph.x_offset);
                    outline.y = baseline + index as f64 * text.leading * text.size - glyph.y;
                }
                let before = outline.segments;
                let glyph = outlines
                    .get(glyph.id)
                    .ok_or("font glyph has no readable outline")?;
                glyph
                    .draw(
                        DrawSettings::unhinted(Size::unscaled(), location),
                        &mut outline,
                    )
                    .map_err(|error| format!("font contains a malformed glyph outline: {error}"))?;
                if outline.segments > MAX_SEGMENTS
                    || outline.path.len() > MAX_OUTLINE_BYTES
                    || outline.invalid
                {
                    return Err("text outline is too complex or outside the numeric range".into());
                }
                pay(work, outline.segments - before)?;
            }
        }
        if !allow_empty && (outline.segments == 0 || !outline.drawable) {
            return Err("text must contain a visible glyph".into());
        }
        Ok(Self {
            width,
            height,
            path: PathData::try_from(if outline.path.is_empty() {
                EMPTY_TEXT_PATH.into()
            } else {
                outline.path
            })?,
            overflow,
        })
    }
}

#[derive(Default)]
struct Outline {
    path: String,
    segments: usize,
    scale: f64,
    x: f64,
    y: f64,
    invalid: bool,
    drawable: bool,
    paint: bool,
    tangent: Option<[f64; 2]>,
}

impl Outline {
    fn command(&mut self, command: char, points: &[(f32, f32)]) {
        self.segments = self.segments.saturating_add(1);
        if self.segments > MAX_SEGMENTS || self.path.len() > MAX_OUTLINE_BYTES || self.invalid {
            return;
        }
        if self.paint {
            self.path.push(command);
        }
        for &(x, y) in points {
            if !x.is_finite() || !y.is_finite() || x.abs() > 1e8 || y.abs() > 1e8 {
                self.invalid = true;
                return;
            }
            if self.paint {
                let (x, y) = if let Some([tx, ty]) = self.tangent {
                    let x = f64::from(x) * self.scale;
                    let y = f64::from(-y) * self.scale;
                    (
                        x.mul_add(tx, y.mul_add(-ty, self.x)),
                        x.mul_add(ty, y.mul_add(tx, self.y)),
                    )
                } else {
                    (
                        f64::from(x).mul_add(self.scale, self.x),
                        f64::from(-y).mul_add(self.scale, self.y),
                    )
                };
                write!(self.path, "{x:.6} {y:.6} ").expect("String write");
            }
        }
        self.drawable |= matches!(command, 'L' | 'Q' | 'C');
    }
}

impl OutlinePen for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.command('M', &[(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.command('L', &[(x, y)]);
    }
    fn quad_to(&mut self, x: f32, y: f32, to_x: f32, to_y: f32) {
        self.command('Q', &[(x, y), (to_x, to_y)]);
    }
    fn curve_to(&mut self, x: f32, y: f32, bx: f32, by: f32, to_x: f32, to_y: f32) {
        self.command('C', &[(x, y), (bx, by), (to_x, to_y)]);
    }
    fn close(&mut self) {
        self.command('Z', &[]);
    }
}

impl Layer {
    pub(super) fn available_font_axes(&self, fonts: &FontPool) -> Option<serde_json::Value> {
        let font = fonts.get(&self.typography.as_ref()?.font).ok()?;
        (!font.axes.is_empty()).then(|| serde_json::json!(font.axes.as_slice()))
    }

    pub(super) fn empty_path_text(&self) -> bool {
        self.typography
            .as_ref()
            .is_some_and(|text| text.baseline.is_some() || !text.title_keys.is_empty())
            && self
                .d
                .as_ref()
                .is_some_and(|path| path.as_str() == EMPTY_TEXT_PATH)
    }
}

impl Document {
    pub(super) fn typography_work(&self) -> usize {
        self.layers
            .iter()
            .filter_map(|layer| layer.typography.as_ref())
            .map(|text| text.work + text.title_layout_work())
            .sum()
    }

    pub(super) fn validate_typography_budget(&self) -> Result<(), String> {
        if self.typography_work() > MAX_LAYOUT_WORK {
            return Err("document exceeds the text layout work limit".into());
        }
        let outlines: usize = self
            .layers
            .iter()
            .filter_map(|layer| layer.typography.as_ref())
            .map(Typography::title_outline_bytes)
            .sum();
        if outlines > title_holds::MAX_TITLE_OUTLINE_BYTES {
            return Err("document exceeds the held title outline budget".into());
        }
        Ok(())
    }

    fn typography_font(
        &mut self,
        data: Option<String>,
        font: Option<String>,
    ) -> Result<Option<String>, String> {
        match (data, font) {
            (Some(data), None) => self.font_assets.add_base64(&data).map(Some),
            (None, Some(font)) => {
                self.font_assets.get(&font)?;
                Ok(Some(font))
            }
            (None, None) => Ok(None),
            _ => Err("provide font_data or font, exclusively".into()),
        }
    }

    pub(super) fn add_title(&mut self, args: AddTitle, work: &mut usize) -> Result<(), String> {
        let span = super::timeline::LayerSpan {
            start: args.start,
            end: args.end,
        };
        span.validate(self.require_timeline()?)?;
        let font = match (args.font, &args.font_data) {
            (None, None) => {
                let (pool, id) = local_video_font()?;
                self.font_assets.merge(pool);
                Some(id.clone())
            }
            (font, _) => font,
        };
        self.add_text(
            AddText {
                id: args.id,
                text: args.text,
                font_data: args.font_data,
                font,
                axes: FontAxes::default(),
                x: args.x,
                y: args.y,
                size: Some(args.size),
                tracking: 0.0,
                leading: 1.2,
                align: args.align,
                fill: args.fill,
                fit_width: None,
                fit_height: None,
                max_size: None,
                vertical: None,
            },
            work,
        )?;
        self.layers
            .last_mut()
            .expect("title layer was appended")
            .span = Some(span);
        Ok(())
    }

    pub(crate) fn caption_outline(
        &self,
        text: &str,
        size: f64,
        align: &str,
        fill: &str,
        id: String,
        font: Option<&str>,
    ) -> Result<Layer, String> {
        let (pool, font) = match font {
            Some(font) => (&self.font_assets, font),
            None => {
                let (pool, font) = local_video_font()?;
                (pool, font.as_str())
            }
        };
        let mut source = Document::new(1, 1)?;
        source.font_assets.merge(pool);
        let align = match align {
            "left" => Align::Left,
            "right" => Align::Right,
            _ => Align::Center,
        };
        source.add_text(
            AddText {
                id,
                text: text.into(),
                font_data: None,
                font: Some(font.to_owned()),
                axes: FontAxes::default(),
                x: 0.0,
                y: 0.0,
                size: Some(size),
                tracking: 0.0,
                leading: 1.2,
                align,
                fill: fill.into(),
                fit_width: None,
                fit_height: None,
                max_size: None,
                vertical: None,
            },
            &mut 0,
        )?;
        let mut layer = source.layers.pop().expect("caption outline was appended");
        layer.typography = None;
        Ok(layer)
    }

    pub(super) fn add_text(&mut self, args: AddText, work: &mut usize) -> Result<(), String> {
        let font = self
            .typography_font(args.font_data, args.font)?
            .ok_or("add_text requires font_data or font")?;
        let embedded = self.font_assets.get(&font)?;
        let fit = FitEdit {
            width: args.fit_width,
            height: args.fit_height,
            max_size: args.max_size,
            vertical: args.vertical,
        };
        if args.size.is_some() && !fit.is_empty() {
            return Err(FIT_OR_SIZE.into());
        }
        let mut position = [args.x, args.y];
        let mut typography = Typography {
            text: args.text,
            font,
            axes: args.axes,
            family: embedded.family.clone(),
            style: embedded.style.clone(),
            size: args.size.unwrap_or_else(default_size),
            tracking: args.tracking,
            leading: args.leading,
            align: args.align,
            baseline: None,
            overflow: None,
            fit: None,
            title_keys: Vec::new(),
            title_layouts: Vec::new(),
            work: 0,
        };
        let before = *work;
        let layout = if fit.is_empty() {
            Layout::new(&typography, &self.font_assets, work)?
        } else {
            let mut fit = fit.apply(None, position)?;
            let (layout, place) = fit.solve(&mut typography, &self.font_assets, work)?;
            position = place;
            typography.fit = Some(fit);
            layout
        };
        typography.work = *work - before;
        let id = args.id;
        self.append(Layer {
            kind: Shape::Path,
            id: id.clone(),
            name: None,
            blend: Blend::Normal,
            x: position[0],
            y: position[1],
            width: layout.width,
            height: layout.height,
            fill: args.fill,
            fill_token: None,
            stroke_token: None,
            gradient: None,
            pattern: None,
            effects: Vec::new(),
            fill_rule: FillRule::Nonzero,
            stroke: default_stroke(),
            stroke_width: default_stroke_width(),
            stroke_style: StrokeStyle::default(),
            adjustment: None,
            clip_grade: None,
            d: Some(layout.path),
            points: None,
            view_width: Some(layout.width),
            view_height: Some(layout.height),
            raster: None,
            typography: Some(typography),
            transform: None,
            opacity: 1.0,
            visible: true,
            onion: true,
            keep_area: false,
            guide: false,
            locked: false,
            track_locked: false,
            editorial_label: None,
            envelope: None,
            shape_cache: Default::default(),
            instance: None,
            keyframes: Vec::new(),
            span: None,
        })?;
        self.selection = Some(id);
        Ok(())
    }

    pub(super) fn text_on_path(
        &mut self,
        args: TextOnPath,
        work: &mut usize,
    ) -> Result<(), String> {
        let index = self.unlocked_index(&args.id)?;
        let layer = &self.layers[index];
        if !matches!(layer.kind, Shape::Path) || layer.typography.is_some() {
            return Err("text_on_path requires an ordinary path layer".into());
        }
        let baseline = Baseline {
            d: layer.d.clone().expect("validated path"),
            start: args.start,
            end: args.end,
            offset: args.offset,
        };
        let font = self
            .typography_font(args.font_data, args.font)?
            .ok_or("text_on_path requires font_data or font")?;
        let embedded = self.font_assets.get(&font)?;
        let mut text = Typography {
            text: args.text,
            font,
            axes: args.axes,
            family: embedded.family.clone(),
            style: embedded.style.clone(),
            size: args.size,
            tracking: args.tracking,
            leading: default_leading(),
            align: args.align,
            baseline: Some(baseline),
            overflow: None,
            fit: None,
            title_keys: Vec::new(),
            title_layouts: Vec::new(),
            work: 0,
        };
        let before = *work;
        let layout = Layout::new(&text, &self.font_assets, work)?;
        text.work = *work - before;
        text.overflow = layout.overflow;
        let layer = &mut self.layers[index];
        layer.d = Some(layout.path);
        layer.typography = Some(text);
        layer.write_solid_paint(crate::PaintField::Fill, args.fill);
        layer.gradient = None;
        layer.write_solid_paint(crate::PaintField::Stroke, default_stroke());
        layer.stroke_width = default_stroke_width();
        layer.stroke_style = StrokeStyle::default();
        layer.fill_rule = FillRule::Nonzero;
        layer.validate()?;
        self.selection = Some(args.id);
        Ok(())
    }

    pub(super) fn set_text(&mut self, args: SetText, work: &mut usize) -> Result<(), String> {
        let index = self.unlocked_index(&args.id)?;
        let mut text = self.layers[index]
            .typography
            .clone()
            .ok_or_else(|| format!("layer {:?} is not editable text", args.id))?;
        let fit = FitEdit {
            width: args.fit_width,
            height: args.fit_height,
            max_size: args.max_size,
            vertical: args.vertical,
        };
        if args.size.is_some() && !fit.is_empty() {
            return Err(FIT_OR_SIZE.into());
        }
        if args.font.is_none()
            && args.font_data.is_none()
            && args.text.is_none()
            && args.size.is_none()
            && args.tracking.is_none()
            && args.leading.is_none()
            && args.align.is_none()
            && args.baseline.is_none()
            && args.axes.is_none()
            && fit.is_empty()
        {
            return Err("set_text requires at least one edited field".into());
        }
        if let Some(font) = self.typography_font(args.font_data, args.font)? {
            let embedded = self.font_assets.get(&font)?;
            if text.font != font {
                text.axes = FontAxes::default();
            }
            text.font = font;
            text.family.clone_from(&embedded.family);
            text.style.clone_from(&embedded.style);
        }
        if let Some(axes) = args.axes {
            text.axes = axes;
        }
        if let Some(value) = args.text {
            text.text = value;
        }
        if let Some(value) = args.size {
            text.size = value;
            text.fit = None;
        }
        if let Some(value) = args.tracking {
            text.tracking = value;
        }
        if let Some(value) = args.leading {
            text.leading = value;
        }
        if let Some(value) = args.align {
            text.align = value;
        }
        if let Some(patch) = args.baseline {
            let baseline = text
                .baseline
                .as_mut()
                .ok_or("cannot replace the baseline of point text")?;
            baseline.d = patch.d;
            if let Some(start) = patch.start {
                baseline.start = start;
            }
            if let Some(end) = patch.end {
                baseline.end = end;
            }
            if let Some(offset) = patch.offset {
                baseline.offset = offset;
            }
        }
        let before = *work;
        let position = [self.layers[index].x, self.layers[index].y];
        let mut moved = position;
        let layout = if text.fit.is_none() && fit.is_empty() {
            Layout::new(&text, &self.font_assets, work)?
        } else {
            let mut saved = text.fit.take();
            if let Some(saved) = &mut saved {
                saved.follow(position);
            }
            let mut fit = fit.apply(saved, position)?;
            let (layout, place) = fit.solve(&mut text, &self.font_assets, work)?;
            moved = place;
            text.fit = Some(fit);
            layout
        };
        text.work = *work - before;
        text.refresh_titles(&self.font_assets, work)?;
        let layer = &mut self.layers[index];
        [layer.x, layer.y] = moved;
        if text.baseline.is_none() {
            layer.width = layout.width * (layer.width / layer.view_width.expect("validated path"));
            layer.height =
                layout.height * (layer.height / layer.view_height.expect("validated path"));
            layer.view_width = Some(layout.width);
            layer.view_height = Some(layout.height);
        }
        text.overflow = layout.overflow;
        layer.d = Some(layout.path);
        layer.typography = Some(text);
        layer.validate()
    }

    pub(super) fn outline_text(&mut self, id: &str) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let layer = &mut self.layers[index];
        if layer.has_title_keys() {
            return Err("remove title text keys before outlining the title".into());
        }
        let empty = layer.empty_path_text();
        if layer.typography.take().is_none() {
            return Err(format!("layer {id:?} is not editable text"));
        }
        if empty {
            layer.write_solid_paint(crate::PaintField::Stroke, default_stroke());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/support/synthetic_font.rs"]
mod font_fixture;

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;

    use super::*;

    fn add(id: &str, text: &str) -> serde_json::Value {
        json!({
            "op":"add_text","id":id,"text":text,"x":12,"y":24,"size":40,
            "font_data":STANDARD.encode(font_fixture::synthetic_ttf())
        })
    }

    #[test]
    fn wraps_explicit_lines_preserves_resize_and_accepts_editable_font_references() {
        let mut doc = Document::new(150, 150).unwrap();
        doc.edit(&[add("label", "A\nBA")]).unwrap();
        let state = doc.inspect();
        let layer = &state["layers"][0];
        assert_eq!(layer["view_width"], 52.0);
        assert_eq!(layer["view_height"], 88.0);
        assert_eq!(layer["typography"]["family"], "Liris Fixture");
        assert!(state.get("font_assets").is_none());
        let digest = layer["typography"]["font"].as_str().unwrap();
        doc.edit(&[
            json!({"op":"set","id":"label","width":104,"height":44,"fill":"#ff5500"}),
            json!({"op":"transform","id":"label","matrix":[1,0,0,1,3,-1]}),
            json!({"op":"set_text","id":"@selection","text":"B","align":"right","tracking":150}),
            json!({"op":"add_text","id":"other","text":"AB","x":1,"y":1,"font":digest}),
        ])
        .unwrap();
        let state = doc.inspect();
        let label = &state["layers"][0];
        assert_eq!(label["width"], 64.0);
        assert_eq!(label["height"], 20.0);
        assert_eq!(label["x"], 12.0);
        assert_eq!(label["y"], 24.0);
        assert_eq!(label["fill"], "#ff5500");
        assert_eq!(label["transform"], json!([1.0, 0.0, 0.0, 1.0, 3.0, -1.0]));
        let wire = serde_json::to_value(&doc).unwrap();
        assert_eq!(wire["font_assets"].as_array().unwrap().len(), 1);
        let reopened: Document = serde_json::from_value(wire).unwrap();
        assert_eq!(reopened.inspect(), state);
        assert_eq!(reopened.svg().unwrap(), doc.svg().unwrap());
    }

    #[test]
    fn rejects_type_edits_with_invalid_glyphs_and_persisted_outline_mismatches() {
        let mut doc = Document::new(150, 150).unwrap();
        doc.edit(&[add("label", "AB")]).unwrap();
        let state = doc.inspect();
        for edit in [
            json!({"op":"set_text","id":"label","text":"A🧭"}),
            json!({"op":"set_text","id":"label","text":" \n "}),
            json!({"op":"set_text","id":"label","text":"A\tB"}),
            json!({"op":"set_text","id":"label","size":0.09}),
            json!({"op":"set_text","id":"label","leading":null}),
            json!({"op":"set_text","id":"label","font":"missing"}),
            json!({"op":"set","id":"label","d":"M0 0 L1 1"}),
            json!({"op":"move_point","id":"label","segment":0,"point":0,"x":0,"y":0}),
        ] {
            assert!(doc.edit(std::slice::from_ref(&edit)).is_err(), "{edit}");
            assert_eq!(doc.inspect(), state);
        }
        let encoded = serde_json::to_value(&doc).unwrap();
        for (field, bad) in [("d", json!("M0 0 L1 1")), ("view_width", json!(4.0))] {
            let mut changed = encoded.clone();
            changed["layers"][0][field] = bad;
            assert!(serde_json::from_value::<Document>(changed).is_err());
        }
        let mut mutated = encoded;
        mutated["layers"][0]["typography"]["text"] = json!("BAB");
        assert!(serde_json::from_value::<Document>(mutated).is_err());
        let svg = doc.svg().unwrap();
        doc.edit(&[json!({"op":"outline_text","id":"@selection"})])
            .unwrap();
        assert_eq!(doc.svg().unwrap(), svg);
        assert!(
            serde_json::to_value(&doc)
                .unwrap()
                .get("font_assets")
                .is_none()
        );
    }
}
