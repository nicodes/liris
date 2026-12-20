use std::fmt::Write;

use kurbo::Affine;
use resvg::{
    tiny_skia::{Pixmap, Transform as RasterTransform},
    usvg,
};
use serde_json::{Value, json};

use super::{Graphic, MarkKind, Point, Sheet, Sketch, scene::Transform};
use crate::{docs::pdf::outline::Outlines, pdf_file::File, sketch::svg::write_graphic};

const POINTS_PER_MM: f64 = 72.0 / 25.4;
const PDF_LIMIT: u64 = 4 * 1024 * 1024;
const FOOTER: f64 = 13.0;
const PRINT_DPI: u32 = 300;
const MAX_PRINT_PIXELS: u64 = 18_000_000;

fn raster_size(paper_mm: Point) -> [u32; 2] {
    paper_mm.map(|mm| (mm * f64::from(PRINT_DPI) / 25.4).round() as u32)
}

struct Item {
    graphic: Graphic,
    color: String,
    stroke: f64,
}

struct Plan<'a> {
    sheet: &'a Sheet,
    size: Point,
    bounds: [Point; 2],
    placement: Point,
    items: Vec<Item>,
}

impl<'a> Plan<'a> {
    fn new(sketch: &'a Sketch) -> Result<Self, String> {
        let sheet = sketch
            .details
            .sheet
            .as_ref()
            .ok_or("set a sketch plot sheet first")?;
        let size = sheet.size();
        let margin = sheet.margin_mm;
        let scale = sheet.scale;
        let marks = sketch.detail_scene()?.marks(scale);
        let resolved = sketch.resolve()?;
        let mut items = Vec::new();
        for layer in sketch.layers.iter().filter(|layer| layer.visible) {
            for mark in marks
                .iter()
                .filter(|mark| mark.layer == layer.id && mark.kind == MarkKind::Hatch)
            {
                for shape in &mark.shapes {
                    items.push(Item {
                        graphic: shape.clone(),
                        color: layer.color.clone(),
                        stroke: 0.13,
                    });
                }
            }
            for entity in resolved.iter().filter(|entity| entity.layer == layer.id) {
                items.push(Item {
                    graphic: Graphic::primitive(entity.geometry, Transform::identity())?,
                    color: layer.color.clone(),
                    stroke: 0.25,
                });
            }
            for mark in marks
                .iter()
                .filter(|mark| mark.layer == layer.id && mark.kind != MarkKind::Hatch)
            {
                let stroke = if matches!(mark.kind, MarkKind::Measurement | MarkKind::Radial) {
                    0.18
                } else {
                    0.25
                };
                for shape in &mark.shapes {
                    items.push(Item {
                        graphic: shape.clone(),
                        color: layer.color.clone(),
                        stroke,
                    });
                }
            }
        }
        if items.is_empty() {
            return Err("plot requires visible sketch geometry".into());
        }
        let mut bounds = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
        for item in &items {
            for point in item.graphic.points() {
                for (i, value) in point.into_iter().enumerate() {
                    let pad = item.stroke * scale / 2.0;
                    bounds[0][i] = bounds[0][i].min(value - pad);
                    bounds[1][i] = bounds[1][i].max(value + pad);
                }
            }
        }
        let span = [
            (bounds[1][0] - bounds[0][0]) / scale,
            (bounds[1][1] - bounds[0][1]) / scale,
        ];
        let artwork = [size[0] - 2.0 * margin, size[1] - 2.0 * margin - FOOTER];
        if span[0] > artwork[0] || span[1] > artwork[1] {
            return Err(format!(
                "drawing does not fit the selected sheet at 1:{scale}; choose a larger paper or scale denominator"
            ));
        }
        if sheet.title.len() as f64 * 3.2 * 0.72 > artwork[0] {
            return Err("plot title does not fit the sheet margins".into());
        }
        let placement = [
            margin + (artwork[0] - span[0]) / 2.0 - bounds[0][0] / scale,
            margin + FOOTER + (artwork[1] - span[1]) / 2.0 - bounds[0][1] / scale,
        ];
        Ok(Self {
            sheet,
            size,
            bounds,
            placement,
            items,
        })
    }

