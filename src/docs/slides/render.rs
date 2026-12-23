use resvg::tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use super::{
    Deck, Document, Slide, SlideTheme,
    artwork::{Artwork, BOTTOM, COLUMN_GAP, HEIGHT, Palette, SIDES, TEXT_GAP, TOP, WIDE, WIDTH},
    footer,
    masters::{Align, Font, Vertical},
};
use crate::{
    jpeg_render::{JPEG_DEFAULT_QUALITY, JPEG_MAX_BYTES, encode_jpeg},
    png_render::encode_png,
};

mod text;
pub(super) use text::Text;
pub(in crate::docs) use text::{TextLine, Typeface};

/// Outlines short labels with the bundled sans font, for pictures of measurements.
pub(crate) struct Labels {
    font: Typeface,
}

impl Labels {
    pub(crate) fn new() -> Result<Self, String> {
        Typeface::new(false).map(|font| Self { font })
    }

    /// Returns the width and the outline of one line that starts at the origin.
    pub(crate) fn line(
        &mut self,
        text: &str,
        size: f32,
        width: f32,
    ) -> Result<(f32, Option<resvg::tiny_skia::Path>), String> {
        self.font.ellipsized_run(text, size, width, &mut 1_000_000)
    }
}

pub const SLIDE_IMAGE_MAX_SCALE: u32 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SlideImageFormat {
    Png,
    TransparentPng,
    Jpeg,
}

pub(super) struct Ink {
    pub(super) text: Text,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) color: Color,
}

pub(super) struct SlideRenderPlan<'a> {
    pub(super) objects: &'a [super::media::Object],
    pub(super) background: Color,
    pub(super) ink: Vec<Ink>,
}

impl<'a> SlideRenderPlan<'a> {
    pub(super) fn new(slide: &'a Slide, theme: SlideTheme) -> Result<Self, String> {
        let artwork = Artwork::new(slide.layout, &Palette::from(theme));
        let background = color(artwork.background);
        let mut ink = Vec::new();
        if artwork.blank {
            return Ok(Self {
                background,
                ink,
                objects: &slide.objects,
            });
        }

        let title = prepare_text(&slide.title);
        let body = if artwork.has_body {
            prepare_text(&slide.body)
        } else {
            String::new()
        };
        let secondary = if artwork.columns {
            prepare_text(&slide.secondary)
        } else {
            String::new()
        };
        let has_body = !body.is_empty() || !secondary.is_empty();
        let gap = if !title.is_empty() && has_body {
            TEXT_GAP
        } else {
            0.0
        };
        let mut heading = Typeface::new(true)?;
        let mut copy = Typeface::new(false)?;
        let available = BOTTOM - TOP;
        let column = artwork.body_width();

        for step in (8..=20).rev() {
            let factor = f64::from(step) / 20.0;
            let Some(title) = heading.fit(
                &title,
                artwork.title_size * factor,
                1.04,
                WIDE,
                available - gap,
            )?
            else {
                continue;
            };
            let body_room = available - title.height - gap;
            if body_room < 0.0 {
                continue;
            }
            let Some(left) =
                copy.fit(&body, artwork.body_size * factor, 1.35, column, body_room)?
            else {
                continue;
            };
            let Some(right) = copy.fit(
                &secondary,
                artwork.body_size * factor,
                1.35,
                column,
                body_room,
            )?
            else {
                continue;
            };
            let used = title.height + gap + left.height.max(right.height);
            let top = if artwork.centered {
                (f64::from(HEIGHT) - used) * 0.5
            } else {
                TOP
            };
            let baseline = top + title.height + gap;
            for (text, paint, x, y) in [
                (title, artwork.ink, SIDES, top),
                (left, artwork.body_ink, SIDES, baseline),
                (
                    right,
                    artwork.body_ink,
                    SIDES + column + COLUMN_GAP,
                    baseline,
                ),
            ] {
                if text.path.is_some() || !text.lines.is_empty() {
                    ink.push(Ink {
                        text,
                        x: x as f32,
                        y: y as f32,
                        color: color(paint),
                    });
                }
            }
            return Ok(Self {
                background,
                ink,
                objects: &slide.objects,
            });
        }
        Err("slide text does not fit at a readable font size".into())
    }

