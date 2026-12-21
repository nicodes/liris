use serde_json::json;

use super::*;

fn report(changes: &[serde_json::Value]) -> Document {
    let mut doc = Document::new_docs().unwrap();
    doc.edit(changes).unwrap();
    doc
}

fn edit(kind: &str, data: serde_json::Value) -> serde_json::Value {
    let mut data = data.as_object().unwrap().clone();
    data.insert("kind".into(), json!(kind));
    json!({"op":"edit_report","edit":data})
}

fn locate(doc: &Document, reference: &str) -> (String, usize) {
    let read = doc.read_report(None).unwrap();
    let resolved = &read.references[reference];
    (resolved.text.clone(), resolved.physical)
}

fn table(rows: usize) -> serde_json::Value {
    let mut data = vec![vec!["Station".to_owned(), "Snow depth".to_owned()]];
    data.extend((1..=rows).map(|index| vec![format!("Station {index}"), "80 cm".into()]));
    edit(
        "set-table",
        json!({"id":"samples","table":{
            "after":"intro","caption":"Sampling locations","row_height":24,"header":true,"rows":data,
        }}),
    )
}

#[test]
fn report_reflows_rows_and_dynamic_cross_references() {
    let mut doc = report(&[
        json!({"op":"add_paragraph","id":"intro","text":"Field notes from Méribel."}),
        json!({"op":"add_paragraph","id":"method","text":"Survey methods","style":"heading-2","after":"intro"}),
        edit(
            "set-paper",
            json!({"paper":{"width":360,"height":300,"margin":30}}),
        ),
        edit(
            "set-section",
            json!({"id":"main","section":{"header":"Winter field notes","footer":"Series · {page}"}}),
        ),
        edit(
            "set-section",
            json!({"id":"appendix","section":{"start":"method","header":"Appendix","numbering":"upper-roman"}}),
        ),
        edit(
            "set-reference",
            json!({"id":"method-page","reference":{"paragraph":"intro","target":"method","format":"page","prefix":" See page ","suffix":"."}}),
        ),
        edit(
            "set-reference",
            json!({"id":"method-title","reference":{"paragraph":"intro","target":"method","format":"text","prefix":" Title: ","suffix":"."}}),
        ),
        edit(
            "set-reference",
            json!({"id":"samples-number","reference":{"paragraph":"intro","target":"samples","table":true,"format":"number","prefix":" Table "}}),
        ),
        table(6),
    ]);
    assert_eq!(locate(&doc, "method-page"), (" See page II.".into(), 2));
    assert_eq!(
        locate(&doc, "method-title"),
        (" Title: Survey methods.".into(), 2)
    );
    doc.edit(&[
        table(17),
        json!({"op":"set_paragraph","id":"method","text":"Collection methods"}),
        json!({"op":"format_text","id":"intro","start":17,"end":24,"italic":true,"bold":true}),
    ])
    .unwrap();
    assert_eq!(
        locate(&doc, "method-title").0,
        " Title: Collection methods."
    );
    let read = doc.read_report(None).unwrap();
    let target = read.references["method-page"].physical;
    assert!(target > 2);
    assert_eq!(
        locate(&doc, "method-page").0,
        format!(" See page {}.", read.pages[target - 1].label)
    );
    let mut seen = Vec::new();
    for (index, page) in read.pages.iter().enumerate().take(target - 1) {
        assert_eq!(page.header, "Winter field notes");
        let page = doc.read_report(Some(index + 1)).unwrap().page.unwrap();
        let rows = page
            .blocks
            .iter()
            .filter(|block| block.kind == "table-row")
            .collect::<Vec<_>>();
        assert_eq!(rows[0].row, Some(1));
        assert_eq!(rows[0].repeated, index > 0);
        assert!(rows.len() > 1);
        for row in rows.iter().skip(1) {
            assert!(row.y + row.height <= 270.001);
            seen.push(row.row.unwrap());
        }
    }
    assert_eq!(seen, (2..=18).collect::<Vec<_>>());
    assert_eq!(read.pages[target - 1].header, "Appendix");
    doc.edit(&[edit(
        "set-section",
        json!({"id":"appendix","section":{"start":"method","header":"Appendix","start_number":7}}),
    )])
    .unwrap();
    assert_eq!(locate(&doc, "method-page"), (" See page 7.".into(), target));
    assert!(
        doc.edit(&[json!({"op":"remove_paragraph","id":"method"})])
            .is_err()
    );
    assert_eq!(locate(&doc, "method-page"), (" See page 7.".into(), target));
    assert!(doc.render_report_page(1).unwrap().contains("Méribel"));
    assert!(doc.export_report_pdf().unwrap().starts_with(b"%PDF-1.7"));
    assert!(doc.export_docx().unwrap_err().contains("table ordinal"));
    assert!(doc.export_md().unwrap_err().contains("export-report"));
    assert!(doc.export_txt().unwrap_err().contains("export-report"));
}

