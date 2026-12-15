use super::*;
use crate::{Delimiter, EditBatch, ProjectEdit, ProjectFile};

fn sales() -> Document {
    Document::from_delimited(
        b"Region,Product,Sales,Units\nWest,Rose,12,2\nEast,Fig,10,5\nWest,Fig,24,9\nWest,Rose,10,1\nEast,Rose,11,3\nSouth,Rose,7,1\nEast,Fig,,2\n",
        Delimiter::Csv,"Sales"
    ).unwrap()
}

fn add() -> Value {
    json!({"op":"add_pivot","sheet":"sheet-1","id":"sales","range":"A1:D8","at":"F2","rows":"region","columns":"Product","values":"Sales"})
}

fn set() -> Value {
    json!({"op":"set_pivot","sheet":"sheet-1","id":"sales"})
}

fn refresh() -> Value {
    json!({"op":"refresh_pivot","sheet":"sheet-1","id":"sales"})
}

fn remove() -> Value {
    json!({"op":"remove_pivot","sheet":"sheet-1","id":"sales"})
}

fn cell(address: &str, input: &str) -> Value {
    json!({"op":"set_cell","sheet":"sheet-1","cell":address,"input":input})
}

fn read(doc: &Document) -> Value {
    doc.sheet_pivot("sheet-1", "sales").unwrap()
}

#[test]
fn report_materializes_and_refreshes_explicitly_since_sources_change() {
    let mut doc = sales();
    doc.edit(&[add(), cell("K1", "=I7")]).unwrap();
    let view = read(&doc);
    assert_eq!(view["pivot"]["output_range"], "F2:I7");
    assert_eq!(view["pivot"]["rows"], "Region");
    assert!(view["pivot"]["snapshot_digest"].is_null());
    let rows = view["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|cell| cell["value"].clone())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        json!(rows),
        json!([
            ["Sum of Sales", "Column Labels", null, null],
            ["Row Labels", "Fig", "Rose", "Grand Total"],
            ["East", 10.0, 11.0, 21.0],
            ["South", null, 7.0, 7.0],
            ["West", 24.0, 22.0, 46.0],
            ["Grand Total", 34.0, 40.0, 74.0]
        ])
    );
    doc.edit(&[cell("C3", "=10*4")]).unwrap();
    assert_eq!(read(&doc), view);
    doc.edit(&[refresh()]).unwrap();
    assert_eq!(read(&doc)["rows"][5][3]["value"], 104.0);
    assert_eq!(
        doc.sheet_range("sheet-1", "K1").unwrap()["rows"][0][0]["value"],
        104.0
    );
    let mut patch = set();
    patch["columns"] = json!("");
    patch["at"] = json!("K4");
    doc.edit(&[patch]).unwrap();
    assert_eq!(read(&doc)["pivot"]["output_range"], "K4:L8");
    assert!(read(&doc)["pivot"]["columns"].is_null());
    assert!(doc.sheet_range("sheet-1", "F2").unwrap()["rows"][0][0].is_null());
    doc.edit(&[remove()]).unwrap();
    assert!(doc.sheet_pivot("sheet-1", "sales").is_err());
    assert_eq!(
        doc.sheet_range("sheet-1", "C3").unwrap()["rows"][0][0]["value"],
        40.0
    );
}

#[test]
fn ownership_protects_blank_slots_new_spills_and_existing_content() {
    let mut doc = sales();
    doc.edit(&[cell("F2", "=SEQUENCE(2,4)")]).unwrap();
    assert!(doc.edit(&[add()]).is_err());
    doc.edit(&[cell("F2", ""), add()]).unwrap();
    let before = read(&doc);
    for change in [
        cell("G5", ""),
        json!({"op":"set_range","sheet":"sheet-1","start":"E5","values":[[1,2]]}),
        json!({"op":"clear_range","sheet":"sheet-1","range":"E5:G5"}),
        json!({"op":"add_table","sheet":"sheet-1","id":"blocked","range":"F5:G7"}),
    ] {
        assert!(doc.edit(&[change]).is_err());
    }
    doc.edit(&[cell("E5", "=SEQUENCE(1,3)")]).unwrap();
    assert_eq!(
        doc.sheet_range("sheet-1", "E5").unwrap()["rows"][0][0]["error"],
        "#SPILL!"
    );
    assert_eq!(read(&doc), before);
    doc.edit(&[remove()]).unwrap();
    assert_eq!(
        doc.sheet_range("sheet-1", "G5").unwrap()["rows"][0][0]["spill_from"],
        "E5"
    );
}

