use std::{fmt::Write as FmtWrite, io::Write};

use flate2::{Compression, write::ZlibEncoder};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    PDF_IMPORT_MAX_BYTES, PageEdit, Pdf, PdfBox, Source, display, page_id, parse::Value as Object,
    text,
};

pub const PDF_MAX_REDACTIONS: usize = 128;
pub const PDF_REDACTION_DEFAULT_DPI: u32 = 144;
const MAX_DPI: u32 = 240;
const MAX_PAGES: usize = 48;
const MAX_PAGE_PIXELS: u64 = 3_000_000;
const MAX_TOTAL_PIXELS: u64 = 24_000_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Redaction {
    pub(super) id: String,
    pub(super) page: usize,
    pub(super) bounds: PdfBox,
}

struct Layout<'a> {
    page: std::borrow::Cow<'a, super::pages::Page>,
    id: usize,
    position: usize,
    rotation: i32,
    matrix: [f64; 6],
    width: f64,
    height: f64,
    width_px: u32,
    height_px: u32,
    regions: Vec<(&'a Redaction, PdfBox)>,
    placed: Vec<&'a super::placed_text::Label>,
}

impl Layout<'_> {
    fn pixels(&self) -> u64 {
        u64::from(self.width_px) * u64::from(self.height_px)
    }

    fn validate(&self) -> Result<(), String> {
        if self.width_px == 0 || self.height_px == 0 || self.pixels() > MAX_PAGE_PIXELS {
            return Err(format!(
                "redaction page {} exceeds {MAX_PAGE_PIXELS} raster pixels",
                self.position
            ));
        }
        let stage = PdfBox::checked([0., 0., self.width, self.height])?;
        for (_, bounds) in &self.regions {
            bounds.verify_within(stage)?;
        }
        Ok(())
    }

    fn svg(&self, source: &Source) -> Result<String, String> {
        let view = text::complete_with_placed(&source.file, &self.page, &self.placed)?;
        view.svg(self.page.crop, self.matrix, self.width, self.height)
    }

    fn tree(&self, source: &Source) -> Result<usvg::Tree, String> {
        let svg = self.svg(source)?;
        let resolvers = usvg::Resolvers {
            image_href: usvg::ImageHrefResolver {
                resolve_data: Box::new(|mime, bytes, _, _| match mime {
                    "image/png" => Some(usvg::ImageKind::PNG(bytes)),
                    "image/jpeg" => Some(usvg::ImageKind::JPEG(bytes)),
                    _ => None,
                }),
                resolve_string: Box::new(|_, _, _| None),
            },
        };
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers)
            .map_err(|error| format!("could not interpret complete PDF page preview: {error}"))?;
        let expected = 96.0 / 72.0;
        let width = f64::from(tree.size().width());
        let height = f64::from(tree.size().height());
        if (width - self.width * expected).abs() > 0.002
            || (height - self.height * expected).abs() > 0.002
        {
            return Err("PDF redaction crop and renderer dimensions disagree".into());
        }
        Ok(tree)
    }

    fn render(&self, source: &Source) -> Result<Vec<u8>, String> {
        let tree = self.tree(source)?;
        let mut pixels = Pixmap::new(self.width_px, self.height_px)
            .ok_or("cannot allocate PDF redaction surface")?;
        let transform = Transform::from_scale(
            self.width_px as f32 / tree.size().width(),
            self.height_px as f32 / tree.size().height(),
        );
        resvg::render(&tree, transform, &mut pixels.as_mut());
        let sx = f64::from(self.width_px) / self.width;
        let sy = f64::from(self.height_px) / self.height;
        let width = self.width_px as usize;
        for (_, bounds) in &self.regions {
            let [x0, y0, x1, y1] = bounds.0;
            let x0 = (x0 * sx).floor().max(0.0) as usize;
            let y0 = (y0 * sy).floor().max(0.0) as usize;
            let x1 = (x1 * sx).ceil().min(f64::from(self.width_px)) as usize;
            let y1 = (y1 * sy).ceil().min(f64::from(self.height_px)) as usize;
            if x0 >= x1 || y0 >= y1 {
                return Err("PDF redaction covers no output pixels".into());
            }
            for y in y0..y1 {
                let start = 4 * (y * width + x0);
                let end = 4 * (y * width + x1);
                for pixel in pixels.data_mut()[start..end].chunks_exact_mut(4) {
                    pixel.copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
        let mut rgb = Vec::with_capacity(self.pixels() as usize * 3);
        for pixel in pixels.data().chunks_exact(4) {
            if pixel[3] != 255 {
                return Err("PDF redaction page render did not fill its crop".into());
            }
            rgb.extend_from_slice(&pixel[..3]);
        }
        Ok(rgb)
    }
}

fn layouts<'a>(pdf: &'a Pdf, source: &'a Source, dpi: u32) -> Result<Vec<Layout<'a>>, String> {
    if !(72..=MAX_DPI).contains(&dpi) {
        return Err(format!(
            "PDF redaction resolution must be 72 to {MAX_DPI} dpi"
        ));
    }
    if pdf.pages.len() > MAX_PAGES {
        return Err(format!(
            "PDF redaction supports at most {MAX_PAGES} pages per copy"
        ));
    }
    let scale = f64::from(dpi) / 72.0;
    let mut output = Vec::new();
    let mut pixels = 0;
    for (index, edit) in pdf.pages.iter().enumerate() {
        let layout = page_layout(pdf, source, edit, index + 1, scale)?;
        layout.validate()?;
        pixels += layout.pixels();
        if pixels > MAX_TOTAL_PIXELS {
            return Err(format!(
                "PDF redaction exceeds {MAX_TOTAL_PIXELS} total raster pixels"
            ));
        }
        output.push(layout);
    }
    Ok(output)
}

fn page_layout<'a>(
    pdf: &'a Pdf,
    source: &'a Source,
    edit: &PageEdit,
    position: usize,
    scale: f64,
) -> Result<Layout<'a>, String> {
    if pdf.redactions.iter().any(|item| item.page == edit.id) {
        pdf.check_shared_stream_redaction(source, edit.id)?;
    }
    let page = edit.artwork(source)?;
    let matrix = display(page.crop, edit.rotation);
    let rotated = page.crop.local().transformed(matrix);
    let (width, height) = (rotated.width(), rotated.height());
    Ok(Layout {
        page,
        id: edit.id,
        position,
        rotation: edit.rotation,
        matrix,
        width,
        height,
        width_px: (width * scale).ceil() as u32,
        height_px: (height * scale).ceil() as u32,
        placed: pdf.placed_on(edit.id),
        regions: pdf
            .redactions
            .iter()
            .filter(|item| item.page == edit.id)
            .map(|item| (item, item.bounds.transformed(matrix)))
            .collect(),
    })
}