    fn page_items(&self) -> impl Iterator<Item = Item> + '_ {
        let margin = self.sheet.margin_mm;
        let heading = Graphic::Text {
            at: [self.size[0] / 2.0, margin + 7.5],
            text: self.sheet.title.clone(),
            height: 3.2,
            rotation: 0.0,
        };
        let legend = Graphic::Text {
            at: [self.size[0] / 2.0, margin + 2.0],
            text: format!("Scale 1:{}", self.sheet.scale),
            height: 2.5,
            rotation: 0.0,
        };
        let rule = Graphic::Line {
            from: [margin, margin + FOOTER - 0.5],
            to: [self.size[0] - margin, margin + FOOTER - 0.5],
        };
        self.items
            .iter()
            .map(move |item| Item {
                graphic: project(&item.graphic, self.placement, 1.0 / self.sheet.scale),
                color: item.color.clone(),
                stroke: item.stroke,
            })
            .chain([heading, legend, rule].into_iter().map(|graphic| Item {
                graphic,
                color: "#26384a".into(),
                stroke: 0.2,
            }))
    }
}

fn project(shape: &Graphic, at: Point, scale: f64) -> Graphic {
    let point = |[x, y]: Point| [at[0] + x * scale, at[1] + y * scale];
    match shape {
        Graphic::Line { from, to } => Graphic::Line {
            from: point(*from),
            to: point(*to),
        },
        Graphic::Path {
            points,
            closed,
            filled,
        } => Graphic::Path {
            points: points.iter().copied().map(point).collect(),
            closed: *closed,
            filled: *filled,
        },
        Graphic::Arc { arc } => Graphic::Arc {
            arc: crate::sketch::arc::CircularArc {
                center: point(arc.center),
                radius: arc.radius * scale,
                ..*arc
            },
        },
        Graphic::Circle { center, radius } => Graphic::Circle {
            center: point(*center),
            radius: radius * scale,
        },
        Graphic::Text {
            at,
            text,
            height,
            rotation,
        } => Graphic::Text {
            at: point(*at),
            text: text.clone(),
            height: height * scale,
            rotation: *rotation,
        },
    }
}

pub(in crate::sketch) fn info(sketch: &Sketch) -> Result<Value, String> {
    let plan = Plan::new(sketch)?;
    Ok(
        json!({"sheet":plan.sheet,"paper_mm":plan.size,"model_bounds_mm":plan.bounds,"model_origin_on_paper_mm":plan.placement,"png":{"dpi":PRINT_DPI,"pixels":raster_size(plan.size)}}),
    )
}

pub(in crate::sketch) fn svg(sketch: &Sketch) -> Result<String, String> {
    write_svg(&Plan::new(sketch)?, None)
}

fn write_svg(plan: &Plan<'_>, mut outlines: Option<Outlines>) -> Result<String, String> {
    let [width, height] = plan.size;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n  <rect width=\"{width}\" height=\"{height}\" fill=\"white\"/>\n"
    );
    for item in plan.page_items() {
        writeln!(
            out,
            "  <g stroke=\"{}\" color=\"{}\" stroke-width=\"{}\">",
            item.color, item.color, item.stroke
        )
        .unwrap();
        if let (
            Graphic::Text {
                at: [x, y],
                text,
                height: size,
                rotation,
            },
            Some(font),
        ) = (&item.graphic, outlines.as_mut())
        {
            let matrix = Affine::translate((*x, height - y))
                * Affine::scale_non_uniform(1.0, -1.0)
                * Affine::rotate(rotation.to_radians());
            let advance = size * 0.52;
            let left = -(text.chars().count() as f64 * advance) / 2.0;
            for (index, letter) in text.chars().enumerate() {
                let position = matrix * Affine::translate((left + advance * index as f64, 0.0));
                let path = font.path(letter, position, *size, advance)?;
                if !path.is_empty() {
                    writeln!(
                        out,
                        "      <path d=\"{path}\" stroke=\"none\" fill=\"currentColor\"/>"
                    )
                    .unwrap();
                }
            }
        } else {
            write_graphic(&mut out, &item.graphic, height);
        }
        out.push_str("  </g>\n");
    }
    out.push_str("</svg>\n");
    Ok(out)
}

