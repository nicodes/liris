use serde_json::json;

use super::*;
use crate::{EditBatch, ProjectEdit, ProjectError, ProjectFile};

fn blank() -> Document {
    let mut doc = Document::new(32, 32).unwrap();
    doc.edit(&[json!({"op":"add_sheet","id":"s","name":"Chart sheet"})])
        .unwrap();
    doc
}

fn labelled() -> Document {
    let mut doc = blank();
    doc.edit(&[
        json!({"op":"set_range","sheet":"s","start":"A1","values":[
            ["Month","Sales","Costs"],["Jan",1,2],["Mar",null,"=1/0"],["Jun",4,"late"]
        ]}),
        json!({"op":"add_chart","sheet":"s","id":"performance","range":"$C$4:$A$1"}),
    ])
    .unwrap();
    doc
}

#[test]
fn labelled_sources_infer_live_headers_and_transpose_without_reinferring() {
    let mut doc = labelled();
    let value = doc.sheet_chart("s", "performance").unwrap();
    assert_eq!(
        value["chart"],
        json!({
            "id":"performance","range":"A1:C4","kind":"column","by":"columns",
            "title":"","legend":"bottom","header_row":true,"header_column":true,
        })
    );
    assert_eq!(value["categories"], json!(["Jan", "Mar", "Jun"]));
    assert_eq!(
        value["series"],
        json!([
            {"name":"Sales","values":[1.0,null,4.0]}, {"name":"Costs","values":[2.0,null,null]}
        ])
    );
    doc.edit(&[
        json!({"op":"set_cell","sheet":"s","cell":"B1","input":"123"}),
        json!({"op":"set_chart","sheet":"s","id":"performance","by":"rows","legend":"none","title":"Monitoring"}),
    ]).unwrap();
    let rows = doc.sheet_chart("s", "performance").unwrap();
    assert_eq!(rows["categories"], json!(["123", "Costs"]));
    assert_eq!(
        rows["series"][1],
        json!({"name":"Mar","values":[null,null]})
    );
    assert_eq!(rows["chart"]["header_row"], true);
    assert_eq!(
        doc.inspect()["docs"]["sheets"][0]["charts"][0],
        rows["chart"]
    );
    assert!(
        doc.inspect()["docs"]["sheets"][0]["charts"][0]
            .get("series")
            .is_none()
    );
    doc.edit(&[
        json!({"op":"set_chart","sheet":"s","id":"performance","title":"","range":"B2:C4","header_column":false}),
    ]).unwrap();
    assert_eq!(
        doc.sheet_chart("s", "performance").unwrap()["chart"]["title"],
        ""
    );
}

#[test]
fn numeric_rows_and_spills_stay_live_after_edits_and_clears() {
    let mut doc = blank();
    doc.edit(&[
        json!({"op":"set_cell","sheet":"s","cell":"A1","input":"=SEQUENCE(1,4,3,2)"}),
        json!({"op":"add_chart","sheet":"s","id":"line","kind":"line","range":"A1:D1"}),
    ])
    .unwrap();
    let first = doc.sheet_chart("s", "line").unwrap();
    assert_eq!(first["chart"]["by"], "rows");
    assert_eq!(first["chart"]["header_column"], false);
    assert_eq!(first["series"][0]["values"], json!([3.0, 5.0, 7.0, 9.0]));
    doc.edit(&[json!({"op":"set_cell","sheet":"s","cell":"A1","input":"=SEQUENCE(1,4,9,-2)"})])
        .unwrap();
    assert_eq!(
        doc.sheet_chart("s", "line").unwrap()["series"][0]["values"],
        json!([9.0, 7.0, 5.0, 3.0])
    );
    doc.edit(&[json!({"op":"clear_range","sheet":"s","range":"A1:D1"})])
        .unwrap();
    let empty = doc.sheet_chart("s", "line").unwrap();
    assert_eq!(empty["chart"], first["chart"]);
    assert_eq!(
        empty["series"][0]["values"],
        json!([null, null, null, null])
    );

    doc.edit(&[
        json!({"op":"set_range","sheet":"s","start":"A1","values":[[null,2000,2001],[5,1,2],[6,3,4]]}),
        json!({"op":"add_chart","sheet":"s","id":"blank_corner","range":"A1:C3"}),
    ]).unwrap();
    let numeric_labels = doc.sheet_chart("s", "blank_corner").unwrap();
    assert_eq!(numeric_labels["categories"], json!(["5", "6"]));
    assert_eq!(
        numeric_labels["series"][0],
        json!({"name":"2000","values":[1.0,3.0]})
    );
}

