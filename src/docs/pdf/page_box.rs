use super::{Pdf, PdfBox, Source};

impl PdfBox {
    pub(super) fn check_in_media(self, media: Self) -> Result<(), String> {
        Self::checked(self.0)?;
        let [x0, y0, x1, y1] = self.0;
        let [left, bottom, right, top] = media.0;
        if !(left <= x0 && bottom <= y0 && x1 <= right && y1 <= top) {
            return Err("PDF CropBox must stay inside the page MediaBox".into());
        }
        Ok(())
    }

    /// Converts a point in this crop into its coordinates in a different crop.
    pub(super) fn crop_offset(self, target: Self) -> [f64; 2] {
        [self.0[0] - target.0[0], target.0[3] - self.0[3]]
    }

    pub(super) fn translate_crop_bounds(self, bounds: Self, target: Self) -> Self {
        let [dx, dy] = self.crop_offset(target);
        let [x0, y0, x1, y1] = bounds.0;
        Self([x0 + dx, y0 + dy, x1 + dx, y1 + dy])
    }

    pub(super) fn display_in(self, target: Self, rotation: i32) -> [f64; 6] {
        let [dx, dy] = self.crop_offset(target);
        let [a, b, c, d, e, f] = super::display(target, rotation);
        [a, b, c, d, a * dx + c * dy + e, b * dx + d * dy + f]
    }
}

impl Pdf {
    pub(super) fn crop_geometry(
        &self,
        source: &Source,
        id: usize,
    ) -> Result<(PdfBox, PdfBox), String> {
        let edit = self
            .pages
            .iter()
            .find(|edit| edit.id == id)
            .ok_or_else(|| format!("unknown PDF page {}", super::page_id(id)))?;
        let original = edit.source_artwork(source)?.crop;
        Ok((original, edit.crop.unwrap_or(original)))
    }

    pub(super) fn set_page_crop(
        &mut self,
        source: &Source,
        page: &str,
        requested: Option<[f64; 4]>,
    ) -> Result<(), String> {
        let index = self.position(page)?;
        let id = self.pages[index].id;
        let original = self.pages[index].source_artwork(source)?;
        let crop = requested
            .map(PdfBox::checked)
            .transpose()?
            .unwrap_or(original.crop);
        if crop != self.pages[index].crop.unwrap_or(original.crop) {
            if self.redactions.iter().any(|item| item.page == id) {
                return Err(
                    "Remove pending PDF redactions from this page before changing its crop".into(),
                );
            }
            if self.ocr.contains_key(&id) {
                return Err("PDF pages with saved recognition cannot change crop".into());
            }
            self.check_page_crop(source, id, crop)?;
        }
        self.pages[index].crop = (crop != original.crop).then_some(crop);
        Ok(())
    }

