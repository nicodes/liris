use std::{
    collections::BTreeSet,
    fmt::Write as _,
    io::{self, Write},
};

use resvg::tiny_skia::{Color, Path, PathSegment, Point};

use super::{
    Deck, Document, Slide,
    artwork::{HEIGHT, WIDTH},
    render::{SlideRenderPlan, Text, Typeface, prepare_text},
};
use crate::{bounded_output::LimitedOutput, pdf_file::File};

mod media;
pub(in crate::docs) mod search;

pub(in crate::docs) use search::Search;

pub const PDF_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SlidePdfLayout {
    #[default]
    Slides,
    Notes,
    Handouts,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SlidePaper {
    #[default]
    Letter,
    Legal,
    A4,
    A3,
}

#[derive(Clone, Copy, Debug)]
pub struct SlidePdfOptions<'a> {
    pub layout: SlidePdfLayout,
    pub slides: Option<&'a str>,
    pub include_hidden: bool,
    pub text_layer: bool,
    pub paper: SlidePaper,
    pub landscape: bool,
    pub per_page: u8,
    pub frame: bool,
}

impl Default for SlidePdfOptions<'_> {
    fn default() -> Self {
        Self {
            layout: SlidePdfLayout::Slides,
            slides: None,
            include_hidden: false,
            text_layer: true,
            paper: SlidePaper::Letter,
            landscape: false,
            per_page: 6,
            frame: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct SlidePdfInfo {
    pub slides: usize,
    pub pages: usize,
    pub width: f64,
    pub height: f64,
}

struct Plan<'a> {
    info: SlidePdfInfo,
    slides: Vec<&'a Slide>,
    deck: &'a Deck,
    columns: usize,
    rows: usize,
}

impl Document {
    /// Validates slide selection and page dimensions without drawing PDF artwork.
    pub fn slide_pdf_info(&self, options: SlidePdfOptions<'_>) -> Result<SlidePdfInfo, String> {
        Ok(self.slide_pdf_plan(options)?.info)
    }

    fn slide_pdf_plan(&self, options: SlidePdfOptions<'_>) -> Result<Plan<'_>, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slides = deck.selected_slides(options.slides, options.include_hidden)?;
        let (width, height) = if options.layout == SlidePdfLayout::Slides {
            (f64::from(WIDTH), f64::from(HEIGHT))
        } else {
            let (w, h) = match options.paper {
                SlidePaper::Letter => (612.0, 792.0),
                SlidePaper::Legal => (612.0, 1008.0),
                SlidePaper::A4 => (595.28, 841.89),
                SlidePaper::A3 => (841.89, 1190.55),
            };
            if options.landscape { (h, w) } else { (w, h) }
        };
        let (columns, rows) = if options.layout == SlidePdfLayout::Handouts {
            match options.per_page {
                1 => (1, 1),
                2 => (1, 2),
                3 => (1, 3),
                4 => (2, 2),
                6 => (2, 3),
                9 => (3, 3),
                _ => return Err("handout slides per page must be 1, 2, 3, 4, 6 or 9".into()),
            }
        } else {
            (1, 1)
        };
        let info = SlidePdfInfo {
            slides: slides.len(),
            pages: slides.len().div_ceil(columns * rows),
            width,
            height,
        };
        Ok(Plan {
            info,
            slides,
            deck,
            columns,
            rows,
        })
    }

    /// Exports the selected slides as a portable vector PDF with optional searchable text.
    pub fn export_slides_pdf(&self, options: SlidePdfOptions<'_>) -> Result<Vec<u8>, String> {
        let plan = self.slide_pdf_plan(options)?;
        encode(plan, options).map_err(|error| error.to_string())
    }
}

fn encode(plan: Plan<'_>, options: SlidePdfOptions<'_>) -> io::Result<Vec<u8>> {
    let mut file = File::new(PDF_MAX_BYTES as u64, "slide PDF")?;
    let catalog = file.reserve();
    let pages = file.reserve();
    let mut search = Search::default();
    let mut media = media::Media::default();
    let mut page_ids = String::new();
    for (number, slides) in plan.slides.chunks(plan.columns * plan.rows).enumerate() {
        let page = file.reserve();
        let content = file.reserve();
        let mut fonts = BTreeSet::new();
        let mut images = BTreeSet::new();
        let mut stream = LimitedOutput::new(PDF_MAX_BYTES as u64, "slide PDF page");
        let (w, h) = (plan.info.width, plan.info.height);
        writeln!(stream, "1 0 0 -1 0 {h:.4} cm")?;
        for (index, slide) in slides.iter().enumerate() {
            let cell = page_cell(&plan, options.layout, index);
            let art = SlideRenderPlan::for_deck(slide, plan.deck)
                .map_err(|error| io::Error::other(format!("slide {:?}: {error}", slide.id)))?;
            let bbox = cell.fit_slide();
            let factor = bbox.w / f64::from(WIDTH);
            writeln!(
                stream,
                "q {factor:.7} 0 0 {factor:.7} {:.4} {:.4} cm",
                bbox.x, bbox.y
            )?;
            rgb(&mut stream, art.background)?;
            writeln!(stream, "0 0 {WIDTH} {HEIGHT} re f")?;
            for ink in &art.ink {
                let position = [f64::from(ink.x), f64::from(ink.y)];
                draw_text(&mut stream, &ink.text, position, ink.color)?;
                if options.text_layer {
                    searchable_text(
                        &mut search,
                        &mut file,
                        &mut stream,
                        &mut fonts,
                        &ink.text,
                        position,
                    )?;
                }
            }
            let mut page = media::Page {
                file: &mut file,
                search: options.text_layer.then_some(&mut search),
                images: &mut images,
                fonts: &mut fonts,
            };
            for object in art.objects {
                media.paint(object, &mut page, &mut stream)?;
            }
            writeln!(stream, "Q")?;
            if options.frame && options.layout != SlidePdfLayout::Slides {
                writeln!(
                    stream,
                    ".45 G .6 w {:.4} {:.4} {:.4} {:.4} re S",
                    bbox.x, bbox.y, bbox.w, bbox.h
                )?;
            }
            if options.layout == SlidePdfLayout::Handouts && plan.rows == 3 && plan.columns == 1 {
                let right = bbox.x + bbox.w + 24.0;
                let end = w - 54.0;
                let mut y = bbox.y + 18.0;
                while y <= bbox.y + bbox.h {
                    writeln!(
                        stream,
                        ".65 G .45 w {right:.4} {y:.4} m {end:.4} {y:.4} l S"
                    )?;
                    y += 22.0;
                }
            }
            if options.layout == SlidePdfLayout::Notes && !slide.notes.is_empty() {
                let mut face = Typeface::new(false).map_err(io::Error::other)?;
                let notes = face
                    .fit(
                        &prepare_text(&slide.notes),
                        12.0,
                        1.35,
                        w * 0.8,
                        h * (0.92 - 0.455),
                    )
                    .map_err(io::Error::other)?
                    .ok_or_else(|| {
                        io::Error::other(format!(
                            "speaker notes on slide {:?} do not fit the PDF page",
                            slide.id
                        ))
                    })?;
                let position = [w * 0.1, h * 0.455];
                draw_text(&mut stream, &notes, position, Color::BLACK)?;
                if options.text_layer {
                    searchable_text(
                        &mut search,
                        &mut file,
                        &mut stream,
                        &mut fonts,
                        &notes,
                        position,
                    )?;
                }
            }
        }
        if options.layout == SlidePdfLayout::Handouts {
            let mut footer = Typeface::new(false).map_err(io::Error::other)?;
            let footer = footer
                .fit(&(number + 1).to_string(), 9.0, 1.2, 64.0, 18.0)
                .map_err(io::Error::other)?
                .ok_or_else(|| io::Error::other("PDF footer text overflows"))?;
            let position = [w - 70.0, h - 36.0];
            draw_text(
                &mut stream,
                &footer,
                position,
                Color::from_rgba8(80, 80, 80, 255),
            )?;
            if options.text_layer {
                searchable_text(
                    &mut search,
                    &mut file,
                    &mut stream,
                    &mut fonts,
                    &footer,
                    position,
                )?;
            }
        }
        let mut resources = String::new();
        for font in fonts {
            let _ = write!(resources, "/F{font} {font} 0 R ");
        }
        let mut xobjects = String::new();
        if !images.is_empty() {
            xobjects.push_str(" /XObject <<");
            for id in images {
                let _ = write!(xobjects, "/I{id} {id} 0 R ");
            }
            xobjects.push_str(">>");
        }
        file.object(page,format_args!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Resources << /Font <<{resources}>>{xobjects} >> /Contents {content} 0 R >>"))?;
        file.stream(content, &stream.bytes)?;
        let _ = write!(page_ids, "{page} 0 R ");
    }
    search.finish(&mut file)?;
    file.object(
        pages,
        format_args!(
            "<< /Type /Pages /Count {} /Kids [{page_ids}] >>",
            plan.info.pages
        ),
    )?;
    file.object(
        catalog,
        format_args!("<< /Type /Catalog /Pages {pages} 0 R >>"),
    )?;
    file.finish(catalog)
}

#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn fit_slide(self) -> Self {
        let ratio = f64::from(WIDTH) / f64::from(HEIGHT);
        let w = self.w.min(self.h * ratio);
        let h = w / ratio;
        Self {
            x: self.x + (self.w - w) * 0.5,
            y: self.y + (self.h - h) * 0.5,
            w,
            h,
        }
    }
}

