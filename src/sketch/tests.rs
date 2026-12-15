use serde_json::json;

use super::*;

fn edit(action: Value) -> Value {
    json!({"op":"edit_sketch","edit":action})
}

fn add_entity(id: &str, layer: &str, geometry: Value) -> Value {
    edit(json!({"action":"add_entity","id":id,"layer":layer,"geometry":geometry}))
}

fn bracket() -> Document {
    let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
    doc.edit(&[
        edit(json!({"action":"set_layer","id":"drawing","name":"Bracket & outline"})),
        edit(json!({"action":"add_layer","id":"holes","name":"Mounting holes","color":"#087d78"})),
        edit(json!({"action":"add_dimension","id":"width","name":"Bracket width","value":80})),
        edit(json!({"action":"add_dimension","id":"edge","name":"Hole inset","value":8})),
        edit(json!({"action":"add_dimension","id":"diameter","name":"Hole diameter","value":6})),
        add_entity("right-hole", "holes", json!({
            "kind":"circle","center":{"entity":"body","feature":"bottom-right","offset":[
                {"dimension":"edge","scale":-1},{"dimension":"edge"}]},
            "radius":{"dimension":"diameter","scale":0.5}
        })),
        add_entity("body", "drawing", json!({
            "kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45
        })),
        add_entity("left-hole", "holes", json!({
            "kind":"circle","center":{"entity":"body","feature":"bottom-left","offset":[
                {"dimension":"edge"},{"dimension":"edge"}]},"radius":{"dimension":"diameter","scale":0.5}
        })),
        add_entity("centreline", "drawing", json!({
            "kind":"line","from":{"entity":"left-hole","feature":"center"},
            "to":{"entity":"right-hole","feature":"center"}
        })),
    ]).unwrap();
    doc
}

fn geometry(doc: &Document, id: &str) -> Value {
    doc.sketch_state().unwrap()["resolved"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap()["geometry"]
        .clone()
}

#[test]
fn bracket_dimensions_recompute_associative_snaps_through_multiple_entities() {
    let mut doc = bracket();
    assert_eq!(geometry(&doc, "right-hole")["center"], json!([72.0, 8.0]));
    assert_eq!(geometry(&doc, "left-hole")["center"], json!([8.0, 8.0]));
    assert_eq!(geometry(&doc, "right-hole")["radius"], 3.0);
    assert_eq!(
        doc.sketch_snap(80.1, 0.1, 0.4).unwrap()["snap"]["feature"],
        "bottom-right"
    );
    assert!(doc.sketch_snap(200.0, 0.0, 0.4).unwrap()["snap"].is_null());
    doc.edit(&[edit(
        json!({"action":"set_dimension","id":"width","value":96}),
    )])
    .unwrap();
    assert_eq!(geometry(&doc, "body")["width"], 96.0);
    assert_eq!(geometry(&doc, "right-hole")["center"], json!([88.0, 8.0]));
    assert_eq!(geometry(&doc, "centreline")["to"], json!([88.0, 8.0]));
    let bytes = serde_json::to_vec(&doc).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("\"resolved\""));
    let reopened: Document = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        reopened.sketch_state().unwrap(),
        doc.sketch_state().unwrap()
    );
    let svg = reopened.export_sketch_svg().unwrap();
    let parsed = roxmltree::Document::parse(&svg).unwrap();
    let root = parsed.root_element();
    let width = root
        .attribute("width")
        .unwrap()
        .strip_suffix("mm")
        .unwrap()
        .parse::<f64>()
        .unwrap();
    let view_width = root
        .attribute("viewBox")
        .unwrap()
        .split_ascii_whitespace()
        .nth(2)
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert_eq!(width, view_width);
    assert_eq!(
        root.children()
            .find(|item| item.attribute("id") == Some("layer-drawing"))
            .unwrap()
            .children()
            .find(|item| item.has_tag_name("title"))
            .unwrap()
            .text(),
        Some("Bracket & outline")
    );
    let hole = root
        .descendants()
        .find(|item| item.attribute("id") == Some("entity-right-hole"))
        .unwrap();
    assert_eq!(hole.attribute("cx"), Some("88"));
    assert_eq!(hole.attribute("cy"), Some("-8"));
}

