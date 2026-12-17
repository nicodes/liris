use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

use harfrust::{Buffer, ShapeOptions, ShaperFont, shape};
use resvg::tiny_skia::{Path, PathBuilder, Transform};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};

static TITLE_FONT: &[u8] = include_bytes!("../fonts/DejaVuSerif-Bold.ttf");
static BODY_FONT: &[u8] = include_bytes!("../fonts/DejaVuSans.ttf");
static TITLE_SHAPER: OnceLock<harfrust::Font> = OnceLock::new();
static BODY_SHAPER: OnceLock<harfrust::Font> = OnceLock::new();

const SHAPING_BUDGET: usize = 2 * 1024 * 1024;
const MAX_GLYPHS: usize = 16_384;
const MAX_LINES: usize = 96;
const MAX_PATH_POINTS: usize = 1_000_000;

pub(in crate::docs) struct Typeface {
    bytes: &'static [u8],
    shaper: &'static harfrust::Font,
    units: f64,
    ascent: f64,
    descent: f64,
    paths: HashMap<u32, Option<Path>>,
    work: usize,
}

pub(in crate::docs::slides) struct Text {
    pub(in crate::docs::slides) path: Option<Path>,
    pub(in crate::docs::slides) height: f64,
    pub(in crate::docs::slides) lines: Vec<TextLine>,
    pub(in crate::docs::slides) size: f64,
}

pub(in crate::docs) struct TextLine {
    pub(in crate::docs) source: String,
    pub(in crate::docs) x: f64,
    pub(in crate::docs) width: f64,
    pub(in crate::docs) baseline: f64,
}

struct Line {
    source: String,
    shaped: Buffer,
    span: f64,
}

impl Typeface {
    pub(in crate::docs) fn new(title: bool) -> Result<Self, String> {
        let (bytes, cache) = if title {
            (TITLE_FONT, &TITLE_SHAPER)
        } else {
            (BODY_FONT, &BODY_SHAPER)
        };
        let face = FontRef::new(bytes).map_err(|_| "cannot read bundled slide font")?;
        let metrics = face.metrics(Size::unscaled(), LocationRef::default());
        if cache.get().is_none() {
            let font = harfrust::Font::new(harfrust::font::Blob::from(bytes), 0)
                .ok_or("cannot initialize bundled slide font")?;
            let _ = cache.set(font);
        }
        let shaper = cache.get().ok_or("cannot initialize slide font")?;
        Ok(Self {
            bytes,
            shaper,
            units: f64::from(metrics.units_per_em),
            ascent: f64::from(metrics.ascent),
            descent: -f64::from(metrics.descent),
            paths: HashMap::new(),
            work: SHAPING_BUDGET,
        })
    }

    fn shape(&mut self, text: &str) -> Result<Line, String> {
        self.work = self
            .work
            .checked_sub(text.len())
            .ok_or("slide text exceeds the shaping work budget")?;
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let shaper = ShaperFont::new(self.shaper);
        shape(&shaper, &mut buffer, ShapeOptions::new())
            .map_err(|error| format!("cannot shape slide text: {error}"))?;
        if buffer.len() > MAX_GLYPHS {
            return Err("slide text exceeds the shaped glyph limit".into());
        }
        for glyph in buffer.glyph_infos() {
            if glyph.glyph_id == 0 {
                return Err(format!(
                    "bundled slide font is missing a glyph at byte {}",
                    glyph.cluster
                ));
            }
        }
        let span = buffer
            .glyph_positions()
            .iter()
            .map(|glyph| f64::from(glyph.x_advance))
            .sum::<f64>()
            .abs();
        Ok(Line {
            source: text.into(),
            shaped: buffer,
            span,
        })
    }