#[test]
fn typed_errors_aggregator_modes_and_literal_group_labels() {
    let mut doc = sales();
    doc.edit(&[cell("A4", "'=West"), cell("C4", "=1/0"), add()])
        .unwrap();
    let view = read(&doc);
    assert!(
        view["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0]["value"] == "=West" && row[1]["error"] == "#DIV/0!")
    );
    for (function, total) in [
        ("count", 6.0),
        ("count-numbers", 5.0),
        ("distinct-count", 5.0),
    ] {
        let mut patch = set();
        patch["function"] = json!(function);
        doc.edit(&[patch]).unwrap();
        let view = read(&doc);
        assert_eq!(
            view["rows"].as_array().unwrap().last().unwrap()[3]["value"],
            total
        );
    }
    doc.edit(&[cell("C4", "24")]).unwrap();
    for (function, total) in [
        ("average", 74.0 / 6.0),
        ("min", 7.0),
        ("max", 24.0),
        ("product", 2217600.0),
    ] {
        let mut patch = set();
        patch["function"] = json!(function);
        doc.edit(&[patch]).unwrap();
        let view = read(&doc);
        assert_eq!(
            view["rows"].as_array().unwrap().last().unwrap()[3]["value"],
            total
        );
    }
}

#[test]
fn stale_snapshot_reopens_and_deletes_without_rebinding_missing_fields() {
    let mut doc = sales();
    doc.edit(&[add(), cell("C1", "Amount")]).unwrap();
    let state = read(&doc);
    assert!(
        doc.edit(&[refresh()])
            .unwrap_err()
            .contains("missing text header")
    );
    let saved = serde_json::to_value(&doc).unwrap();
    let restored = serde_json::from_value::<Document>(saved.clone()).unwrap();
    assert_eq!(state, read(&restored));
    for address in ["G5", "I7"] {
        let mut tampered = saved.clone();
        tampered["docs"]["sheets"][0]["cells"][address] = json!("outside edit");
        assert!(serde_json::from_value::<Document>(tampered).is_err());
    }
    let path = std::env::temp_dir().join(format!("liris-pivot-tests-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let project = ProjectFile::new(path.join("book.json"));
    project.create(restored).unwrap();
    let update = ProjectEdit::Batch(EditBatch::try_from(vec![remove()]).unwrap());
    project.update(Some(0), update).unwrap();
    let undone = project.update(Some(1), ProjectEdit::Undo).unwrap();
    assert_eq!(read(&undone.document), state);
    let redone = project.update(Some(2), ProjectEdit::Redo).unwrap();
    assert!(redone.document.sheet_pivot("sheet-1", "sales").is_err());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn collision_and_recalculation_work_are_bounded_and_atomic() {
    let mut doc = sales();
    doc.edit(&[add(), cell("K1", "guard")]).unwrap();
    let before = doc.inspect();
    for at in ["K1", "D3", "IV65536"] {
        let mut patch = set();
        patch["at"] = json!(at);
        assert!(doc.edit(&[patch]).is_err());
        assert_eq!(doc.inspect(), before);
    }
    let changes = (0..17)
        .flat_map(|_| [cell("C3", "30"), refresh()])
        .collect::<Vec<_>>();
    assert!(
        doc.edit(&changes)
            .unwrap_err()
            .contains("16 intermediate grid recalculations")
    );
    assert_eq!(doc.inspect(), before);
}
