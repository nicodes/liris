use std::io::Write;

use flate2::{Compression, write::ZlibEncoder};
use serde_json::json;

use super::*;
use crate::Document;

fn file(active: bool) -> Vec<u8> {
    let mut file = crate::pdf_file::File::new(65536, "original PDF fixture").unwrap();
    for _ in 0..7 {
        file.reserve();
    }
    let action = if active {
        " /Open#41ction << /S /Java#53cript /JS (x) >>"
    } else {
        ""
    };
    file.object(1, format!("<< /Type /Catalog /Pages 2 0 R{action} >>"))
        .unwrap();
    file.object(2,"<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> >>").unwrap();
    file.object(
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>",
    )
    .unwrap();
    file.object(4, "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .unwrap();
    let data = b"BT /F1 12 Tf 1 0 0 1 54 616 Tm [(Repeat) 15 ( marker)] TJ ET\n";
    let mut compressor = ZlibEncoder::new(Vec::new(), Compression::default());
    compressor.write_all(data).unwrap();
    let compressed = compressor.finish().unwrap();
    let mut stream = format!(
        "<< /Length {} /Filter /FlateDecode >>\nstream\n",
        compressed.len()
    )
    .into_bytes();
    stream.extend(compressed);
    stream.extend_from_slice(b"\nendstream");
    file.raw_object(5, &stream).unwrap();
    file.object(
        6,
        "<< /Type /Page /Parent 2 0 R /CropBox [12 20 600 760] /Rotate 90 /Contents 7 0 R >>",
    )
    .unwrap();
    file.stream(
        7,
        b"q 0.2 0.3 0.4 rg 40 40 480 620 re f Q BT /F1 18 Tf 54 610 Td (Ridge checkpoint) Tj ET",
    )
    .unwrap();
    file.finish(1).unwrap()
}

fn close(actual: &Value, expected: [f64; 4]) {
    for (index, point) in expected.into_iter().enumerate() {
        let actual = actual[index].as_f64().unwrap();
        assert!((actual - point).abs() < 1e-8, "{actual} != {point}");
    }
}

#[test]
fn pdf_reorders_rotates_and_keeps_search_locations_and_notes_on_source_pages() {
    let input = file(false);
    let original = parse::File::read(Arc::from(input.clone())).unwrap();
    let mut document = Document::from_pdf(PdfInput::read(input).unwrap()).unwrap();
    let found = document.search_pdf("  REPEAT   marker ", None).unwrap();
    assert_eq!(found["hits"][0]["page"], "page-4");
    assert_eq!(found["hits"][0]["snippet"], "Repeat marker");
    close(&found["hits"][0]["bounds"], [54.0, 166.4, 147.42, 178.4]);
    let hit_bounds = found["hits"][0]["bounds"].clone();
    document.edit(&[
        json!({"op":"edit_pdf","edit":{"kind":"save_location","id":"repeat","query":"Repeat marker","hit":1}}),
        json!({"op":"edit_pdf","edit":{"kind":"set_annotation","id":"review-note","page":"page-4","annotation":"highlight","bounds":hit_bounds,"text":"Review ✓"}}),
        json!({"op":"edit_pdf","edit":{"kind":"move_page","page":"page-4","to":2}}),
        json!({"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-4","degrees":90}}),
    ]).unwrap();
    let report = document.read_pdf(Some("page-4")).unwrap();
    assert_eq!(report["pages"][0]["id"], "page-6");
    assert_eq!(report["pages"][1]["rotation"], 90);
    assert_eq!(report["locations"][0]["position"], 2);
    close(
        &report["locations"][0]["bounds"],
        [54.0, 166.4, 147.42, 178.4],
    );
    close(
        &report["locations"][0]["display_bounds"],
        [613.6, 54.0, 625.6, 147.42],
    );
    assert_eq!(report["pages"][1]["annotations"][0]["text"], "Review ✓");
    let exported = document.export_pdf_document().unwrap();
    assert_eq!(document.export_pdf_document().unwrap(), exported);
    let reread = parse::File::read(Arc::from(exported.clone())).unwrap();
    for id in [5, 7] {
        let before = original.object(id).unwrap().stream.clone().unwrap();
        let after = reread.object(id).unwrap().stream.clone().unwrap();
        assert_eq!(original.bytes[before], reread.bytes[after]);
    }
    let reopened = Document::from_pdf(PdfInput::read(exported).unwrap()).unwrap();
    let report = reopened.read_pdf(Some("page-4")).unwrap();
    assert_eq!(report["pages"][0]["id"], "page-6");
    assert_eq!(report["selected"]["annotations"][0]["id"], "review-note");
    assert_eq!(report["selected"]["annotations"][0]["text"], "Review ✓");
    assert!(
        reopened
            .preview_pdf("page-6")
            .unwrap()
            .contains("width=\"740pt\" height=\"588pt\"")
    );
}

