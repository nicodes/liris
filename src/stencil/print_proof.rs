//! Physical-size, source-only print-and-cut proofs.
use std::collections::BTreeMap;
use std::fmt::Write;

use kurbo::{Rect, Shape};
use resvg::{
    tiny_skia::{Color, Pixmap, Transform},
    usvg,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Stencil, decode_path, production::print_bleed};
use crate::{Document, FillRule, png_render::encode_png_with_density};

const MARGIN_MM: f64 = 4.0;
const MARK_OFFSET_MM: f64 = 7.0;
const MARK_RADIUS_MM: f64 = 2.825;
const MAX_PRINT_PIXELS: u64 = 9_000_000;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Paper {
    Letter,
    A4,
}

impl Paper {
    fn dimensions(self) -> (&'static str, [f64; 2]) {
        match self {
            Self::Letter => ("letter", [215.9, 279.4]),
            Self::A4 => ("a4", [210.0, 297.0]),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PieceColor {
    piece: String,
    color: String,
}

/// Options for a colored, physical-size proof of saved stencil artwork.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StencilPrintProofSpec {
    paper: Paper,
    dpi: u32,
    #[serde(default)]
    origin_mm: Option<[f64; 2]>,
    #[serde(default)]
    bleed_mm: f64,
    #[serde(default)]
    marks: bool,
    #[serde(default = "default_color")]
    default_color: String,
    #[serde(default)]
    colors: Vec<PieceColor>,
}

fn default_color() -> String {
    "#222222".into()
}

fn check_color(value: &str) -> Result<(), String> {
    if value
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        Ok(())
    } else {
        Err("Fill colors must be opaque #RRGGBB values".into())
    }
}

fn contains(outer: Rect, inner: Rect) -> bool {
    outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && outer.x1 >= inner.x1 && outer.y1 >= inner.y1
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0
}

fn translated(bounds: Rect, [x, y]: [f64; 2]) -> Rect {
    Rect::new(bounds.x0 + x, bounds.y0 + y, bounds.x1 + x, bounds.y1 + y)
}

struct Proof {
    info: Value,
    pixels: [u32; 2],
    ppm: u32,
    svg: String,
}

impl Proof {
    fn new(stencil: &Stencil, spec: &StencilPrintProofSpec) -> Result<Self, String> {
        if stencil.shapes.is_empty() {
            return Err("A print proof needs saved stencil artwork".into());
        }
        if !(50..=300).contains(&spec.dpi) || !(0.0..=5.0).contains(&spec.bleed_mm) {
            return Err("Use 50–300 integer DPI and 0–5 mm bleed".into());
        }
        check_color(&spec.default_color)?;
        if spec.colors.len() > stencil.shapes.len() {
            return Err("Too many stencil piece colors".into());
        }
        let mut colors = BTreeMap::new();
        for entry in &spec.colors {
            check_color(&entry.color)?;
            let id = entry.piece.as_str();
            if !stencil.shapes.iter().any(|shape| shape.piece_id() == id) {
                return Err(format!("Unknown stencil piece {id:?}"));
            }
            if colors.insert(id, entry.color.as_str()).is_some() {
                return Err(format!("Duplicate color for stencil piece {id:?}"));
            }
        }
        let (paper, [width, height]) = spec.paper.dimensions();
        let ppm = (f64::from(spec.dpi) / 0.0254).round() as u32;
        let px_per_mm = f64::from(spec.dpi) / 25.4;
        let [pixel_width, pixel_height] = [width, height].map(|mm| (mm * px_per_mm).round() as u32);
        if u64::from(pixel_width) * u64::from(pixel_height) > MAX_PRINT_PIXELS {
            return Err("Print proof exceeds the raster pixel budget".into());
        }
        let [w, h] = [stencil.width, stencil.height];
        let origin = spec
            .origin_mm
            .unwrap_or([(width - w) / 2.0, (height - h) / 2.0]);
        let [x, y] = origin;
        let printable = Rect::new(MARGIN_MM, MARGIN_MM, width - MARGIN_MM, height - MARGIN_MM);
        let artwork_page = Rect::new(x, y, x + w, y + h);
        if !origin.iter().all(|value| value.is_finite()) || !contains(printable, artwork_page) {
            return Err(
                "The source sheet does not fit within the 4 mm page margin at this origin".into(),
            );
        }
        let marks = if spec.marks {
            let m = MARK_OFFSET_MM;
            vec![[x - m, y - m], [x + w + m, y - m], [x - m, y + h + m]]
        } else {
            Vec::new()
        };
        let mark_boxes: Vec<_> = marks
            .iter()
            .map(|&[mx, my]| {
                let r = MARK_RADIUS_MM;
                Rect::new(mx - r, my - r, mx + r, my + r)
            })
            .collect();
        if mark_boxes.iter().any(|&mark| !contains(printable, mark)) {
            return Err("Manual marks do not fit within the 4 mm page margin".into());
        }
        let check_bounds = |bounds| {
            let placed = translated(bounds, origin);
            if !contains(printable, placed) {
                Err("Artwork or bleed crosses the 4 mm page margin")
            } else if mark_boxes.iter().any(|&mark| intersects(placed, mark)) {
                Err("Artwork or bleed may overlap a manual alignment mark")
            } else {
                Ok(())
            }
        };
        let bleed = if spec.bleed_mm > 0.0 {
            print_bleed(stencil, spec.bleed_mm)?
        } else {
            Vec::new()
        };
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\"><g transform=\"translate({x} {y})\">",
        );
        let mut ink = None::<Rect>;
        let mut items = Vec::with_capacity(stencil.shapes.len());
        let mut originals = String::new();
        for (index, shape) in stencil.shapes.iter().enumerate() {
            let id = shape.piece_id();
            let fill = colors.get(id).copied().unwrap_or(&spec.default_color);
            let rule = match shape.rule {
                FillRule::Evenodd => "evenodd",
                FillRule::Nonzero => "nonzero",
            };
            write!(originals, "<path fill=\"{fill}\" fill-rule=\"{rule}\" d=\"").unwrap();
            let mut piece_bounds = None::<Rect>;
            for contour in &shape.contours {
                let bounds = decode_path(&contour.path)?.bounding_box();
                check_bounds(bounds)?;
                piece_bounds = Some(piece_bounds.map_or(bounds, |old| old.union(bounds)));
                write!(originals, "{} ", contour.path.as_str()).unwrap();
            }
            originals.push_str("\"/>");
            if let Some(path) = bleed.get(index).filter(|path| !path.elements().is_empty()) {
                let bounds = path.bounding_box();
                check_bounds(bounds)?;
                piece_bounds = Some(piece_bounds.map_or(bounds, |old| old.union(bounds)));
                write!(svg, "<path fill=\"{fill}\" d=\"{}\"/>", path.to_svg()).unwrap();
            }
            if let Some(bounds) = piece_bounds {
                ink = Some(ink.map_or(bounds, |old| old.union(bounds)));
            }
            items.push(json!({"piece":id, "fill":fill, "paint_bounds_mm":piece_bounds.map(|bounds| box_array(translated(bounds, origin)))}));
        }
        svg.push_str(&originals);
        svg.push_str("</g><g fill=\"none\" stroke=\"#111111\" stroke-width=\"0.25\">");
        for &[mx, my] in &marks {
            write!(svg, "<g transform=\"translate({mx} {my})\"><circle r=\"1.45\"/><path d=\"M -2.7 0 H 2.7 M 0 -2.7 V 2.7\"/></g>").unwrap();
        }
        svg.push_str("</g></svg>");
        Ok(Self {
            info: json!({
                "paper":paper, "paper_size_mm":[width, height], "dpi":spec.dpi,
                "pixel_size":[pixel_width,pixel_height], "pixels_per_meter":ppm,
                "encoded_size_mm":[f64::from(pixel_width)*1000.0/f64::from(ppm), f64::from(pixel_height)*1000.0/f64::from(ppm)],
                "source_size_mm":[w,h], "origin_mm":origin, "margin_mm":MARGIN_MM, "bleed_mm":spec.bleed_mm,
                "artwork_bounds_mm":ink.map(|bounds| box_array(translated(bounds, origin))),
                "registration_marks_mm":marks, "pieces":items, "print_scale_percent":100,
                "purpose":"source_print_proof", "origin_reference":"top_left", "coordinate_unit":"mm",
            }),
            pixels: [pixel_width, pixel_height],
            ppm,
            svg,
        })
    }