fn page_cell(plan: &Plan<'_>, layout: SlidePdfLayout, index: usize) -> Rect {
    let (w, h) = (plan.info.width, plan.info.height);
    match layout {
        SlidePdfLayout::Slides => Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        },
        SlidePdfLayout::Notes => Rect {
            x: w * 0.1,
            y: h * 0.078,
            w: w * 0.8,
            h: h * (0.412 - 0.078),
        },
        SlidePdfLayout::Handouts => {
            let cols = plan.columns;
            let rows = plan.rows;
            let cw = (w - 108.0 - 18.0 * (cols - 1) as f64) / cols as f64;
            let ch = (h - 126.0 - 18.0 * (rows - 1) as f64) / rows as f64;
            Rect {
                x: 54.0 + (index % cols) as f64 * (cw + 18.0),
                y: 54.0 + (index / cols) as f64 * (ch + 18.0),
                w: if cols == 1 && rows == 3 {
                    (cw - 18.0) * 0.5
                } else {
                    cw
                },
                h: ch,
            }
        }
    }
}

fn searchable_text(
    search: &mut Search,
    file: &mut File,
    out: &mut impl Write,
    fonts: &mut BTreeSet<usize>,
    text: &Text,
    position: [f64; 2],
) -> io::Result<()> {
    for line in &text.lines {
        search.line(
            file,
            out,
            fonts,
            line,
            [position[0] + line.x, position[1] + line.baseline],
            text.size,
        )?;
    }
    Ok(())
}

