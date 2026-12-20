//! A physical-size paper review of the original stencil.
use std::fmt::Write;

use serde_json::{Value, json};

use super::{MAX_SHEET_MM, Stencil, write_stencil_paths};
use crate::Document;

const INSET_MM: f64 = 12.0;
const MARK_OFFSET_MM: f64 = INSET_MM / 2.0;

struct Registration<'a> {
    stencil: &'a Stencil,
    size: [f64; 2],
    marks: [[f64; 2]; 3],
}

impl<'a> Registration<'a> {
    fn new(stencil: &'a Stencil) -> Result<Self, String> {
        if stencil.shapes.is_empty() {
            return Err("A registration sheet needs saved stencil outlines".into());
        }
        let size = [
            stencil.width + 2.0 * INSET_MM,
            stencil.height + 2.0 * INSET_MM,
        ];
        let [width, height] = size;
        if width > MAX_SHEET_MM || height > MAX_SHEET_MM {
            return Err(
                "The original plus the 12 mm registration inset would exceed a 10000 mm side"
                    .into(),
            );
        }
        let p = MARK_OFFSET_MM;
        Ok(Self {
            stencil,
            size,
            marks: [[p, p], [width - p, p], [p, height - p]],
        })
    }

    fn summary(&self) -> Value {
        json!({
            "purpose":"manual_alignment",
            "unit":"mm",
            "paper_size_mm":self.size,
            "source_size_mm":[self.stencil.width,self.stencil.height],
            "source_origin_mm":[INSET_MM,INSET_MM],
            "registration_marks_mm":self.marks,
            "contour_count":self.stencil.shapes.iter().map(|shape|shape.contours.len()).sum::<usize>(),
            "print_scale_percent":100,
        })
    }

    fn svg(&self) -> String {
        let [width, height] = self.size;
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-labelledby=\"registration-title\">\n\
             <title id=\"registration-title\">Manual stencil alignment sheet</title>\n\
             <desc>Print at actual size (100%). Original stencil outlines and manual registration marks.</desc>\n\
             <rect width=\"{width}\" height=\"{height}\" fill=\"white\"/>\n\
             <g id=\"original-outlines\" transform=\"translate({INSET_MM} {INSET_MM})\" fill=\"none\" stroke=\"#222\" stroke-width=\"0.2\" stroke-linejoin=\"round\">\n"
        );
        write_stencil_paths(self.stencil, &mut svg);
        svg.push_str("</g>\n<g id=\"manual-registration-marks\" fill=\"none\" stroke=\"#111\" stroke-width=\"0.25\">\n");
        for (index, [x, y]) in self.marks.into_iter().enumerate() {
            writeln!(svg,
                "<g id=\"mark-{}\" transform=\"translate({x} {y})\"><circle r=\"1.45\"/><path d=\"M -2.7 0 H 2.7 M 0 -2.7 V 2.7\"/></g>",
                index + 1).expect("writes to String cannot fail");
        }
        writeln!(
            svg,
            "</g>\n<g fill=\"#111\" font-family=\"sans-serif\" font-size=\"2\">\n<text x=\"12\" y=\"{}\">MANUAL</text>\n<text x=\"12\" y=\"{}\">100%</text>\n</g>\n</svg>",
            height - 6.0, height - 3.2
        ).expect("writes to String cannot fail");
        svg
    }
}

impl Document {
    /// Inspects one manual registration sheet made from saved original outlines.
    pub fn inspect_stencil_registration(&self) -> Result<Value, String> {
        Registration::new(self.stencil.as_deref().ok_or("Document has no stencil")?)
            .map(|sheet| sheet.summary())
    }

    /// Generates a standalone physical-size SVG for manual alignment.
    pub fn export_stencil_registration(&self) -> Result<String, String> {
        Registration::new(self.stencil.as_deref().ok_or("Document has no stencil")?)
            .map(|sheet| sheet.svg())
    }
}