    fn for_deck_content(slide: &'a Slide, deck: &Deck) -> Result<Self, String> {
        let Some(resolved) = deck.masters.resolve(deck, slide)? else {
            return Self::new(slide, deck.theme);
        };
        let background = color(&resolved.background);
        let mut ink = Vec::new();
        let mut sans = Typeface::new(false)?;
        let mut serif = Typeface::new(true)?;
        let mut geometry = 1_000_000usize;
        for (id, placeholder) in resolved.slots {
            let slot = placeholder.slot;
            if !slot.visible || placeholder.text.is_empty() {
                continue;
            }
            let text = prepare_text(placeholder.text);
            let [left, top, width, height] = slot.bounds;
            let face = match slot.font {
                Font::Sans => &mut sans,
                Font::Serif => &mut serif,
            };
            let layout = (7..=20)
                .rev()
                .find_map(|step| {
                    let size = f64::from(slot.size) * f64::from(step) / 20.0;
                    if size < 6.0 {
                        return None;
                    }
                    face.fit(&text, size, 1.2, f64::from(width), f64::from(height))
                        .transpose()
                })
                .transpose()?
                .ok_or_else(|| format!("text does not fit inside placeholder {id:?}"))?;
            let layout = align_text(face, layout, slot.align, width, &mut geometry)?;
            let free = (height - layout.height as f32).max(0.0);
            let y = top
                + match slot.vertical {
                    Vertical::Top => 0.0,
                    Vertical::Middle => free / 2.0,
                    Vertical::Bottom => free,
                };
            ink.push(Ink {
                text: layout,
                x: left,
                y,
                color: color(&slot.color),
            });
        }
        Ok(Self {
            background,
            ink,
            objects: &slide.objects,
        })
    }

    pub(super) fn for_deck(slide: &'a Slide, deck: &Deck) -> Result<Self, String> {
        let mut plan = Self::for_deck_content(slide, deck)?;
        if !deck.footer.visible_on(deck.is_title_slide(slide))
            || (deck.footer.text.is_empty() && !deck.footer.numbers)
        {
            return Ok(plan);
        }
        let number = if deck.footer.numbers {
            (deck.index(&slide.id)? + 1).to_string()
        } else {
            String::new()
        };
        let paint = color(footer::ink([
            plan.background.red(),
            plan.background.green(),
            plan.background.blue(),
        ]));
        let mut font = Typeface::new(false)?;
        let mut geometry = 100_000;
        for (source, [x, width], alignment) in [
            (deck.footer.text.as_str(), footer::TEXT_FRAME, Align::Center),
            (number.as_str(), footer::NUMBER_FRAME, Align::Right),
        ] {
            if source.is_empty() {
                continue;
            }
            let text = (8..=14)
                .rev()
                .find_map(|size| {
                    font.fit(source, f64::from(size), 1.2, width, footer::HEIGHT)
                        .transpose()
                })
                .transpose()?
                .ok_or("Slide footer text does not fit")?;
            let text = align_text(&mut font, text, alignment, width as f32, &mut geometry)?;
            plan.ink.push(Ink {
                text,
                x: x as f32,
                y: footer::TOP as f32,
                color: paint,
            });
        }
        Ok(plan)
    }

    pub(super) fn render(&self, scale: u32, transparent: bool) -> Result<Pixmap, String> {
        if !(1..=SLIDE_IMAGE_MAX_SCALE).contains(&scale) {
            return Err(format!(
                "slide image scale must be from 1 to {SLIDE_IMAGE_MAX_SCALE}"
            ));
        }
        self.render_sized(WIDTH * scale, HEIGHT * scale, transparent)
    }