    fn png(&self, dpi: u32) -> Result<Vec<u8>, String> {
        let tree = usvg::Tree::from_str(
            &self.svg,
            &usvg::Options::default(),
            &usvg::Resolvers::default(),
        )
        .map_err(|error| format!("Cannot interpret print proof: {error}"))?;
        let [width, height] = self.pixels;
        let mut pixmap = Pixmap::new(width, height).ok_or("Cannot allocate print proof raster")?;
        pixmap.fill(Color::WHITE);
        let scale = dpi as f32 / 25.4;
        resvg::render(
            &tree,
            Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        encode_png_with_density(
            width,
            height,
            pixmap.take(),
            Some(png::PixelDimensions {
                xppu: self.ppm,
                yppu: self.ppm,
                unit: png::Unit::Meter,
            }),
        )
    }
}

fn box_array(bounds: Rect) -> [f64; 4] {
    [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
}

impl Document {
    /// Inspects paper placement and the painted source without changing the stencil.
    pub fn inspect_stencil_print_proof(
        &self,
        spec: &StencilPrintProofSpec,
    ) -> Result<Value, String> {
        Ok(Proof::new(
            self.stencil.as_deref().ok_or("Document has no stencil")?,
            spec,
        )?
        .info)
    }

    /// Renders the inspected placement as a white, density-tagged PNG.
    pub fn export_stencil_print_proof(
        &self,
        spec: &StencilPrintProofSpec,
    ) -> Result<(Value, Vec<u8>), String> {
        let proof = Proof::new(
            self.stencil.as_deref().ok_or("Document has no stencil")?,
            spec,
        )?;
        let bytes = proof.png(spec.dpi)?;
        Ok((proof.info, bytes))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const CARD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="90mm" height="60mm" viewBox="0 0 90 60">
    <path fill-rule="evenodd" d="M10 10 H40 V45 H10 Z M19 20 H30 V35 H19 Z"/>
    <path d="M43 10 H66 V45 H43 Z"/>
    </svg>"#;

    fn fixture() -> Document {
        let mut doc = Document::new(64, 64).unwrap();
        doc.import_stencil(CARD, false).unwrap();
        doc
    }

    #[test]
    fn density_origin_gaps_and_holes_are_physical() {
        let doc = fixture();
        let stencil = doc.read_stencil().unwrap();
        let spec = |bleed_mm, paper| {
            serde_json::from_value::<StencilPrintProofSpec>(json!({
            "paper":paper,"dpi":100,"origin_mm":[20,20],"marks":true,"bleed_mm":bleed_mm,
            "default_color":"#984621","colors":[{"piece":stencil["shapes"][1]["piece"],"color":"#1243ac"}]
        })).unwrap()
        };
        let (plan, plain) = doc
            .export_stencil_print_proof(&spec(0.0, "letter"))
            .unwrap();
        let (with_bleed, expanded) = doc
            .export_stencil_print_proof(&spec(1.4, "letter"))
            .unwrap();
        assert_eq!(plan["pixel_size"], json!([850, 1100]));
        assert_eq!(
            plan["registration_marks_mm"],
            json!([[13.0, 13.0], [117.0, 13.0], [13.0, 87.0]])
        );
        assert_eq!(
            with_bleed["artwork_bounds_mm"][0].as_f64().unwrap().round(),
            29.0
        );
        assert_eq!(
            doc.inspect_stencil_print_proof(&spec(0.0, "a4")).unwrap()["pixel_size"],
            json!([827, 1169])
        );
        let decode = |bytes: &[u8]| {
            let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
            assert_eq!(reader.info().pixel_dims.unwrap().xppu, 3937);
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            reader.next_frame(&mut pixels).unwrap();
            move |x: f64, y: f64| {
                let pixel = |mm: f64| (mm * 100.0 / 25.4).floor() as usize;
                let offset = 4 * (pixel(y) * 850 + pixel(x));
                <[u8; 4]>::try_from(&pixels[offset..offset + 4]).unwrap()
            }
        };
        let plain = decode(&plain);
        let expanded = decode(&expanded);
        assert_eq!(plain(29.3, 45.0), [255, 255, 255, 255]);
        assert_eq!(expanded(29.3, 45.0), [152, 70, 33, 255]);
        for pixel in [&plain as &dyn Fn(f64, f64) -> [u8; 4], &expanded] {
            assert_eq!(pixel(45.0, 47.0), [255, 255, 255, 255]);
            assert_eq!(pixel(70.0, 47.0), [18, 67, 172, 255]);
            assert_eq!(pixel(2.0, 2.0), [255, 255, 255, 255]);
            assert!(pixel(13.0, 13.0)[0] < 255);
        }
        assert_eq!(doc.read_stencil().unwrap(), stencil);
    }

    #[test]
    fn rejects_bad_origin_outside_bleed_margin_and_bad_piece_keys() {
        let doc = fixture();
        for extra in [
            json!({"origin_mm":[3,20]}),
            json!({"origin_mm":[12,20],"marks":true}),
            json!({"colors":[{"piece":"bad","color":"#112233"}]}),
            json!({"default_color":"url(external)"}),
            json!({"dpi":301}),
            json!({"bleed_mm":5.1}),
        ] {
            let mut spec = json!({"paper":"letter","dpi":50});
            spec.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert!(
                doc.inspect_stencil_print_proof(&serde_json::from_value(spec).unwrap())
                    .is_err()
            );
        }
        let clipped_svg = CARD.replace("M10 10 H40 V45 H10", "M0 10 H40 V45 H0");
        let mut clipped = Document::new(64, 64).unwrap();
        clipped.import_stencil(&clipped_svg, false).unwrap();
        let spec = serde_json::from_value(json!({
            "paper":"letter","dpi":50,"origin_mm":[4,20],"bleed_mm":1.4,
        }))
        .unwrap();
        assert!(
            clipped
                .inspect_stencil_print_proof(&spec)
                .unwrap_err()
                .contains("margin")
        );
    }
}
