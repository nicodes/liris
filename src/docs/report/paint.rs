use std::{
    collections::BTreeSet,
    io::{self, Write},
};

use resvg::tiny_skia::{Path, PathSegment};

use super::{
    MAX_OUTPUT_BYTES, Report,
    layout::{Page, Pagination},
};
use crate::{
    bounded_output::LimitedOutput,
    docs::slides::{
        pdf::{Search, draw_path},
        render::{TextLine, Typeface},
    },
    pdf_file::File,
};

const CELL_BACKGROUND: [u8; 3] = [239, 246, 247];
const CELL_LINE: [u8; 3] = [144, 163, 170];

pub(super) fn svg(report: &Report, page: &Page) -> Result<String, String> {
    let watermark = WatermarkInk::new(report)?;
    let render = || -> io::Result<String> {
        let mut out = LimitedOutput::new(MAX_OUTPUT_BYTES as u64, "report page SVG");
        let (width, height) = (report.paper.width, report.paper.height);
        writeln!(
            out,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}pt" height="{height}pt" viewBox="0 0 {width} {height}" role="img">"#
        )?;
        writeln!(
            out,
            r##"<rect width="{width}" height="{height}" fill="#fff"/>"##
        )?;
        if let Some(ink) = &watermark {
            let [a, b, c, d, e, f] = ink.matrix;
            write!(
                out,
                r#"<g aria-hidden="true"><path fill="{}" fill-opacity="{}" transform="matrix({a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6})" d=""#,
                hex(ink.color),
                ink.opacity
            )?;
            svg_path(&mut out, &ink.path)?;
            writeln!(out, "\"/></g>")?;
        }
        for cell in &page.cells {
            let fill = if cell.header { "#eff6f7" } else { "none" };
            writeln!(
                out,
                r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" fill="{fill}" stroke="#90a3aa" stroke-width=".5"/>"##,
                cell.x, cell.y, cell.width, cell.height
            )?;
        }
        if let Some(y) = page.footnote_rule {
            let x = report.paper.margin;
            writeln!(
                out,
                r##"<path d="M {x:.3} {y:.3} h 54" stroke="#20262c" stroke-width=".5"/>"##
            )?;
        }
        for (index, line) in page.lines.iter().enumerate() {
            let link = page.source_links.get(&index);
            if let Some(url) = link {
                // The URL validator rejects quotes and angle brackets.
                write!(out, r#"<a href="{}">"#, url.replace('&', "&amp;"))?;
                writeln!(
                    out,
                    r#"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" fill="transparent"/>"#,
                    line.x, line.y, line.width, line.height
                )?;
            }
            write!(out, "<g><title>")?;
            for ch in line.text.chars() {
                match ch {
                    '<' => out.write_all(b"&lt;")?,
                    '>' => out.write_all(b"&gt;")?,
                    '&' => out.write_all(b"&amp;")?,
                    _ => write!(out, "{ch}")?,
                }
            }
            writeln!(out, "</title>")?;
            for span in &line.spans {
                let x = line.x + span.x;
                let y = line.y + line.baseline - span.rise;
                let color = hex(span.color);
                let stroke = span.size * 0.025;
                if let Some(path) = &span.path {
                    write!(
                        out,
                        r#"<path transform="translate({x:.3} {y:.3})" fill="{color}""#
                    )?;
                    if span.marks.bold == Some(true) {
                        write!(
                            out,
                            r#" stroke="{color}" stroke-width="{stroke:.3}" stroke-linejoin="round""#
                        )?;
                    }
                    write!(out, r#" d=""#)?;
                    svg_path(&mut out, path)?;
                    writeln!(out, "\"/>")?;
                }
                for (mark, offset) in [
                    (span.marks.underline, span.size * 0.1),
                    (span.marks.strike, -span.size * 0.29),
                ] {
                    if mark == Some(true) {
                        writeln!(
                            out,
                            r#"<rect x="{x:.3}" y="{:.3}" width="{:.3}" height="{:.3}" fill="{color}"/>"#,
                            y + offset,
                            span.width,
                            (span.size * 0.045).max(0.5)
                        )?;
                    }
                }
            }
            writeln!(out, "</g>")?;
            if link.is_some() {
                writeln!(out, "</a>")?;
            }
        }
        writeln!(out, "</svg>")?;
        String::from_utf8(out.bytes).map_err(io::Error::other)
    };
    render().map_err(|error| error.to_string())
}

pub(super) fn pdf(report: &Report, pagination: &Pagination) -> Result<Vec<u8>, String> {
    let watermark = WatermarkInk::new(report)?;
    let render = || -> io::Result<Vec<u8>> {
        let mut file = File::new(MAX_OUTPUT_BYTES as u64, "report PDF")?;
        let pages = file.reserve();
        let root = file.reserve();
        let (width, height) = (report.paper.width, report.paper.height);
        let linked_pages = pagination
            .pages
            .iter()
            .any(|page| !page.contents_links.is_empty())
            .then(|| {
                (0..pagination.pages.len())
                    .map(|_| file.reserve())
                    .collect::<Vec<_>>()
            });
        let watermark_resource = if let Some(ink) = &watermark {
            let id = file.reserve();
            file.object(
                id,
                format_args!("<< /Type /ExtGState /ca {:.6} >>", ink.opacity),
            )?;
            format!(" /ExtGState << /WM {id} 0 R >>")
        } else {
            String::new()
        };
        let mut page_ids = Vec::new();
        let mut search = Search::default();
        for (index, page) in pagination.pages.iter().enumerate() {
            let id = linked_pages
                .as_ref()
                .map_or_else(|| file.reserve(), |pages| pages[index]);
            let content = file.reserve();
            let mut fonts = BTreeSet::new();
            let mut out = LimitedOutput::new(MAX_OUTPUT_BYTES as u64, "report PDF page");
            writeln!(out, "1 0 0 -1 0 {height:.4} cm")?;
            if let Some(ink) = &watermark {
                let [a, b, c, d, e, f] = ink.matrix;
                writeln!(out, "q {a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6} cm /WM gs")?;
                rgb(&mut out, ink.color, "rg")?;
                draw_path(&mut out, &ink.path)?;
                writeln!(out, "f Q")?;
            }
            for cell in &page.cells {
                let area = format!(
                    "{:.3} {:.3} {:.3} {:.3} re",
                    cell.x, cell.y, cell.width, cell.height
                );
                if cell.header {
                    rgb(&mut out, CELL_BACKGROUND, "rg")?;
                    writeln!(out, "{area} f")?;
                }
                rgb(&mut out, CELL_LINE, "RG")?;
                writeln!(out, ".5 w {area} S")?;
            }
            if let Some(y) = page.footnote_rule {
                let x = report.paper.margin;
                let end = x + 54.0;
                rgb(&mut out, [32, 38, 44], "RG")?;
                writeln!(out, ".5 w {x:.3} {y:.3} m {end:.3} {y:.3} l S")?;
            }
            for line in &page.lines {
                let baseline = line.y + line.baseline;
                for span in &line.spans {
                    let y = baseline - span.rise;
                    let x = line.x + span.x;
                    rgb(&mut out, span.color, "rg")?;
                    if let Some(path) = &span.path {
                        writeln!(out, "q 1 0 0 1 {x:.3} {y:.3} cm")?;
                        let bold = span.marks.bold == Some(true);
                        if bold {
                            rgb(&mut out, span.color, "RG")?;
                            writeln!(out, "{:.3} w 1 j", span.size * 0.025)?;
                        }
                        draw_path(&mut out, path)?;
                        writeln!(out, "{} Q", if bold { "B" } else { "f" })?;
                    }
                    for (mark, offset) in [
                        (span.marks.underline, span.size * 0.1),
                        (span.marks.strike, -span.size * 0.29),
                    ] {
                        if mark == Some(true) {
                            writeln!(
                                out,
                                "{x:.3} {:.3} {:.3} {:.3} re f",
                                y + offset,
                                span.width,
                                (span.size * 0.045).max(0.5)
                            )?;
                        }
                    }
                }
                search.line(
                    &mut file,
                    &mut out,
                    &mut fonts,
                    &TextLine {
                        x: 0.0,
                        source: line.text.clone(),
                        width: f64::from(line.width),
                        baseline: 0.0,
                    },
                    [f64::from(line.x), f64::from(baseline)],
                    f64::from(line.size),
                )?;
            }
            file.stream(content, &out.bytes)?;
            let font_resources = fonts
                .into_iter()
                .map(|font| format!("/F{font} {font} 0 R"))
                .collect::<Vec<_>>()
                .join(" ");
            let mut links = Vec::new();
            for link in &page.contents_links {
                let &(physical, top) = &pagination.heading_tops[&link.paragraph];
                let target = linked_pages.as_ref().expect("linked pages reserved")[physical - 1];
                let annotation = file.reserve();
                let y0 = height - link.y - link.height;
                let y1 = height - link.y;
                let x1 = link.x + link.width;
                let target_y = height - top;
                file.object(annotation, format_args!(
                    "<< /Type /Annot /Subtype /Link /Rect [{:.3} {y0:.3} {x1:.3} {y1:.3}] /Border [0 0 0] /Dest [{target} 0 R /XYZ null {target_y:.3} null] >>",
                    link.x
                ))?;
                links.push(format!("{annotation} 0 R"));
            }
            for (index, url) in &page.source_links {
                let line = &page.lines[*index];
                let annotation = file.reserve();
                let y0 = height - line.y - line.height;
                let y1 = height - line.y;
                let x1 = line.x + line.width;
                let encoded = url
                    .bytes()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join("");
                file.object(annotation, format_args!(
                    "<< /Type /Annot /Subtype /Link /Rect [{:.3} {y0:.3} {x1:.3} {y1:.3}] /Border [0 0 0] /A << /S /URI /URI <{encoded}> >> >>",
                    line.x
                ))?;
                links.push(format!("{annotation} 0 R"));
            }
            let annotations = if links.is_empty() {
                String::new()
            } else {
                format!(" /Annots [{}]", links.join(" "))
            };
            file.object(id, format_args!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {width:.4} {height:.4}] /Contents {content} 0 R /Resources << /Font << {font_resources} >>{watermark_resource} >>{annotations} >>"))?;
            page_ids.push(format!("{id} 0 R"));
        }
        search.finish(&mut file)?;
        file.object(
            pages,
            format_args!(
                "<< /Type /Pages /Count {} /Kids [{}] >>",
                page_ids.len(),
                page_ids.join(" ")
            ),
        )?;
        let labels = pagination
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| format!("{index} << /P ({}) >>", page.info.label))
            .collect::<Vec<_>>()
            .join(" ");
        file.object(
            root,
            format_args!(
                "<< /Type /Catalog /Pages {pages} 0 R /PageLabels << /Nums [{labels}] >> >>"
            ),
        )?;
        file.finish(root)
    };
    render().map_err(|error| error.to_string())
}