pub(in crate::sketch) fn png(sketch: &Sketch) -> Result<Vec<u8>, String> {
    let plan = Plan::new(sketch)?;
    let [width, height] = raster_size(plan.size);
    if u64::from(width) * u64::from(height) > MAX_PRINT_PIXELS {
        return Err("sketch raster plot exceeds the print pixel budget".into());
    }
    let svg = write_svg(&plan, Some(Outlines::new()?))?;
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .map_err(|error| format!("cannot interpret sketch plot: {error}"))?;
    let mut pixmap = Pixmap::new(width, height).ok_or("cannot allocate sketch plot raster")?;
    let scale = RasterTransform::from_scale(
        width as f32 / tree.size().width(),
        height as f32 / tree.size().height(),
    );
    resvg::render(&tree, scale, &mut pixmap.as_mut());
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels_per_m = (f64::from(PRINT_DPI) / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: pixels_per_m,
        yppu: pixels_per_m,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(pixmap.data())
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(bytes)
}

pub(in crate::sketch) fn pdf(sketch: &Sketch) -> Result<Vec<u8>, String> {
    let plan = Plan::new(sketch)?;
    write_pdf(&plan).map_err(|error| format!("cannot write sketch PDF: {error}"))
}

fn write_pdf(plan: &Plan<'_>) -> std::io::Result<Vec<u8>> {
    let mut file = File::new(PDF_LIMIT, "sketch PDF")?;
    let catalog = file.reserve();
    let pages = file.reserve();
    let page = file.reserve();
    let stream = file.reserve();
    let font = file.reserve();
    file.object(
        catalog,
        format_args!("<< /Type /Catalog /Pages {pages} 0 R >>"),
    )?;
    file.object(
        pages,
        format_args!("<< /Type /Pages /Count 1 /Kids [{page} 0 R] >>"),
    )?;
    let [w, h] = plan.size.map(|value| value * POINTS_PER_MM);
    file.object(page, format_args!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {w:.8} {h:.8}] /Resources << /Font << /F1 {font} 0 R >> >> /Contents {stream} 0 R >>"))?;
    file.object(
        font,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    )?;
    let mut contents = format!("q\n{POINTS_PER_MM:.10} 0 0 {POINTS_PER_MM:.10} 0 0 cm\n1 J 1 j\n");
    for item in plan.page_items() {
        let rgb = |index| {
            f64::from(
                u8::from_str_radix(&item.color[index..index + 2], 16)
                    .expect("validated layer color"),
            ) / 255.0
        };
        let [r, g, b] = [rgb(1), rgb(3), rgb(5)];
        writeln!(
            contents,
            "{r:.6} {g:.6} {b:.6} RG {r:.6} {g:.6} {b:.6} rg {:.4} w",
            item.stroke
        )
        .unwrap();
        pdf_graphic(&mut contents, &item.graphic);
    }
    contents.push_str("Q\n");
    file.stream(stream, contents.as_bytes())?;
    file.finish(catalog)
}

fn pdf_graphic(out: &mut String, graphic: &Graphic) {
    match graphic {
        Graphic::Line {
            from: [x, y],
            to: [u, v],
        } => writeln!(out, "{x:.6} {y:.6} m {u:.6} {v:.6} l S").unwrap(),
        Graphic::Path {
            points,
            closed,
            filled,
        } => {
            for (i, [x, y]) in points.iter().enumerate() {
                write!(out, "{x:.6} {y:.6} {} ", if i == 0 { "m" } else { "l" }).unwrap();
            }
            if *closed {
                out.push_str("h ");
            }
            out.push_str(if *filled { "f\n" } else { "S\n" });
        }
        Graphic::Arc { arc } => {
            let [[x, y], _] = arc.endpoints();
            write!(out, "{x:.6} {y:.6} m ").unwrap();
            for [[a, b], [c, d], [x, y]] in arc.pdf_curves() {
                write!(out, "{a:.6} {b:.6} {c:.6} {d:.6} {x:.6} {y:.6} c ").unwrap();
            }
            out.push_str("S\n");
        }
        Graphic::Circle {
            center: [x, y],
            radius: r,
        } => {
            let k = r * 0.5522847498307936;
            let [left, right, bottom, top] = [x - r, x + r, y - r, y + r];
            let [xl, xr, yb, yt] = [x - k, x + k, y - k, y + k];
            writeln!(out,"{right:.6} {y:.6} m {right:.6} {yt:.6} {xr:.6} {top:.6} {x:.6} {top:.6} c {xl:.6} {top:.6} {left:.6} {yt:.6} {left:.6} {y:.6} c {left:.6} {yb:.6} {xl:.6} {bottom:.6} {x:.6} {bottom:.6} c {xr:.6} {bottom:.6} {right:.6} {yb:.6} {right:.6} {y:.6} c h S").unwrap();
        }
        Graphic::Text {
            at: [x, y],
            text,
            height,
            rotation,
        } => {
            let (sin, cos) = rotation.to_radians().sin_cos();
            let half = text.len() as f64 * height * 0.26;
            let (x, y) = (x - cos * half, y - sin * half);
            let escaped = text
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            writeln!(out,"BT /F1 {height:.6} Tf {cos:.6} {sin:.6} {:.6} {cos:.6} {x:.6} {y:.6} Tm ({escaped}) Tj ET",-sin).unwrap();
        }
    }
}