    pub(in crate::docs) fn glyph_run(
        &mut self,
        text: &str,
        size: f32,
        italic: bool,
        points_remaining: &mut usize,
    ) -> Result<(f32, Option<Path>), String> {
        let line = self
            .shape(text)
            .map_err(|error| error.replace("slide", "report"))?;
        let ratio = f64::from(size) / self.units;
        let shear = if italic { 0.19 } else { 0.0 };
        let mut x = 0.0;
        let mut y = 0.0;
        let mut builder = PathBuilder::new();
        for (glyph, position) in line
            .shaped
            .glyph_infos()
            .iter()
            .zip(line.shaped.glyph_positions())
        {
            if let Some(outline) = self.outline(glyph.glyph_id)? {
                *points_remaining = points_remaining
                    .checked_sub(outline.points().len())
                    .ok_or("report exceeds the glyph geometry budget")?;
                let dx = x + f64::from(position.x_offset);
                let dy = y + f64::from(position.y_offset);
                let path = outline
                    .clone()
                    .transform(Transform::from_row(
                        ratio as f32,
                        0.0,
                        (shear * ratio) as f32,
                        -ratio as f32,
                        ((dx + shear * dy) * ratio) as f32,
                        (-dy * ratio) as f32,
                    ))
                    .ok_or("invalid report glyph geometry")?;
                builder.push_path(&path);
            }
            x += f64::from(position.x_advance);
            y += f64::from(position.y_advance);
        }
        Ok(((line.span * ratio) as f32, builder.finish()))
    }

    /// Shapes a single display line, replacing unsupported characters and fitting an ellipsis.
    pub(in crate::docs) fn ellipsized_run(
        &mut self,
        text: &str,
        size: f32,
        width: f32,
        points_remaining: &mut usize,
    ) -> Result<(f32, Option<Path>), String> {
        let font = FontRef::new(self.bytes).map_err(|_| "cannot read bundled font")?;
        let charmap = font.charmap();
        let text: String = text
            .chars()
            .map(|ch| {
                if charmap.map(ch).is_some() {
                    ch
                } else {
                    '\u{fffd}'
                }
            })
            .collect();
        let ratio = f64::from(size) / self.units;
        if self.shape(&text)?.span * ratio <= f64::from(width) {
            return self.glyph_run(&text, size, false, points_remaining);
        }
        let boundaries: Vec<_> = text.char_indices().map(|(offset, _)| offset).collect();
        let (mut lower, mut upper) = (0, boundaries.len());
        while lower < upper {
            let mid = (lower + upper) / 2;
            let candidate = format!("{}…", &text[..boundaries[mid]]);
            if self.shape(&candidate)?.span * ratio <= f64::from(width) {
                lower = mid + 1;
            } else {
                upper = mid;
            }
        }
        if lower == 0 {
            return Ok((0.0, None));
        }
        let candidate = format!("{}…", &text[..boundaries[lower - 1]]);
        self.glyph_run(&candidate, size, false, points_remaining)
    }

    pub(in crate::docs::slides) fn fit(
        &mut self,
        text: &str,
        font_size: f64,
        leading: f64,
        width: f64,
        height: f64,
    ) -> Result<Option<Text>, String> {
        if text.is_empty() {
            return Ok(Some(Text {
                path: None,
                height: 0.0,
                lines: Vec::new(),
                size: font_size,
            }));
        }
        let ratio = font_size / self.units;
        let mut lines = Vec::new();
        let mut count = 0;
        for paragraph in text.split('\n') {
            for line in self.wrap(paragraph, width / ratio)? {
                count += line.shaped.len();
                lines.push(line);
                if count > MAX_GLYPHS || lines.len() > MAX_LINES {
                    return Ok(None);
                }
            }
        }
        let ascender = self.ascent * ratio;
        let line_height = (self.ascent + self.descent) * ratio;
        let step = (font_size * leading).max(line_height);
        let logical_height = line_height + (lines.len() - 1) as f64 * step;
        if logical_height > height {
            return Ok(None);
        }

        let mut text_lines = Vec::with_capacity(lines.len());
        let mut aggregate = PathBuilder::new();
        let mut points = 0;
        for (index, line) in lines.into_iter().enumerate() {
            if line.span * ratio > width {
                return Ok(None);
            }
            text_lines.push(TextLine {
                x: 0.0,
                source: line.source,
                width: line.span * ratio,
                baseline: ascender + index as f64 * step,
            });
            let mut pen_x = 0.0;
            let mut pen_y = 0.0;
            let mut builder = PathBuilder::new();
            for (glyph, pos) in line
                .shaped
                .glyph_infos()
                .iter()
                .zip(line.shaped.glyph_positions())
            {
                if let Some(glyph_path) = self.outline(glyph.glyph_id)? {
                    points += glyph_path.points().len();
                    if points > MAX_PATH_POINTS {
                        return Err("slide glyph outlines exceed the raster geometry budget".into());
                    }
                    let x = pen_x + f64::from(pos.x_offset);
                    let y = pen_y + f64::from(pos.y_offset);
                    let transform = Transform::from_row(
                        ratio as f32,
                        0.0,
                        0.0,
                        -ratio as f32,
                        (x * ratio) as f32,
                        (ascender + index as f64 * step - y * ratio) as f32,
                    );
                    let path = glyph_path
                        .clone()
                        .transform(transform)
                        .ok_or("invalid slide glyph geometry")?;
                    builder.push_path(&path);
                }
                pen_x += f64::from(pos.x_advance);
                pen_y += f64::from(pos.y_advance);
            }
            if let Some(path) = builder.finish() {
                // Compensate left bearings without hiding the starts of italic or combining glyphs.
                let dx = (-path.bounds().left()).max(0.0);
                if f64::from(path.bounds().right() + dx) > width {
                    return Ok(None);
                }
                let path = path
                    .transform(Transform::from_translate(dx, 0.0))
                    .ok_or("invalid slide glyph positions")?;
                aggregate.push_path(&path);
            }
        }
        let mut path = aggregate.finish();
        let mut rendered_height = logical_height;
        if let Some(ink) = path.take() {
            let top = (-ink.bounds().top()).max(0.0);
            for line in &mut text_lines {
                line.baseline += f64::from(top);
            }
            rendered_height =
                rendered_height.max(f64::from(ink.bounds().bottom())) + f64::from(top);
            if rendered_height > height {
                return Ok(None);
            }
            path = Some(
                ink.transform(Transform::from_translate(0.0, top))
                    .ok_or("invalid slide ink extent")?,
            );
        }
        Ok(Some(Text {
            path,
            height: rendered_height,
            lines: text_lines,
            size: font_size,
        }))
    }