    pub(super) fn check_page_crop(
        &self,
        source: &Source,
        id: usize,
        crop: PdfBox,
    ) -> Result<(), String> {
        let original = self.original_page(source, id)?;
        crop.check_in_media(original.media)?;
        self.check_placed_text_crop(id, crop)?;
        let fits = |bounds| {
            original
                .crop
                .translate_crop_bounds(bounds, crop)
                .verify_within(crop)
                .is_ok()
        };
        if self
            .annotations
            .iter()
            .any(|item| item.page == id && !fits(item.bounds))
        {
            return Err(
                "PDF crop would clip an annotation. Keep its full bounds inside the page.".into(),
            );
        }
        if self
            .locations
            .iter()
            .any(|item| item.page == id && !fits(item.bounds))
        {
            return Err("PDF crop would clip a saved search location. Keep its full bounds inside the page.".into());
        }
        if source.form.widgets_on(id).any(|bounds| !fits(bounds))
            || self
                .authored_fields
                .iter()
                .filter(|field| field.page == id)
                .any(|field| {
                    crop.source_bounds(field.bounds)
                        .verify_within(crop)
                        .is_err()
                })
        {
            return Err("PDF crop would clip an interactive form widget".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use std::sync::Arc;

    use super::super::{PdfEdit, PdfInput, pages, parse};
    use crate::Document;

    fn fixture() -> Vec<u8> {
        let mut file = crate::pdf_file::File::new(65_536, "original crop edit fixture").unwrap();
        for _ in 0..8 {
            file.reserve();
        }
        file.object(1, "<< /Type /Catalog /Pages 2 0 R >>").unwrap();
        file.object(2, "<< /Type /Pages /Count 2 /Kids [4 0 R 6 0 R] /MediaBox [10 20 250 180] /Resources << /Font << /F1 3 0 R >> >> >>").unwrap();
        file.object(3, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
            .unwrap();
        file.object(4, "<< /Type /Page /Parent 2 0 R /CropBox [20 30 230 170] /Rotate 90 /Contents 5 0 R /Annots [8 0 R] >>").unwrap();
        file.stream(5, b"0 .3 .5 rg 35 85 45 20 re f\nBT /F1 12 Tf 1 0 0 1 40 120 Tm (VISIBLE TAG) Tj 1 0 0 1 200 132 Tm (OUT) Tj 1 0 0 1 235 100 Tm (Z) Tj ET").unwrap();
        file.object(6, "<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>")
            .unwrap();
        file.stream(7, b"0 .4 .4 rg 45 95 55 30 re f\n").unwrap();
        file.object(8, "<< /Type /Annot /Subtype /Highlight /Rect [75 80 100 96] /NM (marker) /T (Crop author) /Contents (Review mark) /QuadPoints [75 96 100 96 75 80 100 80] >>").unwrap();
        file.finish(1).unwrap()
    }

    fn crop(page: &str, bounds: [f64; 4]) -> PdfEdit {
        PdfEdit::SetPageCrop {
            page: page.into(),
            bounds,
        }
    }

    #[test]
    fn crop_keeps_source_streams_and_rebases_search_and_annotation_display() {
        let bytes = fixture();
        let original = parse::File::read(Arc::from(bytes.clone())).unwrap();
        let mut doc = Document::from_pdf(PdfInput::read(bytes).unwrap()).unwrap();
        assert_eq!(
            doc.search_pdf("OUT", Some("page-4")).unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(
            doc.search_pdf("Z", Some("page-4")).unwrap()["hits"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        doc.edit_pdf(crop("page-4", [10., 20., 250., 180.]))
            .unwrap();
        assert_eq!(
            doc.search_pdf("Z", Some("page-4")).unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let bounds = [30., 50., 160., 150.];
        doc.edit_pdf(crop("page-4", bounds)).unwrap();
        let view = doc.read_pdf(Some("page-4")).unwrap();
        let page = &view["selected"];
        assert_eq!(page["source_crop_box"], json!([20., 30., 230., 170.]));
        assert_eq!(page["crop_box"], json!(bounds));
        assert_eq!(
            [
                page["width"].as_f64().unwrap(),
                page["height"].as_f64().unwrap()
            ],
            [100., 130.]
        );
        assert_eq!(page["annotations"][0]["author"], "Crop author");
        assert_eq!(
            page["annotations"][0]["bounds"],
            json!([45., 54., 70., 70.])
        );
        assert_eq!(
            page["annotations"][0]["display_bounds"],
            json!([30., 45., 46., 70.])
        );
        assert_eq!(
            page["annotations"][0]["quad_points"][0],
            json!([45., 54., 70., 54., 45., 70., 70., 70.])
        );
        assert!(
            doc.search_pdf("OUT", Some("page-4")).unwrap()["hits"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            doc.search_pdf("VISIBLE TAG", Some("page-4")).unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let bytes = doc.export_pdf_document().unwrap();
        let written = parse::File::read(Arc::from(bytes.clone())).unwrap();
        assert_eq!(
            pages::rect(
                &written,
                parse::get(written.dict(4).unwrap(), b"CropBox").unwrap()
            )
            .unwrap()
            .0,
            bounds
        );
        let a = original.object(5).unwrap().stream.clone().unwrap();
        let b = written.object(5).unwrap().stream.clone().unwrap();
        assert_eq!(original.bytes[a], written.bytes[b]);
        let reopened = Document::from_pdf(PdfInput::read(bytes).unwrap()).unwrap();
        let page = reopened.read_pdf(Some("page-4")).unwrap();
        assert_eq!(
            page["selected"]["annotations"][0]["quad_points"][0],
            json!([45., 54., 70., 54., 45., 70., 70., 70.])
        );
        doc.edit_pdf(PdfEdit::ResetPageCrop {
            page: "page-4".into(),
        })
        .unwrap();
        assert_eq!(
            doc.read_pdf(Some("page-4")).unwrap()["selected"]["crop_box"],
            json!([20., 30., 230., 170.])
        );
        assert_eq!(
            doc.search_pdf("OUT", Some("page-4")).unwrap()["hits"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn crop_guards_review_geometry_and_duplicates_have_independent_overrides() {
        let mut doc = Document::from_pdf(PdfInput::read(fixture()).unwrap()).unwrap();
        let bounds = [30., 50., 160., 150.];
        assert!(
            doc.edit_pdf(crop("page-4", [60., 50., 95., 150.]))
                .unwrap_err()
                .contains("annotation")
        );
        assert!(
            doc.edit_pdf(crop("page-4", [0., 0., 95., 150.]))
                .unwrap_err()
                .contains("MediaBox")
        );
        doc.edit_pdf(PdfEdit::SaveLocation {
            id: "outer".into(),
            query: "OUT".into(),
            page: Some("page-4".into()),
            hit: 1,
        })
        .unwrap();
        assert!(
            doc.edit_pdf(crop("page-4", bounds))
                .unwrap_err()
                .contains("location")
        );
        doc.edit_pdf(PdfEdit::RemoveLocation { id: "outer".into() })
            .unwrap();
        doc.edit_pdf(crop("page-4", bounds)).unwrap();
        doc.edit_pdf(PdfEdit::SetRedaction {
            id: "mark".into(),
            page: "page-4".into(),
            bounds: [5., 60., 12., 70.],
        })
        .unwrap();
        assert!(
            doc.edit_pdf(PdfEdit::ResetPageCrop {
                page: "page-4".into()
            })
            .unwrap_err()
            .contains("redactions")
        );
        doc.edit_pdf(PdfEdit::RemoveRedaction { id: "mark".into() })
            .unwrap();
        doc.edit_pdf(crop("page-6", bounds)).unwrap();
        doc.edit_pdf(PdfEdit::DuplicatePage {
            page: "page-6".into(),
            at: 3,
        })
        .unwrap();
        let pages = doc.read_pdf(None).unwrap();
        let duplicate = pages["pages"][2]["id"].as_str().unwrap();
        assert_eq!(pages["pages"][2]["crop_box"], json!(bounds));
        doc.edit_pdf(PdfEdit::ResetPageCrop {
            page: duplicate.into(),
        })
        .unwrap();
        let pages = doc.read_pdf(None).unwrap();
        assert_eq!(pages["pages"][1]["crop_box"], json!(bounds));
        assert_eq!(pages["pages"][2]["crop_box"], json!([10., 20., 250., 180.]));
    }
}