    pub(super) fn render_sized(
        &self,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<Pixmap, String> {
        self.render_selected(width, height, transparent, None, None)
    }

    pub(super) fn render_selected(
        &self,
        width: u32,
        height: u32,
        transparent: bool,
        only: Option<&str>,
        poses: Option<&std::collections::BTreeMap<&str, super::playback::Pose>>,
    ) -> Result<Pixmap, String> {
        let mut pixels = Pixmap::new(width, height).ok_or("cannot allocate slide image surface")?;
        if !transparent {
            pixels.fill(self.background);
        }
        let scale = width as f32 / WIDTH as f32;
        for ink in self
            .ink
            .iter()
            .filter(|_| only.is_none() || only == Some(""))
        {
            let Some(path) = &ink.text.path else { continue };
            let mut paint = Paint::default();
            paint.set_color(ink.color);
            let transform =
                Transform::from_row(scale, 0.0, 0.0, scale, ink.x * scale, ink.y * scale);
            pixels.fill_path(path, &paint, FillRule::Winding, transform, None);
        }
        for object in self
            .objects
            .iter()
            .filter(|object| only.is_none_or(|id| id == object.id))
        {
            let pose = poses
                .and_then(|items| items.get(object.id.as_str()))
                .copied()
                .unwrap_or_default();
            if pose.opacity <= 0.0 {
                continue;
            }
            if pose.opacity == 1.0 && pose.scale == 1.0 {
                super::media::paint(object, &mut pixels, scale)?;
                continue;
            }
            let mut layer =
                Pixmap::new(width, height).ok_or("cannot allocate slide effect surface")?;
            super::media::paint(object, &mut layer, scale)?;
            let [x, y, w, h] = object.bounds;
            let move_x = (x + w * 0.5) * scale * (1.0 - pose.scale);
            let move_y = (y + h * 0.5) * scale * (1.0 - pose.scale);
            let transform = Transform::from_row(pose.scale, 0.0, 0.0, pose.scale, move_x, move_y);
            let paint = resvg::tiny_skia::PixmapPaint {
                opacity: pose.opacity,
                quality: resvg::tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            };
            pixels.draw_pixmap(0, 0, layer.as_ref(), &paint, transform, None);
        }
        Ok(pixels)
    }
}

pub(super) fn align_text(
    face: &mut Typeface,
    mut text: Text,
    align: Align,
    width: f32,
    geometry: &mut usize,
) -> Result<Text, String> {
    if align == Align::Left {
        if let Some(path) = &text.path {
            *geometry = geometry
                .checked_sub(path.points().len())
                .ok_or("slide placeholder geometry exceeds its work limit")?;
        }
        return Ok(text);
    }
    let mut paths = PathBuilder::new();
    for line in &mut text.lines {
        let free = (f64::from(width) - line.width).max(0.0);
        let x = if align == Align::Center {
            free / 2.0
        } else {
            free
        };
        let (_, path) = face.glyph_run(&line.source, text.size as f32, false, geometry)?;
        if let Some(path) = path {
            let path = path
                .transform(Transform::from_translate(x as f32, line.baseline as f32))
                .ok_or("invalid aligned slide glyph positions")?;
            paths.push_path(&path);
        }
        line.x = x;
    }
    text.path = paths.finish();
    Ok(text)
}

pub(super) fn prepare_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ")
}

fn color(hex: &str) -> Color {
    let rgb = u32::from_str_radix(hex.trim_start_matches('#'), 16).expect("static slide palette");
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
}