fn draw_text(
    out: &mut impl Write,
    text: &Text,
    position: [f64; 2],
    color: Color,
) -> io::Result<()> {
    if let Some(path) = &text.path {
        let [x, y] = position;
        writeln!(out, "q 1 0 0 1 {x:.4} {y:.4} cm")?;
        rgb(out, color)?;
        draw_path(out, path)?;
        writeln!(out, "f Q")?;
    }
    Ok(())
}

fn rgb(out: &mut impl Write, color: Color) -> io::Result<()> {
    writeln!(
        out,
        "{:.5} {:.5} {:.5} rg",
        color.red(),
        color.green(),
        color.blue()
    )
}

pub(in crate::docs) fn draw_path(out: &mut impl Write, path: &Path) -> io::Result<()> {
    let mut previous = Point::default();
    let mut first = Point::default();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                writeln!(out, "{:.3} {:.3} m", p.x, p.y)?;
                previous = p;
                first = p;
            }
            PathSegment::LineTo(p) => {
                writeln!(out, "{:.3} {:.3} l", p.x, p.y)?;
                previous = p;
            }
            PathSegment::QuadTo(c, p) => {
                let a = [
                    previous.x + (c.x - previous.x) * 2.0 / 3.0,
                    previous.y + (c.y - previous.y) * 2.0 / 3.0,
                ];
                let b = [p.x + (c.x - p.x) * 2.0 / 3.0, p.y + (c.y - p.y) * 2.0 / 3.0];
                writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                    a[0], a[1], b[0], b[1], p.x, p.y
                )?;
                previous = p;
            }
            PathSegment::CubicTo(a, b, p) => {
                writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                    a.x, a.y, b.x, b.y, p.x, p.y
                )?;
                previous = p;
            }
            PathSegment::Close => {
                writeln!(out, "h")?;
                previous = first;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn deck() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"first","title":"Café final","body":"office","notes":"Notes Café"}),
            json!({"op":"add_slide","id":"hidden","title":"Hidden","hidden":true}),
            json!({"op":"add_slide","id":"other","title":"Other"}),
        ]).unwrap();
        doc
    }

    #[test]
    fn vector_slides_and_search_layers_follow_selection_and_privacy() {
        let doc = deck();
        let opts = SlidePdfOptions {
            slides: Some("3,2-1"),
            ..Default::default()
        };
        let info = doc.slide_pdf_info(opts).unwrap();
        assert_eq!(
            info,
            SlidePdfInfo {
                slides: 2,
                pages: 2,
                width: 960.0,
                height: 540.0
            }
        );
        let bytes = doc.export_slides_pdf(opts).unwrap();
        assert_eq!(bytes, doc.export_slides_pdf(opts).unwrap());
        let pdf = String::from_utf8_lossy(&bytes);
        assert!(pdf.starts_with("%PDF-1.7"));
        assert!(pdf.contains("/Subtype /Type3"));
        assert!(pdf.contains("/ToUnicode"));
        assert!(pdf.contains("FEFF00430061006600E9002000660069006E0061006C"));
        assert!(pdf.contains("FEFF006F00660066006900630065"));
        assert!(!pdf.contains("FEFF004E006F007400650073"));
        assert!(!pdf.contains("/Subtype /Image"));
        assert!(
            pdf.find("FEFF004F0074006800650072").unwrap()
                < pdf.find("FEFF00430061006600E9").unwrap()
        );

        let xref = pdf
            .split("startxref\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        assert!(bytes[xref..].starts_with(b"xref\n"));
        let entries = std::str::from_utf8(&bytes[xref..]).unwrap().lines().skip(3);
        for (index, entry) in entries.take_while(|line| line.ends_with(" n ")).enumerate() {
            let offset = entry[..10].parse::<usize>().unwrap();
            assert!(bytes[offset..].starts_with(format!("{} 0 obj\n", index + 1).as_bytes()));
        }
        let opaque = doc
            .export_slides_pdf(SlidePdfOptions {
                text_layer: false,
                ..opts
            })
            .unwrap();
        let opaque = String::from_utf8_lossy(&opaque);
        assert!(!opaque.contains("/ToUnicode"));
        assert!(!opaque.contains("/ActualText"));
        assert!(opaque.contains(" re f"));
    }

    #[test]
    fn notes_and_handout_geometry_and_limits() {
        let mut doc = deck();
        let notes = SlidePdfOptions {
            layout: SlidePdfLayout::Notes,
            paper: SlidePaper::A4,
            landscape: true,
            ..Default::default()
        };
        let info = doc.slide_pdf_info(notes).unwrap();
        assert_eq!((info.width, info.height, info.pages), (841.89, 595.28, 2));
        let bytes = doc.export_slides_pdf(notes).unwrap();
        assert!(
            String::from_utf8_lossy(&bytes)
                .contains("FEFF004E006F007400650073002000430061006600E9")
        );
        assert!(String::from_utf8_lossy(&bytes).contains(".45 G .6 w"));
        let unframed = doc
            .export_slides_pdf(SlidePdfOptions {
                frame: false,
                ..notes
            })
            .unwrap();
        assert!(!String::from_utf8_lossy(&unframed).contains(".45 G .6 w"));
        let handout = SlidePdfOptions {
            layout: SlidePdfLayout::Handouts,
            per_page: 3,
            include_hidden: true,
            ..Default::default()
        };
        assert_eq!(doc.slide_pdf_info(handout).unwrap().pages, 1);
        assert!(
            String::from_utf8_lossy(&doc.export_slides_pdf(handout).unwrap())
                .contains(".65 G .45 w")
        );
        assert!(
            doc.slide_pdf_info(SlidePdfOptions {
                per_page: 5,
                ..handout
            })
            .is_err()
        );

        doc.edit(&[json!({"op":"set_slide","id":"first","notes":"line\n".repeat(90)})])
            .unwrap();
        assert!(
            doc.export_slides_pdf(notes)
                .unwrap_err()
                .contains("do not fit")
        );
        assert!(doc.export_slides_pdf(handout).is_ok());
    }
}