#[test]
fn report_validates_layout_limits_and_tracks_section_movement() {
    let mut doc = report(&[
        json!({"op":"add_paragraph","id":"intro","text":"Entry"}),
        json!({"op":"add_paragraph","id":"first","text":"First","after":"intro"}),
        json!({"op":"add_paragraph","id":"second","text":"Second","after":"first"}),
        edit(
            "set-paper",
            json!({"paper":{"width":240,"height":200,"margin":30}}),
        ),
        edit(
            "set-section",
            json!({"id":"one","section":{"start":"first","header":"First section"}}),
        ),
        edit(
            "set-section",
            json!({"id":"two","section":{"start":"second","header":"Second section"}}),
        ),
    ]);
    let read = || doc.read_report(None).unwrap();
    assert_eq!(
        read()
            .pages
            .iter()
            .map(|page| page.section.as_str())
            .collect::<Vec<_>>(),
        ["main", "one", "two"]
    );
    doc.edit(&[json!({"op":"move_paragraph","id":"second","index":1})])
        .unwrap();
    assert_eq!(
        doc.read_report(None)
            .unwrap()
            .pages
            .iter()
            .map(|page| page.section.as_str())
            .collect::<Vec<_>>(),
        ["main", "two", "one"]
    );
    assert!(
        doc.edit(&[edit(
            "set-section",
            json!({"id":"overlap","section":{"start":"second"}})
        )])
        .is_err()
    );
    assert!(
        doc.edit(&[edit(
            "set-style",
            json!({"id":"invalid","style":{"name":"Bad","color":"#broken"}})
        )])
        .is_err()
    );
    doc.edit(&[edit("set-table", json!({"id":"wide","table":{"after":"intro","header":true,"row_height":120,"rows":[["Station"],["Large row"]]}}))]).unwrap();
    assert!(doc.read_report(None).unwrap_err().contains("taller than"));
    assert!(doc.export_report_pdf().unwrap_err().contains("taller than"));
    doc.edit(&[edit("remove-table", json!({"id":"wide"}))])
        .unwrap();
    assert!(doc.render_report_page(0).is_err());
    assert!(doc.render_report_page(3).is_ok());
}

#[test]
fn legacy_docs_preserve_existing_plain_text_export() {
    let doc = report(&[json!({"op":"add_paragraph","id":"safety","text":"Before reports."})]);
    assert_eq!(doc.export_txt().unwrap(), "Before reports.");
    assert!(doc.export_docx().is_ok());
    assert!(doc.read_report(None).is_err());
    assert!(
        !doc.inspect()["docs"]
            .as_object()
            .unwrap()
            .contains_key("report")
    );
}