impl Document {
    /// Renders an explicitly named slide, including a hidden slide, without speaker notes.
    pub fn render_slide(
        &self,
        id: &str,
        scale: u32,
        format: SlideImageFormat,
    ) -> Result<Vec<u8>, String> {
        if !(1..=SLIDE_IMAGE_MAX_SCALE).contains(&scale) {
            return Err(format!(
                "slide image scale must be from 1 to {SLIDE_IMAGE_MAX_SCALE}"
            ));
        }
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(id)?];
        render_image(slide, deck, scale, format)
    }
}

pub(super) fn render_image(
    slide: &Slide,
    deck: &Deck,
    scale: u32,
    format: SlideImageFormat,
) -> Result<Vec<u8>, String> {
    let transparent = format == SlideImageFormat::TransparentPng;
    let pixels = SlideRenderPlan::for_deck(slide, deck)?.render(scale, transparent)?;
    let width = pixels.width();
    let height = pixels.height();
    let mut rgba = pixels.take();
    // PNG stores unassociated alpha; tiny-skia's surface is premultiplied.
    if transparent {
        for pixel in rgba.chunks_exact_mut(4) {
            let alpha = u16::from(pixel[3]);
            if alpha > 0 && alpha < 255 {
                for value in &mut pixel[..3] {
                    *value = ((u16::from(*value) * 255 + alpha / 2) / alpha) as u8;
                }
            }
        }
    }
    match format {
        SlideImageFormat::Png | SlideImageFormat::TransparentPng => encode_png(width, height, rgba),
        SlideImageFormat::Jpeg => {
            encode_jpeg(width, height, rgba, JPEG_DEFAULT_QUALITY, JPEG_MAX_BYTES)
        }
    }
}