pub(super) fn ocr_raster(
    pdf: &Pdf,
    source: &Source,
    page: &PageEdit,
    position: usize,
    dpi: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    if let Some(reason) = unsupported(pdf, source) {
        return Err(reason.into());
    }
    let layout = page_layout(pdf, source, page, position, f64::from(dpi) / 72.0)?;
    if layout.width_px == 0 || layout.height_px == 0 || layout.pixels() > 6_000_000 {
        return Err("PDF OCR page exceeds six million raster pixels".into());
    }
    let rgb = layout.render(source)?;
    let mut result = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut result, layout.width_px, layout.height_px);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok((layout.width_px, layout.height_px, result))
}

fn unsupported(pdf: &Pdf, source: &Source) -> Option<&'static str> {
    if !source.form.fields.is_empty() || !pdf.authored_fields.is_empty() {
        return Some(
            "PDFs with interactive form widgets are outside the complete redaction renderer",
        );
    }
    let mut stack = source
        .file
        .objects
        .values()
        .map(|object| &object.value)
        .collect::<Vec<_>>();
    while let Some(value) = stack.pop() {
        match value {
            Object::Dict(dict) => {
                if dict.contains_key(b"OC".as_slice())
                    || dict.contains_key(b"OCProperties".as_slice())
                {
                    return Some(
                        "PDF optional-content layers are outside the complete redaction renderer",
                    );
                }
                stack.extend(dict.values());
            }
            Object::Array(items) => stack.extend(items),
            Object::Name(name) if matches!(name.as_slice(), b"OCG" | b"OCMD") => {
                return Some(
                    "PDF optional-content layers are outside the complete redaction renderer",
                );
            }
            _ => {}
        }
    }
    None
}

