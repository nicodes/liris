use super::*;
use serde_json::json;

fn example() -> Document {
    let mut document = Document::new_docs().unwrap();
    let mut rows = vec![vec!["Station".to_string(), "Reading".to_string()]];
    rows.extend((1..=14).map(|index| vec![format!("Stake {index}"), "80 cm".into()]));
    document.edit(&[
        json!({"op":"add_paragraph","id":"title","text":"Moraine survey","style":"heading-1"}),
        json!({"op":"add_paragraph","id":"opening","text":"Café station \\ sample.","after":"title"}),
        json!({"op":"add_paragraph","id":"method","text":"Methods","style":"heading-2","after":"opening"}),
        json!({"op":"format_text","id":"opening","start":0,"end":4,"bold":true,"italic":true}),
        json!({"op":"edit_report","edit":{"kind":"set-paper","paper":{"width":360,"height":300,"margin":36}}}),
        json!({"op":"edit_report","edit":{"kind":"set-style","id":"lead","style":{"name":"Field Lead","font":"serif","size":21.5,"leading":28.0,"color":"#204752"}}}),
        json!({"op":"edit_report","edit":{"kind":"apply-style","paragraph":"title","style":"lead"}}),
        json!({"op":"edit_report","edit":{"kind":"set-style","id":"unused","style":{"name":"Observation notes","size":11.0}}}),
        json!({"op":"edit_report","edit":{"kind":"set-section","id":"main","section":{"header":"RIDGELINE / WINTER","footer":"Page {page}"}}}),
        json!({"op":"edit_report","edit":{"kind":"set-section","id":"appendix","section":{"start":"method","header":"RIDGELINE / APPENDIX","footer":"Survey {page}","start_number":7}}}),
        json!({"op":"edit_report","edit":{"kind":"set-table","id":"samples","table":{"after":"opening","caption":"Snow depth readings","header":true,"row_height":24,"rows":rows}}}),
        json!({"op":"edit_report","edit":{"kind":"set-reference","id":"methods","reference":{"paragraph":"opening","target":"method","format":"page","prefix":" See page ","suffix":"."}}}),
    ]).unwrap();
    document
}

#[test]
fn report_word_formats_round_trip_editable_structure() {
    let document = example();
    for (format, write, read) in [
        (
            "docx",
            Document::export_docx as fn(&Document) -> Result<Vec<u8>, String>,
            Document::from_docx as fn(&[u8]) -> Result<Document, String>,
        ),
        ("odt", Document::export_odt, Document::from_odt),
    ] {
        let data = write(&document).unwrap_or_else(|error| panic!("{format} export: {error}"));
        assert_eq!(data, write(&document).unwrap());
        let mut loaded = read(&data).unwrap_or_else(|error| panic!("{format} reopen: {error}"));
        let initial = loaded.read_report(None).unwrap();
        assert_eq!(initial.report.paper.width, 360.0);
        assert_eq!(initial.report.paper.height, 300.0);
        assert_eq!(initial.report.paper.margin, 36.0);
        assert_eq!(initial.report.sections.len(), 2);
        assert_eq!(initial.report.sections["main"].header, "RIDGELINE / WINTER");
        assert_eq!(initial.report.sections["section-1"].footer, "Survey {page}");
        assert_eq!(initial.report.sections["section-1"].start_number, Some(7));
        assert_eq!(
            initial.report.tables["table-1"].caption,
            "Snow depth readings"
        );
        assert_eq!(initial.report.tables["table-1"].rows.len(), 15);
        assert_eq!(initial.report.tables["table-1"].row_height, 24.0);
        assert!(initial.report.tables["table-1"].header);
        let named = &initial.report.styles[&initial.report.assignments["p-1"]];
        assert_eq!(named.name, "Field Lead");
        assert_eq!(initial.report.styles["unused"].name, "Observation notes");
        assert_eq!(initial.report.assignments["p-1"], "lead");
        assert_eq!(named.size, 21.5);
        assert_eq!(named.leading, 28.0);
        assert_eq!(initial.references["reference-1"].label, "7");
        assert!(
            loaded.inspect()["docs"]["paragraphs"][1]["runs"][0]["bold"]
                .as_bool()
                .unwrap()
        );
        assert!(
            loaded.inspect()["docs"]["paragraphs"][1]["text"]
                .as_str()
                .unwrap()
                .contains("Café station")
        );
        let mut section = initial.report.sections["section-1"].clone();
        section.start_number = Some(9);
        loaded.edit(&[json!({"op":"edit_report","edit":{"kind":"set-section","id":"section-1","section":section}})]).unwrap();
        assert_eq!(
            loaded.read_report(None).unwrap().references["reference-1"].label,
            "9"
        );
        assert!(loaded.export_report_pdf().unwrap().starts_with(b"%PDF-1.7"));
    }
}