#[test]
fn pdf_prunes_removed_page_streams_and_rejects_active_or_invalid_input() {
    assert!(
        PdfInput::read(file(true))
            .err()
            .unwrap()
            .contains("OpenAction")
    );
    let mut bytes = file(false);
    let position = bytes
        .windows(7)
        .rposition(|part| part == b"trailer")
        .unwrap()
        + 7;
    let dictionary = bytes[position..]
        .windows(2)
        .position(|part| part == b"<<")
        .unwrap()
        + position
        + 2;
    bytes.splice(dictionary..dictionary, b" /Encrypt 3 0 R ".iter().copied());
    assert!(PdfInput::read(bytes).err().unwrap().contains("encrypted"));
    let mut document = Document::from_pdf(PdfInput::read(file(false)).unwrap()).unwrap();
    let before = document.read_pdf(None).unwrap();
    assert!(
        document
            .edit(&[
                json!({"op":"edit_pdf","edit":{"kind":"move_page","page":"page-4","to":2}}),
                json!({"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-4","degrees":45}})
            ])
            .is_err()
    );
    assert_eq!(document.read_pdf(None).unwrap(), before);
    document
        .edit(&[json!({"op":"edit_pdf","edit":{"kind":"remove_page","page":"page-6"}})])
        .unwrap();
    let retained = parse::File::read(Arc::from(document.export_pdf_document().unwrap())).unwrap();
    assert!(matches!(
        retained.object(7).unwrap().value,
        parse::Value::Null
    ));
    assert!(
        document
            .edit(&[json!({"op":"edit_pdf","edit":{"kind":"remove_page","page":"page-4"}})])
            .is_err()
    );
}

#[test]
fn bates_stamps_are_searchable_on_rotated_crops_and_keep_source_streams() {
    let bytes = file(false);
    let original = parse::File::read(Arc::from(bytes.clone())).unwrap();
    let mut document = Document::from_pdf(PdfInput::read(bytes).unwrap()).unwrap();
    document
        .edit(&[json!({"op":"edit_pdf","edit":{"kind":"move_page","page":"page-6","to":1}})])
        .unwrap();
    let (pdf, source) = document.pdf_work().unwrap();
    for page in &source.pages {
        text::check_overlay_state(&source.file, page).unwrap();
    }
    let numbered =
        exchange::write_numbered(pdf, source, &["REC-(0007)".into(), "REC-(0008)".into()]).unwrap();
    let package = parse::File::read(Arc::from(numbered.clone())).unwrap();
    for id in [5, 7] {
        let old_range = original.object(id).unwrap().stream.clone().unwrap();
        let new_range = package.object(id).unwrap().stream.clone().unwrap();
        assert_eq!(original.bytes[old_range], package.bytes[new_range]);
    }
    let reopened = Document::from_pdf(PdfInput::read(numbered).unwrap()).unwrap();
    assert_eq!(
        reopened.search_pdf("Ridge checkpoint", None).unwrap()["hits"][0]["position"],
        1
    );
    assert_eq!(
        reopened.search_pdf("Repeat marker", None).unwrap()["hits"][0]["position"],
        2
    );
    let stamp = reopened.search_pdf("REC-(0007)", None).unwrap();
    assert_eq!(stamp["hits"].as_array().unwrap().len(), 1);
    assert_eq!(stamp["hits"][0]["position"], 1);
    let span = stamp["hits"][0]["bounds"].as_array().unwrap();
    let source_rect = PdfBox([
        span[0].as_f64().unwrap(),
        span[1].as_f64().unwrap(),
        span[2].as_f64().unwrap(),
        span[3].as_f64().unwrap(),
    ]);
    let page = source.page(6).unwrap();
    let visible = source_rect.transformed(display(page.crop, 90));
    let crop = page.crop.local().transformed(display(page.crop, 90));
    assert!((crop.width() - visible.0[2] - 12.0).abs() < 1.0);
    assert!((crop.height() - visible.0[3] - 12.0).abs() < 4.0);
    assert_eq!(
        reopened.search_pdf("REC-(0008)", None).unwrap()["hits"][0]["position"],
        2
    );
}