pub(super) fn review(pdf: &Pdf, source: &Source, dpi: u32) -> Result<Value, String> {
    let pages = layouts(pdf, source, dpi)?;
    let document_error = unsupported(pdf, source);
    let mut ready = !pdf.redactions.is_empty() && document_error.is_none();
    let mut reports = Vec::new();
    for layout in &pages {
        let rejection = document_error
            .map(str::to_owned)
            .or_else(|| layout.tree(source).err());
        ready &= rejection.is_none();
        let redactions=layout.regions.iter().map(|(item,display_bounds)|
            json!({"id":item.id,"bounds":item.bounds,"display_bounds":display_bounds})).collect::<Vec<_>>();
        reports.push(json!({
            "page":page_id(layout.id),"position":layout.position,
            "source_rotation":layout.rotation,"output_rotation":0,
            "width_pt":layout.width,"height_pt":layout.height,"width_px":layout.width_px,"height_px":layout.height_px,
            "region_count":redactions.len(),"regions":redactions,"renderable":rejection.is_none(),
            "unsupported_content":rejection
        }));
    }
    Ok(json!({
        "ready":ready,"dpi":dpi,"copy":"image_only_pdf","source_preserved":true,
        "review_message":if pdf.redactions.is_empty(){Some("Save at least one redaction region")}else{document_error},
        "page_count":pages.len(),"affected_pages":pages.iter().filter(|page|!page.regions.is_empty()).count(),
        "region_count":pdf.redactions.len(),"pages_losing_text_search":pages.len(),
        "annotations_omitted":pdf.annotations.len(),"saved_locations_omitted":pdf.locations.len(),
        "rendering":"Visible Courier and Helvetica text uses complete bundled glyph outlines.",
        "pages":reports
    }))
}

pub(super) fn export(pdf: &Pdf, source: &Source, dpi: u32) -> Result<Vec<u8>, String> {
    if pdf.redactions.is_empty() {
        return Err("save at least one PDF redaction region before exporting".into());
    }
    if let Some(reason) = unsupported(pdf, source) {
        return Err(reason.into());
    }
    let pages = layouts(pdf, source, dpi)?;
    let mut file =
        crate::pdf_file::File::new(PDF_IMPORT_MAX_BYTES as u64, "flattened redacted PDF")
            .map_err(failure)?;
    let catalog = file.reserve();
    let root = file.reserve();
    let mut kids = String::new();
    for layout in &pages {
        let rgb = layout.render(source).map_err(|error| {
            format!(
                "cannot completely render PDF redaction page {}: {error}",
                layout.position
            )
        })?;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&rgb).map_err(failure)?;
        let encoded = encoder.finish().map_err(failure)?;
        let image = file.reserve();
        let contents = file.reserve();
        let page = file.reserve();
        let (w, h) = (layout.width, layout.height);
        let mut stream=format!(
            "<< /Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8 /Width {} /Height {} /Filter /FlateDecode /Length {} >>\nstream\n",
            layout.width_px,layout.height_px,encoded.len()
        ).into_bytes();
        stream.extend(encoded);
        stream.extend(b"\nendstream");
        file.raw_object(image, &stream).map_err(failure)?;
        file.stream(
            contents,
            format!("q {w} 0 0 {h} 0 0 cm /PageImage Do Q").as_bytes(),
        )
        .map_err(failure)?;
        file.object(page,format!(
            "<< /Type /Page /Parent {root} 0 R /MediaBox [0 0 {w} {h}] /Resources << /XObject << /PageImage {image} 0 R >> >> /Contents {contents} 0 R >>"
        )).map_err(failure)?;
        write!(kids, "{page} 0 R ").unwrap();
    }
    file.object(
        root,
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()),
    )
    .map_err(failure)?;
    file.object(catalog, format!("<< /Type /Catalog /Pages {root} 0 R >>"))
        .map_err(failure)?;
    file.finish(catalog).map_err(failure)
}