#[test]
fn svg_escapes_text_and_stays_finite_for_extreme_values() {
    let mut doc = blank();
    let unsafe_text = "</title><script>alert('x')</script>&<";
    doc.edit(&[
        json!({"op":"set_range","sheet":"s","start":"A1","values":[["label",unsafe_text],["North",f64::MAX],["bad",null],["South",-f64::MAX]]}),
        json!({"op":"add_chart","sheet":"s","id":"p","range":"A1:B4","title":unsafe_text}),
    ]).unwrap();
    for kind in ["column", "bar", "line", "area"] {
        doc.edit(&[json!({"op":"set_chart","sheet":"s","id":"p","kind":kind})])
            .unwrap();
        let svg = String::from_utf8(doc.export_sheet_chart("s", "p").unwrap()).unwrap();
        let parsed = roxmltree::Document::parse(&svg).unwrap();
        assert_eq!(
            parsed.root_element().attribute("viewBox"),
            Some("0 0 800 480")
        );
        assert!(!svg.contains("<script>"));
        assert!(!svg.contains("NaN"));
        assert!(!svg.contains("Infinity"));
        assert!(svg.contains("&lt;/title&gt;&lt;script&gt;"));
        if matches!(kind, "line" | "area") {
            assert_eq!(
                parsed
                    .descendants()
                    .filter(|node| node.has_tag_name("circle"))
                    .count(),
                2
            );
            assert!(!svg.contains("stroke-width=\"2.5\""));
        }
    }
    let mut doc = blank();
    let label = "é".repeat(240);
    doc.edit(&[
        json!({"op":"set_range","sheet":"s","start":"A1","values":[["Label","Count"],[label,0]]}),
        json!({"op":"add_chart","sheet":"s","id":"c","range":"A1:B2"}),
    ])
    .unwrap();
    let value = doc.sheet_chart("s", "c").unwrap();
    assert_eq!(
        value["categories"][0].as_str().unwrap().chars().count(),
        GRID_MAX_CHART_LABEL_CHARS
    );
}

#[test]
fn limits_validate_on_edit_and_saved_project_load() {
    let mut doc = labelled();
    let before = doc.inspect();
    for invalid in [
        json!({"op":"add_chart","sheet":"s","id":"performance","range":"A1"}),
        json!({"op":"add_chart","sheet":"s","id":"too-wide","range":"A1:P5"}),
        json!({"op":"add_chart","sheet":"s","id":"too-long","range":"A1:A130","by":"columns"}),
        json!({"op":"add_chart","sheet":"s","id":"no-data","range":"A1","header_row":true}),
        json!({"op":"set_chart","sheet":"s","id":"performance","title":"bad\nline"}),
        json!({"op":"set_chart","sheet":"s","id":"performance","title":"é".repeat(129)}),
        json!({"op":"set_chart","sheet":"s","id":"performance","header_column":null}),
        json!({"op":"set_chart","sheet":"s","id":"performance"}),
    ] {
        assert!(doc.edit(&[invalid]).is_err());
        assert_eq!(doc.inspect(), before);
    }
    let saved = serde_json::to_value(&doc).unwrap();
    for (field, bad) in [
        ("range", json!("a1:c4")),
        ("legend", json!("left")),
        ("extra", json!(true)),
    ] {
        let mut malformed = saved.clone();
        malformed["docs"]["sheets"][0]["charts"][0][field] = bad;
        assert!(serde_json::from_value::<Document>(malformed).is_err());
    }
    let mut malformed = saved;
    let chart = malformed["docs"]["sheets"][0]["charts"][0].clone();
    malformed["docs"]["sheets"][0]["charts"] = json!(vec![chart; GRID_MAX_CHARTS + 1]);
    assert!(serde_json::from_value::<Document>(malformed).is_err());
}

#[test]
fn chart_revision_history_and_svg_write_do_not_clobber() {
    let doc = labelled();
    let path = std::env::temp_dir().join(format!("liris-chart-tests-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let file = ProjectFile::new(path.join("sheet.json"));
    let initial = file.create(doc).unwrap();
    let remove = || {
        ProjectEdit::Batch(
            EditBatch::try_from(vec![
                json!({"op":"remove_chart","sheet":"s","id":"performance"}),
            ])
            .unwrap(),
        )
    };
    let removed = file.update(Some(0), remove()).unwrap();
    assert!(removed.document.sheet_chart("s", "performance").is_err());
    assert!(matches!(
        file.update(Some(0), remove()),
        Err(ProjectError::Conflict { .. })
    ));
    let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
    let output = path.join("chart.svg");
    let written = undone
        .write_sheet_chart(&output, "s", "performance")
        .unwrap();
    let expected = initial
        .document
        .export_sheet_chart("s", "performance")
        .unwrap();
    assert_eq!(written, expected.len());
    assert_eq!(std::fs::read(&output).unwrap(), expected);
    assert!(matches!(
        undone.write_sheet_chart(&output, "s", "performance"),
        Err(ProjectError::AlreadyExists(_))
    ));
    assert!(
        file.update(Some(2), ProjectEdit::Redo)
            .unwrap()
            .document
            .sheet_chart("s", "performance")
            .is_err()
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn bounds_dirty_header_inference_only_and_rolls_back_atomically() {
    let mut doc = labelled();
    let state = doc.inspect();
    let edits = |rounds, explicit| {
        (0..rounds)
            .flat_map(|i| {
                let mut chart = json!({"op":"set_chart","sheet":"s","id":"performance",
                "range":if i%2==0 { "A1:C3" } else { "A1:C4" }});
                if explicit {
                    chart["header_row"] = json!(true);
                    chart["header_column"] = json!(true);
                }
                [
                    json!({"op":"set_cell","sheet":"s","cell":"B2","input":i.to_string()}),
                    chart,
                ]
            })
            .collect::<Vec<_>>()
    };
    assert!(
        doc.edit(&edits(17, false))
            .unwrap_err()
            .contains("16 intermediate grid recalculations")
    );
    assert_eq!(doc.inspect(), state);
    doc.edit(&edits(16, false)).unwrap();
    doc.edit(&edits(24, true)).unwrap();
    let many = edits(24, false)
        .into_iter()
        .skip(1)
        .step_by(2)
        .collect::<Vec<_>>();
    doc.edit(&many).unwrap();
}