#[test]
fn editable_exchange_rejects_unsupported_number_fields_and_rtf_reports() {
    let mut document = example();
    document.edit(&[json!({"op":"edit_report","edit":{"kind":"set-reference","id":"ordinal","reference":{"paragraph":"opening","target":"samples","table":true,"format":"number"}}})]).unwrap();
    assert!(document.export_docx().unwrap_err().contains("ordinal"));
    assert!(document.export_odt().unwrap_err().contains("ordinal"));
    assert!(document.export_rtf().unwrap_err().contains("export-report"));
}

#[test]
fn basic_rtf_text_marks_and_breaks_round_trip() {
    let mut document = Document::new_docs().unwrap();
    document.edit(&[
        json!({"op":"add_paragraph","id":"heading","style":"heading-1","text":"L’hiver ❄ 🏔"}),
        json!({"op":"add_paragraph","id":"body","text":"Café {west} \\   side\u{2028}second\tline","after":"heading"}),
        json!({"op":"format_text","id":"body","start":0,"end":4,"bold":true,"strike":true}),
    ]).unwrap();
    let bytes = document.export_rtf().unwrap();
    let loaded = Document::from_rtf(&bytes).unwrap();
    assert_eq!(document.export_txt().unwrap(), loaded.export_txt().unwrap());
    assert!(
        !loaded.inspect()["docs"]["paragraphs"][1]["runs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(Document::from_rtf(b"{\\rtf1 body{\\*\\unknown no} }").is_err());
    assert!(Document::from_rtf(b"{\\rtf1 body {\\object data} }").is_err());
    assert!(Document::from_rtf(b"{\\rtf1 \\u-10136?}").is_err());
}

#[test]
fn ordinary_odt_preserves_text_without_creating_report() {
    let document = Document::from_txt("Paper & ink\nCafé".as_bytes()).unwrap();
    let opened = Document::from_odt(&document.export_odt().unwrap()).unwrap();
    assert_eq!(document.export_txt().unwrap(), opened.export_txt().unwrap());
    assert!(opened.read_report(None).is_err());
}

#[test]
fn text_watermark_prints_behind_each_section_and_round_trips_editably() {
    let mut document = example();
    document
        .edit(&[
            json!({"op":"edit_report","edit":{"kind":"set-watermark","watermark":{
                "text":"FIELD & \"COPY\"","color":"#B2B7C1","opacity":0.5,"diagonal":true,
                "box_points":[194.0,36.0],"typeface":"inter"
            }}}),
        ])
        .unwrap();
    let pages = document.read_report(None).unwrap().pages.len();
    assert!(pages > 2);
    let rendered: Vec<_> = (1..=pages)
        .map(|page| document.render_report_page(page).unwrap())
        .collect();
    let ink = |svg: &str| {
        let start = svg.find("<g aria-hidden=\"true\">").unwrap();
        let end = svg[start..].find("</g>").unwrap() + start;
        assert!(end < svg.find("<title>").unwrap());
        assert!(svg[start..end].contains("fill-opacity=\"0.5\""));
        svg[start..end].to_owned()
    };
    for page in &rendered {
        assert_eq!(ink(page), ink(&rendered[0]));
    }
    let pdf = document.export_report_pdf().unwrap();
    let syntax = String::from_utf8_lossy(&pdf);
    assert!(syntax.contains("/Type /ExtGState /ca 0.500000"));
    assert_eq!(syntax.matches("/WM gs").count(), pages);
    assert!(document.export_odt().unwrap_err().contains("watermark"));

    let docx = document.export_docx().unwrap();
    let mut loaded = Document::from_docx(&docx).unwrap();
    assert_eq!(loaded.report_watermark(), document.report_watermark());
    assert_eq!(
        ink(&loaded.render_report_page(1).unwrap()),
        ink(&rendered[0])
    );
    let report = loaded.read_report(None).unwrap().report;
    assert_eq!(report.sections["main"].header, "RIDGELINE / WINTER");
    assert_eq!(report.sections["section-1"].header, "RIDGELINE / APPENDIX");
    loaded
        .edit(&[json!({"op":"edit_report","edit":{"kind":"remove-watermark"}})])
        .unwrap();
    assert!(
        !loaded
            .render_report_page(1)
            .unwrap()
            .contains("aria-hidden=\"true\"")
    );
    assert_eq!(
        loaded.read_report(None).unwrap().report.sections["main"].header,
        "RIDGELINE / WINTER"
    );
}

#[test]
fn docx_watermark_refuses_linked_drawing_and_nonuniform_section_coverage() {
    let mut document = example();
    document
        .edit(&[
            json!({"op":"edit_report","edit":{"kind":"set-watermark","watermark":{
                "text":"FIELD COPY","color":"#B2B7C1","opacity":0.5,"diagonal":true
            }}}),
        ])
        .unwrap();
    let docx = document.export_docx().unwrap();
    let archive = zip::ZipArchive::new(std::io::Cursor::new(&docx)).unwrap();
    let names: Vec<_> = archive
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    for (part, before, after, error) in [
        (
            "word/header1.xml",
            "stroked=\"f\"",
            "stroked=\"f\" href=\"https://invalid.example/mark\"",
            "unsupported DOCX watermark drawing",
        ),
        (
            "word/header1.xml",
            "rotation:315",
            "rotation:123",
            "unsupported DOCX watermark drawing",
        ),
        (
            "word/header2.xml",
            "FIELD COPY",
            "DIFFERENT COPY",
            "same on every section",
        ),
        (
            "word/_rels/document.xml.rels",
            "Target=\"header1.xml\"",
            "Target=\"header1.xml\" TargetMode=\"External\"",
            "external or unsupported DOCX relationship",
        ),
    ] {
        let mut archive = Archive::read(&docx, |_| true).unwrap();
        let changed = names
            .iter()
            .map(|name| {
                let mut content = archive.part(name).unwrap();
                if name == part {
                    assert!(content.contains(before));
                    content = content.replace(before, after);
                }
                (name.clone(), content)
            })
            .collect::<Vec<_>>();
        let bytes = package(changed, None).unwrap();
        let result = Document::from_docx(&bytes);
        assert!(result.err().unwrap().contains(error), "{part} with {after}");
    }
}

#[test]
fn indexed_docx_consumes_only_verified_trailing_index_rows() {
    let mut original = Document::new_docs().unwrap();
    original.edit(&[
        json!({"op":"add_paragraph","id":"trail","text":"Light on the shore."}),
        json!({"op":"edit_report","edit":{"kind":"set-paper","paper":{"width":432,"height":480,"margin":42}}}),
        json!({"op":"edit_report","edit":{"kind":"set-index","index":{"title":"Index"}}}),
        json!({"op":"edit_report","edit":{"kind":"set-index-mark","id":"bay","mark":{"paragraph":"trail","term":"Bay"}}}),
    ]).unwrap();
    let source = original.export_indexed_docx().unwrap();
    let attach = |extra: &str| {
        let entries = zip::ZipArchive::new(Cursor::new(&source)).unwrap();
        let mut archive = Archive::read(&source, |_| true).unwrap();
        let parts = entries.file_names().map(|name| {
            let name = name.unwrap().into_owned();
            let mut part = archive.part(&name).unwrap();
            if name == "word/document.xml" {
                let field = part.find(" INDEX ").unwrap();
                let result = field + part[field..].find("w:fldCharType=\"separate\"").unwrap();
                let start = result + part[result..].find("</w:r>").unwrap() + "</w:r>".len();
                let end = start
                    + part[start..]
                        .find("<w:r><w:fldChar w:fldCharType=\"end\"")
                        .unwrap();
                part.replace_range(start..end, "");
                let insert = start + part[start..].find("</w:p>").unwrap() + "</w:p>".len();
                part.insert_str(insert, extra);
            }
            (name, part)
        });
        package(parts, None).unwrap()
    };
    let row = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="ListEntry"/><w:ind w:left="360" w:hanging="360"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let rows = row("B") + &row("Bay, 1");
    let bytes = attach(&(rows.clone() + "<w:p/>"));
    let reopened = Document::from_indexed_docx(&bytes).unwrap();
    assert_eq!(
        reopened.read_report(None).unwrap().index.unwrap().entries[0].labels,
        ["1"]
    );
    for invalid in [
        row("B") + &row("Bay, 9"),
        row("B"),
        rows.clone() + "<w:p><w:r><w:t>Keep this text.</w:t></w:r></w:p>",
        rows + "<w:tbl/>",
    ] {
        assert!(Document::from_indexed_docx(&attach(&invalid)).is_err());
    }
}