fn failure(error: std::io::Error) -> String {
    format!("could not write flattened redacted PDF: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, PdfInput};
    use serde_json::json;
    use std::sync::Arc;

    fn source(with_clip: bool) -> Vec<u8> {
        let mut file =
            crate::pdf_file::File::new(1_000_000, "original three-media fixture").unwrap();
        for _ in 0..10 {
            file.reserve();
        }
        file.object(1, "<< /Type /Catalog /Pages 2 0 R >>").unwrap();
        file.object(
            2,
            "<< /Type /Pages /Count 3 /Kids [4 0 R 6 0 R 8 0 R] /MediaBox [0 0 200 160] >>",
        )
        .unwrap();
        file.object(
            3,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
        )
        .unwrap();
        file.object(4,"<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>").unwrap();
        file.stream(
            5,
            b"BT /F1 16 Tf 42 121 Td (SAMPLE-517) Tj 0 -49 Td (Visible nearby) Tj ET",
        )
        .unwrap();
        file.object(
            6,
            "<< /Type /Page /Parent 2 0 R /CropBox [10 10 190 130] /Rotate 90 /Contents 7 0 R >>",
        )
        .unwrap();
        file.stream(
            7,
            if with_clip {
                b"q 0 0 100 100 re W n 0.8 0.1 0.3 rg 25 35 30 25 re f Q"
            } else {
                b"0.8 0.1 0.3 rg 25 35 30 25 re f 0.1 0.3 0.8 rg 80 80 30 25 re f"
            },
        )
        .unwrap();
        file.object(8,"<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Card 10 0 R >> >> /Contents 9 0 R >>").unwrap();
        file.stream(9, b"q 100 0 0 100 40 40 cm /Card Do Q")
            .unwrap();
        let mut raster=b"<< /Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8 /Width 2 /Height 2 /Length 12 >>\nstream\n".to_vec();
        raster.extend_from_slice(&[220, 40, 40, 50, 120, 220, 40, 180, 90, 245, 180, 40]);
        raster.extend_from_slice(b"\nendstream");
        file.raw_object(10, &raster).unwrap();
        file.finish(1).unwrap()
    }

    #[test]
    fn irreversible_pdf_export_overwrites_text_vector_and_image_pixels_in_fresh_streams() {
        let mut document = Document::from_pdf(PdfInput::read(source(false)).unwrap()).unwrap();
        let initial = document.export_pdf_document().unwrap();
        assert!(document.export_redacted_pdf(72).is_err());
        document.edit(&[
            json!({"op":"edit_pdf","edit":{"kind":"set_annotation","id":"test-note","page":"page-4","annotation":"note",
                "bounds":[160,25,178,43],"text":"Unpublished test note"}}),
            json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"text","page":"page-4","bounds":[35,24,145,50]}}),
            json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"vector","page":"page-6","bounds":[15,65,45,100]}}),
            json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"image","page":"page-8","bounds":[52,30,86,63]}}),
        ]).unwrap();
        let report = document.review_pdf_redaction(72).unwrap();
        assert_eq!(report["ready"], true, "{report}");
        assert_eq!(report["region_count"], 3);
        assert_eq!(report["affected_pages"], 3);
        assert_eq!(report["pages_losing_text_search"], 3);
        assert_eq!(report["annotations_omitted"], 1);
        assert_eq!(report["pages"][1]["source_rotation"], 90);
        assert_eq!(report["pages"][1]["output_rotation"], 0);
        assert_eq!(report["pages"][1]["width_px"], 120);
        assert_eq!(report["pages"][1]["height_px"], 180);
        assert_eq!(
            report["pages"][1]["regions"][0]["display_bounds"],
            json!([20., 15., 55., 45.])
        );
        assert_eq!(
            document.search_pdf("SAMPLE-517", None).unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let copy = document.export_redacted_pdf(72).unwrap();
        assert_eq!(copy, document.export_redacted_pdf(72).unwrap());
        let cleared = Document::from_pdf(PdfInput::read(copy.clone()).unwrap()).unwrap();
        assert!(
            cleared.search_pdf("SAMPLE-517", None).unwrap()["hits"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            cleared.search_pdf("Visible nearby", None).unwrap()["hits"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            copy.windows(b"Unpublished test note".len())
                .all(|part| part != b"Unpublished test note")
        );
        assert!(
            copy.windows(b"/Annots".len())
                .all(|part| part != b"/Annots")
        );
        assert!(copy.windows(b"/Font".len()).all(|part| part != b"/Font"));
        assert!(
            copy.windows(b"/Metadata".len())
                .all(|part| part != b"/Metadata")
        );
        let exported = super::super::parse::File::read(Arc::from(copy)).unwrap();
        let imported = super::super::pages::collect(&exported).unwrap();

        let (pdf, original) = document.pdf_work().unwrap();
        let mut baseline = pdf.clone();
        baseline.redactions.clear();
        let plans = layouts(&baseline, original, 72).unwrap();
        let targets = layouts(pdf, original, 72).unwrap();
        for ((actual, plan), target) in imported.iter().zip(plans).zip(targets) {
            assert_eq!(actual.rotation, 0);
            let resources = actual.resources.dict().unwrap();
            let image = super::super::parse::get(resources, b"XObject")
                .unwrap()
                .dict()
                .unwrap()
                .get(b"PageImage".as_slice())
                .unwrap()
                .reference()
                .unwrap();
            let before = plan.render(original).unwrap();
            let after = exported.stream(image, before.len()).unwrap();
            let width = f64::from(plan.width_px);
            let [x0, y0, x1, y1] = target.regions[0].1.0;
            let mut changed = 0;
            for (i, (old, new)) in before
                .chunks_exact(3)
                .zip(after.chunks_exact(3))
                .enumerate()
            {
                let x = (i as f64 % width).floor();
                let y = (i as f64 / width).floor();
                if x >= x0.floor() && x < x1.ceil() && y >= y0.floor() && y < y1.ceil() {
                    assert_eq!(new, [0, 0, 0]);
                    changed += usize::from(old != new);
                } else {
                    assert_eq!(old, new);
                }
            }
            assert!(changed > 30);
        }
        assert_eq!(original.file.bytes.as_ref(), source(false));
        let unchanged =
            Document::from_pdf(PdfInput::read(original.file.bytes.to_vec()).unwrap()).unwrap();
        assert_eq!(unchanged.export_pdf_document().unwrap(), initial);
    }

    #[test]
    fn partial_pdf_rendering_rejects_redaction_without_exporting() {
        let mut document = Document::from_pdf(PdfInput::read(source(true)).unwrap()).unwrap();
        document
            .edit(&[
                json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"sample",
            "page":"page-4","bounds":[35,24,145,50]}}),
            ])
            .unwrap();
        let report = document.review_pdf_redaction(72).unwrap();
        assert_eq!(report["ready"], false);
        assert_eq!(report["pages"][1]["renderable"], false);
        assert!(
            document
                .export_redacted_pdf(72)
                .unwrap_err()
                .contains("page 2")
        );
    }
}
