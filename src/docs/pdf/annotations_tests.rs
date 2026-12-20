use super::*;

pub(super) fn fixture(reply_parent: usize) -> Vec<u8> {
    let mut file = crate::pdf_file::File::new(65_536, "PDF annotation fidelity fixture").unwrap();
    for _ in 0..10 {
        file.reserve();
    }
    file.object(1, "<< /Type /Catalog /Pages 2 0 R >>").unwrap();
    file.object(
        2,
        "<< /Type /Pages /Count 2 /Kids [4 0 R 7 0 R] /MediaBox [0 0 240 160] >>",
    )
    .unwrap();
    file.object(3, "null").unwrap();
    file.object(4, "<< /Type /Page /Parent 2 0 R /CropBox [12 20 220 150] /Rotate 90 /Contents 5 0 R /Annots [10 0 R 8 0 R 9 0 R] >>").unwrap();
    file.stream(5, b"q 0.6 0.82 0.95 rg 19 30 55 52 re f Q\n")
        .unwrap();
    file.object(6, "null").unwrap();
    file.object(7, "<< /Type /Page /Parent 2 0 R >>").unwrap();
    file.object(8, "<< /Type /Annot /Subtype /Text /NM (parent) /T (Rae) /Contents (Review) /Rect [102 53 121 72] >>").unwrap();
    file.object(9, "<< /Type /Annot /Subtype /Highlight /NM (marker) /T (Morgan) /Contents (Two separate regions) /Rect [25 93 129 131] /QuadPoints [25 131 71 131 25 115 71 115 92 109 129 109 92 93 129 93] >>").unwrap();
    // Keep the reply before its parent in the page annotation array.
    file.object(10, format!("<< /Type /Annot /Subtype /Text /NM (reply) /T (Ari) /Contents (Follow up) /Rect [102 53 121 72] /IRT {reply_parent} 0 R /RT /R >>")).unwrap();
    file.finish(1).unwrap()
}

fn annotation<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["selected"]["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap()
}

fn set(id: &str, kind: PdfKind, bounds: [f64; 4], text: &str) -> PdfEdit {
    PdfEdit::SetAnnotation {
        id: id.into(),
        page: "page-4".into(),
        annotation: kind,
        bounds,
        text: text.into(),
    }
}

#[test]
fn pdf_retains_imported_authors_quads_and_forward_reply_across_edit_and_exchange() {
    let document = PdfInput::read(fixture(8))
        .and_then(crate::Document::from_pdf)
        .unwrap();
    let mut document = document;
    let report = document.read_pdf(Some("page-4")).unwrap();
    let marker = annotation(&report, "marker");
    assert_eq!(marker["author"], "Morgan");
    assert_eq!(
        marker["quad_points"][0],
        json!([13.0, 19.0, 59.0, 19.0, 13.0, 35.0, 59.0, 35.0])
    );
    assert_eq!(marker["display_quads"][0][0], json!([111.0, 13.0]));
    assert_eq!(annotation(&report, "reply")["author"], "Ari");
    assert_eq!(annotation(&report, "reply")["reply_to"], "parent");
    assert_eq!(annotation(&report, "parent")["has_replies"], true);
    let before = document.export_pdf_document().unwrap();
    let exported = parse::File::read(Arc::from(before)).unwrap();
    let annots = parse::get(exported.dict(4).unwrap(), b"Annots")
        .unwrap()
        .array()
        .unwrap();
    let reply = exported.resolve(&annots[0]).unwrap().dict().unwrap();
    let parent = parse::get(reply, b"IRT").unwrap().reference().unwrap();
    assert_eq!(Some(parent), annots[1].reference());
    let graphic = exported.resolve(&annots[2]).unwrap().dict().unwrap();
    let quads = parse::get(graphic, b"QuadPoints").unwrap().array().unwrap();
    assert_eq!(quads.len(), 16);
    assert_eq!(quads[8].number(), Some(92.0));

    let original_bounds = [13.0, 19.0, 117.0, 57.0];
    assert!(
        document
            .edit_pdf(set(
                "marker",
                PdfKind::Highlight,
                [14.0, 19.0, 117.0, 57.0],
                "Bad geometry"
            ))
            .is_err()
    );
    document
        .edit_pdf(set(
            "marker",
            PdfKind::Highlight,
            original_bounds,
            "Verified regions",
        ))
        .unwrap();
    let parent_bounds = [90.0, 78.0, 109.0, 97.0];
    document
        .edit_pdf(set(
            "parent",
            PdfKind::Note,
            parent_bounds,
            "Review confirmed",
        ))
        .unwrap();
    document
        .edit_pdf(PdfEdit::MovePage {
            page: "page-4".into(),
            to: 2,
        })
        .unwrap();
    document
        .edit_pdf(PdfEdit::RotatePage {
            page: "page-4".into(),
            degrees: 90,
        })
        .unwrap();
    let reopened =
        crate::Document::from_pdf(PdfInput::read(document.export_pdf_document().unwrap()).unwrap())
            .unwrap();
    let result = reopened.read_pdf(Some("page-4")).unwrap();
    assert_eq!(result["selected"]["position"], 2);
    assert_eq!(result["selected"]["rotation"], 180);
    assert_eq!(
        annotation(&result, "marker")["display_quads"][0][0],
        json!([195.0, 111.0])
    );
    assert_eq!(annotation(&result, "marker")["author"], "Morgan");
    assert_eq!(annotation(&result, "marker")["text"], "Verified regions");
    assert_eq!(annotation(&result, "parent")["text"], "Review confirmed");
    assert_eq!(annotation(&result, "reply")["reply_to"], "parent");
}