#[test]
fn report_notes_keep_scalar_anchors_and_paginate_their_own_text() {
    let mut doc = report(&[
        json!({"op":"add_paragraph","id":"intro","text":"Café marsh."}),
        json!({"op":"add_paragraph","id":"last","text":"The last crossing.","after":"intro"}),
        edit(
            "set-paper",
            json!({"paper":{"width":230,"height":180,"margin":30}}),
        ),
        edit(
            "set-note",
            json!({"id":"evidence","note":{"kind":"footnote","paragraph":"intro","offset":4,"text":"Marker A.\nAnother line."}}),
        ),
        edit(
            "set-note",
            json!({"id":"survey","note":{"kind":"endnote","paragraph":"last","offset":18,"text":"Marker B."}}),
        ),
    ]);
    let result = doc.read_report(Some(1)).unwrap();
    assert_eq!(result.locations.notes["evidence"], 1);
    assert_eq!(result.locations.notes["survey"], 1);
    let blocks = result.page.unwrap().blocks;
    let paragraph = blocks.iter().find(|block| block.id == "intro").unwrap();
    let footnote = blocks
        .iter()
        .find(|block| block.kind == "footnote")
        .unwrap();
    let endnote = blocks.iter().find(|block| block.kind == "endnote").unwrap();
    assert_eq!(paragraph.lines.join(" "), "Café1 marsh.");
    assert_eq!(footnote.lines, ["1  Marker A.", "Another line."]);
    assert_eq!(endnote.lines, ["i  Marker B."]);
    assert!(footnote.y >= endnote.y + endnote.height);
    assert!((footnote.y + footnote.height - 150.0).abs() < 0.01);
    assert!(doc.export_odt().unwrap_err().contains("report notes"));

    doc.edit(&[json!({"op":"set_paragraph","id":"intro","text":"New Café marsh."})])
        .unwrap();
    assert_eq!(
        doc.read_report(None).unwrap().report.notes["evidence"].offset,
        8
    );
    assert!(
        doc.edit(&[json!({"op":"set_paragraph","id":"intro","text":"The clearing."})])
            .unwrap_err()
            .contains("crosses report note")
    );
    assert!(
        doc.edit(&[json!({"op":"remove_paragraph","id":"intro"})])
            .unwrap_err()
            .contains("before deleting")
    );
    let read = doc.read_report(None).unwrap();
    assert_eq!(read.report.notes["evidence"].offset, 8);

    doc.edit(&[edit("set-note", json!({"id":"evidence","note":{"kind":"footnote","paragraph":"intro","offset":8,"text":"Long line.\n".repeat(20)}}))]).unwrap();
    assert!(
        doc.export_report_pdf()
            .unwrap_err()
            .contains("footnote \"evidence\" and its reference line cannot fit")
    );
    assert!(doc.export_docx().unwrap().starts_with(b"PK"));
}