struct WatermarkInk {
    path: Path,
    matrix: [f32; 6],
    color: [u8; 3],
    opacity: f32,
}

impl WatermarkInk {
    fn new(report: &Report) -> Result<Option<Self>, String> {
        let Some(watermark) = &report.watermark else {
            return Ok(None);
        };
        if watermark.opacity == 0.0 {
            return Ok(None);
        }
        let mut geometry_budget = 64_000;
        let (_, path) =
            Typeface::new(false)?.glyph_run(&watermark.text, 48.0, false, &mut geometry_budget)?;
        let path = path.ok_or("report watermark has no visible glyphs")?;
        let bounds = path.bounds();
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return Err("report watermark has no visible glyph area".into());
        }
        let [width, height] = watermark.dimensions(&report.paper);
        let sx = width / bounds.width();
        let sy = height / bounds.height();
        let angle = if watermark.diagonal {
            -std::f32::consts::FRAC_PI_4
        } else {
            0.0
        };
        let (sin, cos) = angle.sin_cos();
        let [a, b, c, d] = [sx * cos, sx * sin, -sy * sin, sy * cos];
        let x = bounds.left() + bounds.width() / 2.0;
        let y = bounds.top() + bounds.height() / 2.0;
        let e = report.paper.width / 2.0 - a * x - c * y;
        let f = report.paper.height / 2.0 - b * x - d * y;
        let color = [1, 3, 5].map(|i| {
            u8::from_str_radix(&watermark.color[i..i + 2], 16).expect("validated report color")
        });
        Ok(Some(Self {
            path,
            matrix: [a, b, c, d, e, f],
            color,
            opacity: watermark.opacity,
        }))
    }
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn rgb(out: &mut impl Write, channels: [u8; 3], command: &str) -> io::Result<()> {
    let [r, g, b] = channels.map(|value| f64::from(value) / 255.0);
    writeln!(out, "{r:.5} {g:.5} {b:.5} {command}")
}

fn svg_path(out: &mut impl Write, path: &Path) -> io::Result<()> {
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => write!(out, "M{:.3} {:.3}", p.x, p.y)?,
            PathSegment::LineTo(p) => write!(out, "L{:.3} {:.3}", p.x, p.y)?,
            PathSegment::QuadTo(a, p) => {
                write!(out, "Q{:.3} {:.3} {:.3} {:.3}", a.x, a.y, p.x, p.y)?
            }
            PathSegment::CubicTo(a, b, p) => write!(
                out,
                "C{:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
                a.x, a.y, b.x, b.y, p.x, p.y
            )?,
            PathSegment::Close => out.write_all(b"Z")?,
        }
    }
    Ok(())
}