    fn wrap(&mut self, paragraph: &str, units: f64) -> Result<Vec<Line>, String> {
        let line = self.shape(paragraph)?;
        if line.span <= units {
            return Ok(vec![line]);
        }
        let mut advances = BTreeMap::<usize, f64>::new();
        for (glyph, position) in line
            .shaped
            .glyph_infos()
            .iter()
            .zip(line.shaped.glyph_positions())
        {
            *advances.entry(glyph.cluster as usize).or_default() += f64::from(position.x_advance);
        }
        let clusters: Vec<_> = advances.into_iter().collect();
        let mut lines = Vec::new();
        let mut first = 0;
        while first < clusters.len() {
            if lines.len() >= MAX_LINES {
                // Signal an overfull fit without shaping the unbounded remaining tail.
                lines.push(self.shape("")?);
                return Ok(lines);
            }
            let mut advance = 0.0;
            let mut end = first;
            let mut on_space = None;
            while end < clusters.len() {
                advance += clusters[end].1;
                if advance.abs() > units && end > first {
                    break;
                }
                end += 1;
                let offset = clusters
                    .get(end)
                    .map_or(paragraph.len(), |cluster| cluster.0);
                if paragraph[clusters[end - 1].0..offset].ends_with(' ') {
                    on_space = Some(end);
                }
            }
            if end < clusters.len() {
                end = on_space.unwrap_or(end);
            }
            let start_byte = if first == 0 { 0 } else { clusters[first].0 };
            let end_byte = clusters
                .get(end)
                .map_or(paragraph.len(), |cluster| cluster.0);
            lines.push(self.shape(&paragraph[start_byte..end_byte])?);
            first = end;
        }
        Ok(lines)
    }

    fn outline(&mut self, id: u32) -> Result<Option<&Path>, String> {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.paths.entry(id) {
            let face = FontRef::new(self.bytes).map_err(|_| "cannot read bundled slide font")?;
            let glyphs = face.outline_glyphs();
            let glyph = glyphs
                .get(GlyphId::new(id))
                .ok_or("slide glyph has no readable outline")?;
            let mut pen = Pen(PathBuilder::new());
            glyph
                .draw(
                    DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                    &mut pen,
                )
                .map_err(|error| format!("invalid slide glyph outline: {error}"))?;
            entry.insert(pen.0.finish());
        }
        Ok(self.paths.get(&id).and_then(Option::as_ref))
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        self.0.cubic_to(cx, cy, dx, dy, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}