#[test]
fn pdf_reply_identity_cannot_dangle_or_transfer_with_reused_ids() {
    let mut document = crate::Document::from_pdf(PdfInput::read(fixture(8)).unwrap()).unwrap();
    assert!(
        document
            .edit_pdf(PdfEdit::RemoveAnnotation {
                id: "parent".into()
            })
            .unwrap_err()
            .contains("replies")
    );
    for id in ["reply", "parent", "marker"] {
        document
            .edit_pdf(PdfEdit::RemoveAnnotation { id: id.into() })
            .unwrap();
    }
    document
        .edit_pdf(set(
            "parent",
            PdfKind::Note,
            [90.0, 78.0, 109.0, 97.0],
            "Review",
        ))
        .unwrap();
    document
        .edit_pdf(set(
            "reply",
            PdfKind::Note,
            [90.0, 78.0, 109.0, 97.0],
            "Follow up",
        ))
        .unwrap();
    document
        .edit_pdf(set(
            "marker",
            PdfKind::Highlight,
            [13.0, 19.0, 117.0, 57.0],
            "Two separate regions",
        ))
        .unwrap();
    let result = document.read_pdf(Some("page-4")).unwrap();
    assert!(annotation(&result, "parent").get("author").is_none());
    assert!(annotation(&result, "reply").get("reply_to").is_none());
    assert!(annotation(&result, "marker").get("quad_points").is_none());
    let reopened =
        crate::Document::from_pdf(PdfInput::read(document.export_pdf_document().unwrap()).unwrap())
            .unwrap();
    assert!(
        annotation(&reopened.read_pdf(Some("page-4")).unwrap(), "reply")
            .get("reply_to")
            .is_none()
    );
    document
        .edit_pdf(PdfEdit::RemovePage {
            page: "page-4".into(),
        })
        .unwrap();
    document.export_pdf_document().unwrap();
    assert!(
        PdfInput::read(fixture(7))
            .err()
            .unwrap()
            .contains("same page")
    );
    assert!(PdfInput::read(fixture(10)).err().unwrap().contains("cycle"));
}

#[test]
fn legacy_pdf_text_edits_without_verified_attachment_are_not_reassociated() {
    let mut document = crate::Document::from_pdf(PdfInput::read(fixture(8)).unwrap()).unwrap();
    let records = Arc::make_mut(document.pdf.as_mut().unwrap());
    records
        .annotations
        .iter_mut()
        .find(|item| item.id == "marker")
        .unwrap()
        .text = "Legacy changed text".into();
    let report = document.read_pdf(Some("page-4")).unwrap();
    assert!(annotation(&report, "marker").get("quad_points").is_none());
    assert!(annotation(&report, "marker").get("author").is_none());
    assert_eq!(annotation(&report, "parent")["author"], "Rae");
    document
        .edit_pdf(set(
            "marker",
            PdfKind::Highlight,
            [13.0, 19.0, 117.0, 57.0],
            "Two separate regions",
        ))
        .unwrap();
    assert!(
        annotation(&document.read_pdf(Some("page-4")).unwrap(), "marker")
            .get("author")
            .is_none()
    );

    let records = Arc::make_mut(document.pdf.as_mut().unwrap());
    records
        .annotations
        .retain(|annotation| annotation.id != "parent");
    let report = document.read_pdf(Some("page-4")).unwrap();
    assert_eq!(annotation(&report, "reply")["reply_parent_missing"], true);
    assert!(
        document
            .export_pdf_document()
            .unwrap_err()
            .contains("no matching parent")
    );
    document
        .edit_pdf(PdfEdit::RemoveAnnotation { id: "reply".into() })
        .unwrap();
    assert!(document.export_pdf_document().is_ok());
}