#[test]
fn bates_overlay_refuses_unbalanced_graphics_and_inline_images() {
    for (original, replacement, message) in [
        ("620 re f Q BT", "620 re f q BT", "unbalanced"),
        ("620 re f Q BT", "620 re f BI B", "Inline PDF images"),
    ] {
        assert_eq!(original.len(), replacement.len());
        let mut input = file(false);
        let position = input
            .windows(original.len())
            .position(|span| span == original.as_bytes())
            .unwrap();
        input[position..position + original.len()].copy_from_slice(replacement.as_bytes());
        let document = Document::from_pdf(PdfInput::read(input).unwrap()).unwrap();
        let (_, source) = document.pdf_work().unwrap();
        let error = text::check_overlay_state(&source.file, source.page(6).unwrap()).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

fn outlined_source(first: &str) -> Vec<u8> {
    let mut file = crate::pdf_file::File::new(65536, "PDF outline fixture").unwrap();
    for _ in 0..8 {
        file.reserve();
    }
    file.object(1, "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R >>")
        .unwrap();
    file.object(
        2,
        "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] /MediaBox [0 0 240 180] /Resources << >> >>",
    )
    .unwrap();
    file.object(3, "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .unwrap();
    file.object(4, "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .unwrap();
    file.stream(5, b"q 35 42 110 45 re f Q").unwrap();
    file.object(6, "<< /Type /Outlines /First 7 0 R /Last 8 0 R /Count 2 >>")
        .unwrap();
    file.object(
        7,
        format!("<< /Parent 6 0 R /Next 8 0 R /Title <FEFF005000610067006500202713> {first} >>"),
    )
    .unwrap();
    file.object(
        8,
        "<< /Parent 6 0 R /Prev 7 0 R /Title (Earlier page) /Dest [3 0 R /Fit] >>",
    )
    .unwrap();
    file.finish(1).unwrap()
}

#[test]
fn pdf_bookmarks_preserve_original_local_destinations_and_refuse_uncertain_outlines() {
    let source = outlined_source("/A << /S /GoTo /D [4 0 R /XYZ 23 null 1.25] >>");
    let mut document = Document::from_pdf(PdfInput::read(source).unwrap()).unwrap();
    let outline = document.read_pdf_bookmarks().unwrap();
    assert_eq!(outline["supported"], true);
    assert_eq!(outline["bookmarks"][0]["title"], "Page ✓");
    assert_eq!(outline["bookmarks"][0]["page"], "page-4");
    assert_eq!(
        outline["bookmarks"][0]["view"],
        json!({"type":"xyz","left":23.0,"top":null,"zoom":1.25})
    );
    let reopened = |bytes| Document::from_pdf(PdfInput::read(bytes).unwrap()).unwrap();
    let unchanged = reopened(document.export_pdf_document().unwrap())
        .read_pdf_bookmarks()
        .unwrap();
    assert_eq!(
        unchanged["bookmarks"][0]["view"],
        outline["bookmarks"][0]["view"]
    );
    document.edit(&[
        json!({"op":"edit_pdf","edit":{"kind":"move_page","page":"page-4","to":1}}),
        json!({"op":"edit_pdf","edit":{"kind":"bookmark","edit":{"action":"rename","id":"bookmark-7","title":"Dawn line"}}}),
    ]).unwrap();
    let exported = document.export_pdf_document().unwrap();
    assert_eq!(document.export_pdf_document().unwrap(), exported);
    assert!(
        exported
            .windows(b"/Dest [4 0 R /XYZ 23 null 1.25]".len())
            .any(|w| w == b"/Dest [4 0 R /XYZ 23 null 1.25]")
    );
    let updated = reopened(exported).read_pdf_bookmarks().unwrap();
    assert_eq!(updated["bookmarks"][0]["title"], "Dawn line");
    assert_eq!(updated["bookmarks"][0]["page_position"], 1);
    assert_eq!(updated["bookmarks"][1]["page_position"], 2);

    for clause in [
        "/Dest [4 0 R /FitH 35]",
        "/Dest [5 0 R /Fit]",
        "/A << /S /Named /N /Print >>",
        "/Dest [4 0 R /Fit] /First 8 0 R /Last 8 0 R /Count 1",
    ] {
        let source = outlined_source(clause);
        let mut unsupported = reopened(source);
        assert_eq!(
            unsupported.read_pdf_bookmarks().unwrap()["supported"],
            false
        );
        assert!(
            unsupported
                .export_pdf_document()
                .unwrap_err()
                .contains("outline")
        );
        let edit = json!({"op":"edit_pdf","edit":{"kind":"bookmark","edit":{
            "action":"add","id":"new","title":"New","page":"page-3"}}});
        assert!(unsupported.edit(&[edit]).is_err());
        assert_eq!(
            unsupported.read_pdf(None).unwrap()["pages"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    assert!(
        PdfInput::read(outlined_source(
            "/A << /S /URI /URI (https://example.invalid) >>"
        ))
        .is_err()
    );
}

fn resource_selection_pdf(dropped_reference: bool) -> Vec<u8> {
    let mut file = crate::pdf_file::File::new(65_536, "extraction resource fixture").unwrap();
    for _ in 0..10 {
        file.reserve();
    }
    file.object(1, "<< /Type /Catalog /Pages 2 0 R >>").unwrap();
    file.object(2,"<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R] /Count 3 /MediaBox [0 0 180 120] /Resources << /Font << /F1 9 0 R /DroppedFont 10 0 R >> >> >>").unwrap();
    file.object(3, "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>")
        .unwrap();
    file.stream(4, b"BT /F1 12 Tf 24 46 Td (Retained orchard) Tj ET")
        .unwrap();
    file.object(5, "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>")
        .unwrap();
    file.stream(
        6,
        b"BT /DroppedFont 12 Tf 24 46 Td (OMITTED PRIVATE JOURNAL) Tj ET",
    )
    .unwrap();
    file.object(
        7,
        "<< /Type /Page /Parent 2 0 R /Contents 8 0 R /Rotate 90 >>",
    )
    .unwrap();
    file.stream(8, b"BT /F1 12 Tf 24 46 Td (Retained harbor) Tj ET")
        .unwrap();
    let extra = if dropped_reference {
        " /DroppedReference 6 0 R"
    } else {
        ""
    };
    file.object(
        9,
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding{extra} >>"
        ),
    )
    .unwrap();
    file.object(10,"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding /Comment (OMITTED RESOURCE) >>").unwrap();
    file.finish(1).unwrap()
}

#[test]
fn pdf_extract_preserves_current_pages_in_requested_order_and_prunes_resources() {
    let mut doc =
        Document::from_pdf(PdfInput::read(resource_selection_pdf(false)).unwrap()).unwrap();
    doc.edit(&[
        json!({"op":"edit_pdf","edit":{"kind":"move_page","page":"page-7","to":2}}),
        json!({"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-7","degrees":90}}),
        json!({"op":"edit_pdf","edit":{"kind":"bookmark","edit":{"action":"add","id":"keep","title":"Harbor cue","page":"page-7"}}}),
        json!({"op":"edit_pdf","edit":{"kind":"bookmark","edit":{"action":"add","id":"drop","title":"Omitted bookmark","page":"page-5"}}}),
        json!({"op":"edit_pdf","edit":{"kind":"set_annotation","id":"note","page":"page-7","annotation":"note","bounds":[24,20,40,36],"text":"Observe ✓"}}),
    ]).unwrap();
    let before = doc.inspect();
    let order = ["page-7".into(), "page-3".into()];
    let review = doc.review_pdf_extraction(&order).unwrap();
    assert_eq!(review["pages"][0]["source_position"], 2);
    assert_eq!(review["pages"][0]["rotation"], 180);
    assert_eq!(review["bookmarks"], 1);
    assert_eq!(review["omitted_bookmarks"], 1);
    let output = doc.extract_pdf_pages(&order).unwrap();
    assert_eq!(doc.inspect(), before);
    assert_eq!(review["bytes"], output.len());
    for forbidden in [
        b"OMITTED PRIVATE JOURNAL".as_slice(),
        b"OMITTED RESOURCE",
        b"/DroppedFont",
    ] {
        assert!(
            !output
                .windows(forbidden.len())
                .any(|part| part == forbidden)
        );
    }
    let reopened = Document::from_pdf(PdfInput::read(output).unwrap()).unwrap();
    let pages = reopened.read_pdf(Some("page-7")).unwrap();
    assert_eq!(pages["pages"][0]["id"], "page-7");
    assert_eq!(pages["pages"][1]["id"], "page-3");
    assert_eq!(pages["selected"]["text"], "Retained harbor");
    assert_eq!(pages["selected"]["annotations"][0]["text"], "Observe ✓");
    assert_eq!(
        reopened.read_pdf_bookmarks().unwrap()["bookmarks"][0]["page_position"],
        1
    );

    for ids in [
        vec![],
        vec!["page-7".into(), "page-7".into()],
        vec!["page-404".into()],
    ] {
        assert!(doc.extract_pdf_pages(&ids).is_err());
    }
    let unsafe_resource =
        Document::from_pdf(PdfInput::read(resource_selection_pdf(true)).unwrap()).unwrap();
    assert!(
        unsafe_resource
            .extract_pdf_pages(&order)
            .unwrap_err()
            .contains("omitted page content stream")
    );

    doc.edit(&[json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"pending","page":"page-5","bounds":[20,20,43,38]}})]).unwrap();
    let error = doc.extract_pdf_pages(&order).unwrap_err();
    assert!(error.contains("Pending redactions"));
}

#[test]
fn pdf_extract_preserves_checked_xyz_destination_in_selected_output() {
    let source = outlined_source("/A << /S /GoTo /D [4 0 R /XYZ 23 null 1.25] >>");
    let doc = Document::from_pdf(PdfInput::read(source).unwrap()).unwrap();
    let output = doc.extract_pdf_pages(&["page-4".into()]).unwrap();
    let reimport = Document::from_pdf(PdfInput::read(output).unwrap()).unwrap();
    let bookmarks = reimport.read_pdf_bookmarks().unwrap();
    assert_eq!(bookmarks["bookmarks"].as_array().unwrap().len(), 1);
    assert_eq!(bookmarks["bookmarks"][0]["page_position"], 1);
    assert_eq!(
        bookmarks["bookmarks"][0]["view"],
        json!({"type":"xyz","left":23.0,"top":null,"zoom":1.25})
    );
}

#[test]
fn pdf_placed_text_tracks_page_identity_and_round_trips_as_visible_searchable_text() {
    let bytes = resource_selection_pdf(false);
    let mut doc = Document::from_pdf(PdfInput::read(bytes.clone()).unwrap()).unwrap();
    let add = |page: &str, id: &str, value: &str, at: [f64; 2]| {
        json!({"op":"edit_pdf","edit":{"kind":"set_page_text","page":page,"id":id,
            "at":at,"size":11,"text":value}})
    };
    doc.edit(&[
        add("page-3", "stamp", "Café (north)", [24., 95.]),
        add("page-7", "omitted", "SEPARATE MARKER", [15., 74.]),
    ])
    .unwrap();
    let read = doc.read_pdf(Some("page-3")).unwrap();
    assert_eq!(
        read["selected"]["placed_text"][0]["baseline"],
        json!([24., 95.])
    );
    assert_eq!(read["selected"]["text"], "Retained orchard\nCafé (north)");
    let svg = doc.preview_pdf("page-3").unwrap();
    assert!(svg.contains("Courier New, monospace") && svg.contains(">é</text>"));
    let before = doc.search_pdf("café (north)", None).unwrap();
    assert_eq!(before["hits"][0]["page"], "page-3");
    assert!(
        doc.edit(&[add("page-3", "stamp", "Wrong ⛰", [24., 95.])])
            .is_err()
    );
    assert!(
        doc.edit(&[add("page-3", "stamp", "Clipped", [175., 115.])])
            .is_err()
    );
    assert_eq!(doc.read_pdf(Some("page-3")).unwrap(), read);
    assert!(
        doc.edit(&[
            json!({"op":"edit_pdf","edit":{"kind":"duplicate_page","page":"page-3","at":2}})
        ])
        .is_err()
    );
    doc.edit(&[
        json!({"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-3","degrees":90}}),
        json!({"op":"edit_pdf","edit":{"kind":"move_page","page":"page-3","to":2}}),
    ])
    .unwrap();
    let after = doc.search_pdf("café (north)", None).unwrap();
    assert_eq!(after["hits"][0]["bounds"], before["hits"][0]["bounds"]);
    assert_ne!(
        after["hits"][0]["display_bounds"],
        before["hits"][0]["display_bounds"]
    );
    let subset = doc.extract_pdf_pages(&["page-3".into()]).unwrap();
    let reopened = Document::from_pdf(PdfInput::read(subset).unwrap()).unwrap();
    let restored = reopened.read_pdf(Some("page-3")).unwrap();
    assert_eq!(
        restored["selected"]["text"],
        "Retained orchard\nCafé (north)"
    );
    assert_eq!(restored["selected"]["rotation"], 90);
    assert_eq!(restored["pages"].as_array().unwrap().len(), 1);
    assert!(
        restored["selected"]["placed_text"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(doc.pdf_work().unwrap().1.file.bytes.as_ref(), bytes);
    doc.edit(&[json!({"op":"edit_pdf","edit":{"kind":"remove_page","page":"page-3"}})])
        .unwrap();
    assert!(
        doc.search_pdf("café (north)", None).unwrap()["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn pdf_placed_text_before_redaction_cannot_leak_as_text_in_flattened_output() {
    let mut doc =
        Document::from_pdf(PdfInput::read(resource_selection_pdf(false)).unwrap()).unwrap();
    doc.edit(&[
        json!({"op":"edit_pdf","edit":{"kind":"set_page_text","page":"page-3","id":"private",
        "at":[24.,95.],"size":11,"text":"DRAFT LABEL"}}),
    ])
    .unwrap();
    doc.edit(&[
        json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"pending",
        "page":"page-3","bounds":[20.,82.,100.,100.]}}),
    ])
    .unwrap();
    assert!(doc.export_pdf_document().is_err());
    assert!(doc.extract_pdf_pages(&["page-7".into()]).is_err());
    assert!(
        doc.edit(&[
            json!({"op":"edit_pdf","edit":{"kind":"set_page_text","page":"page-3","id":"private",
        "at":[24.,95.],"size":11,"text":"OVERWRITE"}})
        ])
        .is_err()
    );
    let (pdf, _) = doc.pdf_work().unwrap();
    assert!(
        pdf.check_placed_text_crop(3, PdfBox([0., 0., 30., 120.]))
            .is_err()
    );
    assert!(
        pdf.check_placed_text_crop(3, PdfBox([0., 0., 180., 120.]))
            .is_ok()
    );

    let flattened = doc.export_redacted_pdf(72).unwrap();
    for marker in [
        b"DRAFT LABEL".as_slice(),
        b"4452414654204C4142454C",
        b"/Font",
        b"/Metadata",
    ] {
        assert!(!flattened.windows(marker.len()).any(|part| part == marker));
    }
    let reimport = Document::from_pdf(PdfInput::read(flattened).unwrap()).unwrap();
    assert!(
        reimport.search_pdf("DRAFT LABEL", None).unwrap()["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

fn new_field(id: &str, page: &str, name: &str, kind: &str, bounds: [f64; 4]) -> Value {
    json!({"op":"edit_pdf","edit":{"kind":"add_field","field":{
        "id":id,"page":page,"name":name,"field_type":kind,"bounds":bounds
    }}})
}

#[test]
fn authored_form_widgets_round_trip_with_real_appearances_and_stable_page_placement() {
    let mut doc = Document::from_pdf(PdfInput::read(file(false)).unwrap()).unwrap();
    let text = new_field(
        "visitor",
        "page-6",
        "Visitor",
        "text",
        [20., 40., 130., 64.],
    );
    let review = doc.preview_edit(text.clone()).unwrap();
    close(
        &review["widgets"][0]["display_bounds"],
        [20., 40., 130., 64.],
    );
    assert_eq!(review["value"], "");
    assert_eq!(doc.read_pdf_form(None).unwrap()["fields"], json!([]));
    doc.edit(&[text,json!({"op":"edit_pdf","edit":{"kind":"insert_blank_page","at":3,"width":200,"height":100}})]).unwrap();
    let last = doc.pdf_page_id_at(3).unwrap();
    doc.edit(&[
        new_field(
            "checked",
            &last,
            "Received",
            "checkbox",
            [60., 20., 76., 36.],
        ),
        json!({"op":"edit_pdf","edit":{"kind":"set_field","id":"visitor","value":"Café visitor"}}),
        json!({"op":"edit_pdf","edit":{"kind":"set_field","id":"checked","value":true}}),
        json!({"op":"edit_pdf","edit":{"kind":"move_page","page":last,"to":2}}),
    ])
    .unwrap();
    let form = doc.read_pdf_form(None).unwrap();
    assert_eq!(form["fields"][0]["widgets"][0]["position"], 3);
    assert_eq!(form["fields"][1]["widgets"][0]["position"], 2);
    let output = doc.export_pdf_document().unwrap();
    let parsed = parse::File::read(Arc::from(output.clone())).unwrap();
    let catalog = parsed.dict(parsed.root).unwrap();
    let form_ref = parse::get(catalog, b"AcroForm").unwrap();
    let form_dict = parsed.resolve(form_ref).unwrap().dict().unwrap();
    let fields = parse::get(form_dict, b"Fields").unwrap().array().unwrap();
    assert_eq!(fields.len(), 2);
    for item in fields {
        let field = parsed.dict(item.reference().unwrap()).unwrap();
        let widget = parse::get(field, b"Kids").unwrap().array().unwrap()[0]
            .reference()
            .unwrap();
        let widget = parsed.dict(widget).unwrap();
        assert_eq!(
            parse::get(widget, b"Subtype").unwrap().name(),
            Some(b"Widget".as_slice())
        );
        assert!(parse::get(widget, b"AP").is_some());
        assert!(parse::get(widget, b"AA").is_none());
    }
    let mut reopened = Document::from_pdf(PdfInput::read(output).unwrap()).unwrap();
    let restored = reopened.read_pdf_form(None).unwrap();
    assert_eq!(restored["fields"][0]["value"], "Café visitor");
    close(
        &restored["fields"][0]["widgets"][0]["display_bounds"],
        [20., 40., 130., 64.],
    );
    assert_eq!(restored["fields"][1]["value"], true);
    close(
        &restored["fields"][1]["widgets"][0]["display_bounds"],
        [60., 20., 76., 36.],
    );
    let check_id = restored["fields"][1]["id"].as_str().unwrap();
    reopened
        .edit(&[json!({"op":"edit_pdf","edit":{"kind":"set_field","id":check_id,"value":false}})])
        .unwrap();
    assert_eq!(
        reopened.read_pdf_form(None).unwrap()["fields"][1]["value"],
        false
    );
}

#[test]
fn field_authoring_refuses_partial_geometry_duplicates_actions_and_redactions() {
    let mut doc = Document::from_pdf(PdfInput::read(file(false)).unwrap()).unwrap();
    let field = new_field("first", "page-4", "Delivery", "text", [24., 60., 144., 81.]);
    doc.edit(std::slice::from_ref(&field)).unwrap();
    let first = doc.read_pdf_form(None).unwrap();
    for (bad, reason) in [
        (
            new_field("next", "page-4", "Delivery", "text", [24., 90., 144., 111.]),
            "unique",
        ),
        (
            new_field("next", "page-4", "Two.part", "text", [24., 90., 144., 111.]),
            "periods",
        ),
        (
            new_field("next", "page-4", "Overlay", "text", [30., 64., 124., 78.]),
            "overlap",
        ),
        (
            new_field(
                "next",
                "page-4",
                "Off-page",
                "checkbox",
                [-1., 60., 15., 82.],
            ),
            "outside",
        ),
        (
            new_field(
                "next",
                "page-4",
                "Thin box",
                "checkbox",
                [24., 90., 26., 130.],
            ),
            "at least 4",
        ),
        (
            new_field("next", "page-4", "Active", "button", [150., 60., 190., 82.]),
            "unknown variant",
        ),
    ] {
        assert!(
            doc.preview_edit(bad.clone()).unwrap_err().contains(reason),
            "{reason}"
        );
        assert!(doc.edit(&[bad]).unwrap_err().contains(reason), "{reason}");
        assert_eq!(doc.read_pdf_form(None).unwrap(), first);
    }
    for bad in [
        json!({"op":"edit_pdf","edit":{"kind":"duplicate_page","page":"page-4","at":3}}),
        json!({"op":"edit_pdf","edit":{"kind":"set_page_crop","page":"page-4","bounds":[80,0,612,792]}}),
        json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"secure","page":"page-6","bounds":[10,10,20,20]}}),
    ] {
        assert!(doc.edit(&[bad]).is_err());
    }
    doc.edit(&[json!({"op":"edit_pdf","edit":{"kind":"remove_page","page":"page-4"}})])
        .unwrap();
    assert_eq!(doc.read_pdf_form(None).unwrap()["fields"], json!([]));
}