#[test]
fn physical_units_and_hidden_layers_only_change_view_and_snap_discovery() {
    let mut doc = bracket();
    let before = doc.export_sketch_svg().unwrap();
    doc.edit(&[edit(json!({"action":"set_unit","unit":"in"}))])
        .unwrap();
    assert_eq!(doc.export_sketch_svg().unwrap(), before);
    assert_eq!(
        doc.sketch_snap(72.0 / 25.4, 8.0 / 25.4, 0.01).unwrap()["snap"]["entity"],
        "right-hole"
    );
    doc.edit(&[
        edit(json!({"action":"set_dimension","id":"width","value":4})),
        edit(json!({"action":"set_layer","id":"holes","visible":false})),
    ])
    .unwrap();
    assert_eq!(geometry(&doc, "body")["width"], 101.6);
    assert_eq!(geometry(&doc, "centreline")["to"], json!([93.6, 8.0]));
    assert!(doc.sketch_snap(93.6 / 25.4, 11.0 / 25.4, 0.001).unwrap()["snap"].is_null());
    assert!(
        doc.export_sketch_svg()
            .unwrap()
            .contains("id=\"layer-holes\" stroke=\"#087d78\" display=\"none\"")
    );
}

#[test]
fn invalid_constraints_and_locked_dependents_reject_entire_batches() {
    let mut doc = bracket();
    let baseline = serde_json::to_vec(&doc).unwrap();
    for (bad, expected) in [
        (
            edit(json!({"action":"set_dimension","id":"width","value":16})),
            "line endpoints must be distinct",
        ),
        (
            edit(json!({"action":"set_dimension","id":"width","value":0})),
            "sketch length",
        ),
        (
            edit(json!({"action":"remove","kind":"dimension","id":"edge"})),
            "unknown sketch dimension",
        ),
        (
            edit(json!({"action":"remove","kind":"entity","id":"body"})),
            "unknown snap entity",
        ),
        (
            edit(
                json!({"action":"set_entity","id":"body","geometry":{"kind":"rectangle",
            "origin":{"entity":"right-hole","feature":"center"},"width":80,"height":45}}),
            ),
            "circular snap",
        ),
        (
            edit(
                json!({"action":"set_entity","id":"body","geometry":{"kind":"circle","center":[0,0],"radius":8}}),
            ),
            "snap feature",
        ),
    ] {
        let err = doc
            .edit(&[
                edit(json!({"action":"set_layer","id":"holes","name":"Pending rename"})),
                bad,
            ])
            .unwrap_err();
        assert!(err.contains(expected), "{err}");
        assert_eq!(serde_json::to_vec(&doc).unwrap(), baseline);
    }
    doc.edit(&[edit(
        json!({"action":"set_layer","id":"holes","locked":true}),
    )])
    .unwrap();
    let locked = serde_json::to_vec(&doc).unwrap();
    assert!(
        doc.edit(&[edit(
            json!({"action":"set_dimension","id":"width","value":96})
        )])
        .unwrap_err()
        .contains("locked layer")
    );
    assert_eq!(serde_json::to_vec(&doc).unwrap(), locked);
    doc.edit(&[
        edit(json!({"action":"set_layer","id":"holes","locked":false})),
        edit(json!({"action":"set_dimension","id":"width","value":96})),
    ])
    .unwrap();
    assert_eq!(geometry(&doc, "right-hole")["center"], json!([88.0, 8.0]));
    let mut corrupted = serde_json::to_value(&doc).unwrap();
    corrupted["sketch"]["dimensions"][0]["value_mm"] = json!(16);
    assert!(serde_json::from_value::<Document>(corrupted).is_err());
}

#[test]
fn rejects_deep_dependency_chains_independent_of_entity_order() {
    let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
    let mut edits = vec![add_entity(
        "item0",
        "drawing",
        json!({"kind":"circle","center":[0,0],"radius":1}),
    )];
    for index in 1..=MAX_DEPENDENCY_DEPTH {
        edits.push(add_entity(&format!("item{index}"), "drawing", json!({
            "kind":"circle","center":{"entity":format!("item{}",index-1),"feature":"east"},"radius":1
        })));
    }
    let error = doc.edit(&edits).unwrap_err();
    assert!(error.contains("dependency depth"), "{error}");
    edits.reverse();
    let error = doc.edit(&edits).unwrap_err();
    assert!(error.contains("dependency depth"), "{error}");
    assert_eq!(doc.sketch_state().unwrap()["entities"], json!([]));
}

#[test]
fn a_document_without_drafting_round_trips_unchanged() {
    let doc = Document::new(320, 240).unwrap();
    let state = serde_json::to_value(&doc).unwrap();
    assert!(state.get("sketch").is_none());
    let reopened: Document = serde_json::from_value(state.clone()).unwrap();
    assert_eq!(serde_json::to_value(&reopened).unwrap(), state);
    assert!(reopened.sketch_state().is_err());
}