#[test]
fn report_contents_uses_final_logical_pages_and_tracks_heading_edits() {
    let mut doc = report(&[
        json!({"op":"add_paragraph","id":"intro","text":"Alpine survey","style":"heading-1"}),
        json!({"op":"add_paragraph","id":"lower","text":"Water gauges","style":"heading-2"}),
        json!({"op":"add_paragraph","id":"later","text":"Gorge walk","style":"heading-1"}),
        json!({"op":"add_paragraph","id":"extra","text":"Gorge notes","style":"heading-3"}),
        edit(
            "set-paper",
            json!({"paper":{"width":260,"height":240,"margin":30}}),
        ),
        edit(
            "set-section",
            json!({"id":"main","section":{"numbering":"lower-roman","start_number":4}}),
        ),
        edit(
            "set-section",
            json!({"id":"appendix","section":{"start":"later","numbering":"upper-roman","start_number":9}}),
        ),
        edit(
            "set-contents",
            json!({"contents":{"title":"Survey contents","levels":2}}),
        ),
    ]);
    let read = doc.read_report(Some(1)).unwrap();
    let contents = read.contents.unwrap();
    assert_eq!(contents.physical, 1);
    assert_eq!(
        contents
            .entries
            .iter()
            .map(|entry| (
                entry.paragraph.as_str(),
                entry.level,
                entry.physical,
                entry.label.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            ("intro", 1, 1, "iv"),
            ("lower", 2, 1, "iv"),
            ("later", 1, 2, "IX")
        ]
    );
    let page = read.page.unwrap();
    assert_eq!(page.blocks[0].kind, "contents-title");
    assert_eq!(page.blocks[1].lines, ["Alpine survey iv"]);
    let pdf = doc.export_report_pdf().unwrap();
    assert_eq!(
        pdf.windows(b"/Subtype /Link".len())
            .filter(|item| *item == b"/Subtype /Link")
            .count(),
        3
    );
    let docx = doc.export_docx().unwrap();
    let reopened = Document::from_docx(&docx)
        .unwrap()
        .read_report(None)
        .unwrap();
    assert_eq!(reopened.report.contents.as_ref().unwrap().levels, 2);
    assert_eq!(
        reopened
            .contents
            .unwrap()
            .entries
            .iter()
            .map(|entry| entry.label.as_str())
            .collect::<Vec<_>>(),
        ["iv", "iv", "IX"]
    );
    assert!(
        doc.export_odt()
            .unwrap_err()
            .contains("live report table of contents")
    );

    doc.edit(&[
        json!({"op":"set_paragraph","id":"lower","style":"normal"}),
        edit(
            "set-contents",
            json!({"contents":{"before":"later","page_numbers":false}}),
        ),
    ])
    .unwrap();
    let read = doc.read_report(Some(2)).unwrap();
    let contents = read.contents.unwrap();
    assert_eq!(contents.physical, 2);
    assert_eq!(
        contents
            .entries
            .iter()
            .map(|entry| entry.paragraph.as_str())
            .collect::<Vec<_>>(),
        ["intro", "later", "extra"]
    );
    let page = read.page.unwrap();
    assert_eq!(page.blocks[0].kind, "contents-title");
    assert_eq!(page.blocks[1].lines, ["Alpine survey"]);
    assert!(
        doc.edit(&[json!({"op":"remove_paragraph","id":"later"})])
            .unwrap_err()
            .contains("table of contents before deleting")
    );
    doc.edit(&[edit("remove-contents", json!({}))]).unwrap();
    assert!(doc.read_report(None).unwrap().contents.is_none());
    assert!(doc.export_docx().unwrap().starts_with(b"PK"));
}

#[test]
fn report_index_groups_stable_anchors_and_updates_page_references() {
    let mut doc = report(&[
        json!({"op":"add_paragraph","id":"east","text":"East stairwell."}),
        json!({"op":"add_paragraph","id":"west","after":"east","text":"West stairwell."}),
        edit(
            "set-paper",
            json!({"paper":{"width":360,"height":300,"margin":30}}),
        ),
        edit(
            "set-section",
            json!({"id":"west-section","section":{"start":"west","start_number":1,"numbering":"decimal"}}),
        ),
        edit("set-index", json!({"index":{"title":"Station index"}})),
        edit(
            "set-index-mark",
            json!({"id":"harbor-a","mark":{"paragraph":"east","term":"Café"}}),
        ),
        edit(
            "set-index-mark",
            json!({"id":"harbor-b","mark":{"paragraph":"west","term":"CAFE\u{301}"}}),
        ),
        edit(
            "set-index-mark",
            json!({"id":"harbor-c","mark":{"paragraph":"west","term":"café"}}),
        ),
        edit(
            "set-index-mark",
            json!({"id":"buoy","mark":{"paragraph":"east","term":"Buoy"}}),
        ),
    ]);
    let index = doc.read_report(None).unwrap().index.unwrap();
    assert_eq!(index.physical, Some(3));
    assert_eq!(index.entries[0].term, "Buoy");
    let cafe = &index.entries[1];
    assert_eq!(cafe.term, "Café");
    assert_eq!(cafe.marks.len(), 3);
    assert_eq!(
        cafe.pages
            .iter()
            .map(|page| page.physical)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(cafe.labels, ["1"]);
    assert!(doc.export_report_pdf().unwrap().starts_with(b"%PDF"));
    assert!(
        doc.edit(&[json!({"op":"remove_paragraph","id":"east"})])
            .is_err()
    );

    doc.edit(&[edit("set-section", json!({"id":"west-section","section":{"start":"west","start_number":6,"numbering":"upper-roman"}}))]).unwrap();
    assert_eq!(
        doc.read_report(None).unwrap().index.unwrap().entries[1].labels,
        ["1", "VI"]
    );
    doc.edit(&[edit("remove-index", json!({}))]).unwrap();
    let index = doc.read_report(None).unwrap().index.unwrap();
    assert_eq!(index.physical, None);
    assert_eq!(index.entries.len(), 2);
}

#[test]
fn index_docx_is_opt_in_and_regenerates_pages_from_editable_marks() {
    let mut doc = report(&[
        json!({"op":"add_paragraph","id":"a","text":"Café and field station."}),
        json!({"op":"add_paragraph","id":"b","after":"a","text":"Second station."}),
        edit(
            "set-paper",
            json!({"paper":{"width":360,"height":300,"margin":30}}),
        ),
        edit(
            "set-section",
            json!({"id":"second","section":{"start":"b","start_number":6,"numbering":"upper-roman"}}),
        ),
        edit("set-index", json!({"index":{"title":"Stations & wells"}})),
        edit(
            "set-index-mark",
            json!({"id":"a","mark":{"paragraph":"a","term":"Café & <well>"}}),
        ),
        edit(
            "set-index-mark",
            json!({"id":"b","mark":{"paragraph":"b","term":"Café & <well>"}}),
        ),
    ]);
    assert!(doc.export_docx().unwrap_err().contains("index"));
    assert!(doc.export_odt().unwrap_err().contains("index"));
    let bytes = doc.export_indexed_docx().unwrap();
    assert_eq!(doc.export_indexed_docx().unwrap(), bytes);
    assert!(Document::from_docx(&bytes).is_err());
    let mut reopened = Document::from_indexed_docx(&bytes).unwrap();
    let report = reopened.read_report(None).unwrap();
    assert_eq!(
        report.report.index.as_ref().unwrap().title,
        "Stations & wells"
    );
    assert_eq!(report.report.index_marks.len(), 2);
    let entry = &report.index.as_ref().unwrap().entries[0];
    assert_eq!(entry.term, "Café & <well>");
    assert_eq!(
        entry
            .pages
            .iter()
            .map(|page| page.physical)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(entry.labels, ["1", "VI"]);
    assert_eq!(report.index.as_ref().unwrap().physical, Some(3));
    reopened
        .edit(&[edit(
            "set-index-mark",
            json!({"id":"index-002","mark":{"paragraph":"p-1","term":"Café & <well>"}}),
        )])
        .unwrap();
    assert_eq!(
        reopened.read_report(None).unwrap().index.unwrap().entries[0].labels,
        ["1"]
    );
    doc.edit(&[edit(
        "set-index-mark",
        json!({"id":"a","mark":{"paragraph":"a","term":"Sub:entry"}}),
    )])
    .unwrap();
    assert!(doc.export_indexed_docx().unwrap_err().contains("colon"));
}

#[test]
fn reading_expands_only_opted_in_sources_at_their_saved_anchors() {
    let doc = report(&[
        json!({"op":"add_paragraph","id":"a","text":"Keep (literal)."}),
        json!({"op":"add_paragraph","id":"b","after":"a","text":"Second."}),
        edit(
            "set-paper",
            json!({"paper":{"width":360,"height":300,"margin":30}}),
        ),
        edit(
            "edit-sources",
            json!({"edits":[
                {"action":"set-source","id":"guide","source":{"author":"M. Ives","title":"Transect","year":2025}},
                {"action":"set-citation","id":"cite","citation":{"paragraph":"a","source":"guide"}},
                {"action":"set-bibliography","bibliography":{"title":"Sources","after":"a"}}
            ]}),
        ),
    ]);
    let plain = doc.reading_script(None, None, 1.0, false).unwrap();
    assert_eq!(
        plain
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<Vec<_>>(),
        ["Keep (literal).", "Second."],
    );
    let selected = doc.reading_script(Some("a"), Some("a"), 2.0, true).unwrap();
    assert_eq!(
        selected
            .units
            .iter()
            .map(|unit| (unit.kind, unit.text.as_str()))
            .collect::<Vec<_>>(),
        [
            ("body", "Keep (literal)."),
            ("citation", "(M. Ives, 2025)"),
            ("bibliography", "Sources"),
            ("bibliography", "M. Ives. (2025). Transect"),
        ],
    );
    assert_eq!(selected.units.last().unwrap().part, 4);
}