impl Document {
    /// Renders the saved presentation base or one isolated slide object.
    pub fn render_slide_playback_layer(
        &self,
        id: &str,
        object: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(id)?];
        if let Some(key) = object
            && !slide.objects.iter().any(|object| object.id == key)
        {
            return Err("unknown slide object".into());
        }
        let rendered = SlideRenderPlan::for_deck(slide, deck)?.render_selected(
            WIDTH,
            HEIGHT,
            object.is_some(),
            Some(object.unwrap_or("")),
            None,
        )?;
        let mut data = rendered.take();
        if object.is_some() {
            for pixel in data.chunks_exact_mut(4) {
                let alpha = u16::from(pixel[3]);
                if (1..255).contains(&alpha) {
                    for value in &mut pixel[..3] {
                        *value = ((u16::from(*value) * 255 + alpha / 2) / alpha) as u8;
                    }
                }
            }
        }
        encode_png(WIDTH, HEIGHT, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn deck() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"set_slide_theme","theme":"midnight"}),
            json!({"op":"add_slide","id":"columns","layout":"two-column","title":"Trail notes","body":"Left Café",
                "secondary":"Right Résumé","notes":"\u{10ffff}","hidden":true}),
            json!({"op":"add_slide","id":"blank","layout":"blank","title":"\u{10ffff}","body":"Ignored"}),
            json!({"op":"add_slide","id":"section","layout":"section","title":"Trail"}),
            json!({"op":"add_slide","id":"unsupported","title":"Glyph \u{10ffff}"}),
        ]).unwrap();
        doc
    }

    #[test]
    fn renders_deterministic_straight_alpha_and_theme_pixels() {
        let doc = deck();
        let bytes = doc
            .render_slide("columns", 2, SlideImageFormat::Png)
            .unwrap();
        assert_eq!(
            bytes,
            doc.render_slide("columns", 2, SlideImageFormat::Png)
                .unwrap()
        );
        let opaque = Pixmap::decode_png(&bytes).unwrap();
        assert_eq!([opaque.width(), opaque.height()], [1920, 1080]);
        assert_eq!(
            opaque.pixel(0, 0).unwrap().demultiply(),
            resvg::tiny_skia::ColorU8::from_rgba(23, 29, 50, 255)
        );
        let section = doc
            .render_slide("section", 1, SlideImageFormat::Png)
            .unwrap();
        assert_eq!(
            Pixmap::decode_png(&section)
                .unwrap()
                .pixel(0, 0)
                .unwrap()
                .red(),
            245
        );

        let bytes = doc
            .render_slide("columns", 1, SlideImageFormat::TransparentPng)
            .unwrap();
        let translucent = Pixmap::decode_png(&bytes).unwrap();
        assert_eq!(translucent.pixel(0, 0).unwrap().alpha(), 0);
        assert!(
            translucent
                .pixels()
                .iter()
                .any(|pixel| (1..255).contains(&pixel.alpha()))
        );
        assert!(
            translucent
                .pixels()
                .iter()
                .any(|pixel| pixel.alpha() == 255)
        );
        let blank = doc
            .render_slide("blank", 1, SlideImageFormat::TransparentPng)
            .unwrap();
        assert!(
            Pixmap::decode_png(&blank)
                .unwrap()
                .data()
                .iter()
                .all(|&byte| byte == 0)
        );
    }

    #[test]
    fn svg_free_jpeg_and_layout_specific_columns() {
        let doc = deck();
        let png = doc
            .render_slide("columns", 1, SlideImageFormat::TransparentPng)
            .unwrap();
        let image = Pixmap::decode_png(&png).unwrap();
        let ink_rows = image.pixels().chunks_exact(WIDTH as usize).skip(130);
        assert!(
            ink_rows
                .clone()
                .any(|row| row[80..455].iter().any(|pixel| pixel.alpha() > 0))
        );
        assert!(
            ink_rows
                .clone()
                .any(|row| row[500..880].iter().any(|pixel| pixel.alpha() > 0))
        );
        assert!(
            ink_rows
                .clone()
                .all(|row| row[462..498].iter().all(|pixel| pixel.alpha() == 0))
        );

        let jpeg = doc
            .render_slide("blank", 1, SlideImageFormat::Jpeg)
            .unwrap();
        let decoded = Document::from_jpeg(&jpeg, "image").unwrap();
        assert_eq!(decoded.inspect()["width"], 960);
        assert_eq!(decoded.inspect()["height"], 540);
    }

    #[test]
    fn wraps_shrinks_and_rejects_unrenderable_slides() {
        let mut doc = deck();
        assert!(
            doc.render_slide("unsupported", 1, SlideImageFormat::Png)
                .unwrap_err()
                .contains("missing")
        );
        assert!(
            doc.render_slide("missing", 1, SlideImageFormat::Png)
                .is_err()
        );
        assert!(doc.render_slide("blank", 0, SlideImageFormat::Png).is_err());
        assert!(doc.render_slide("blank", 5, SlideImageFormat::Png).is_err());
        let paragraph = "We follow the west path after the short bend. ".repeat(60);
        doc.edit(&[json!({"op":"add_slide","id":"wrap","title":"Walk","body":paragraph})])
            .unwrap();
        let plan = SlideRenderPlan::new(
            &doc.docs.as_ref().unwrap().deck.as_ref().unwrap().slides[4],
            SlideTheme::Paper,
        )
        .unwrap();
        assert_eq!(plan.ink.len(), 2);
        for ink in &plan.ink {
            let bounds = ink.text.path.as_ref().unwrap().bounds();
            assert!(f64::from(ink.x + bounds.left()) >= SIDES - 0.01);
            assert!(f64::from(ink.x + bounds.right()) <= SIDES + WIDE + 0.01);
            assert!(f64::from(ink.y + bounds.top()) >= TOP - 0.01);
            assert!(f64::from(ink.y + bounds.bottom()) <= BOTTOM + 0.01);
        }
        doc.edit(&[json!({"op":"set_slide","id":"wrap","body":"row\n".repeat(260)})])
            .unwrap();
        assert!(
            doc.render_slide("wrap", 1, SlideImageFormat::Png)
                .unwrap_err()
                .contains("does not fit")
        );
    }
}
