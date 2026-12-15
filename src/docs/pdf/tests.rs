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
