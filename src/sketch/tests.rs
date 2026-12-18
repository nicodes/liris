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

fn array_detail(action: Value) -> Value {
    edit(json!({"action":"detail","edit":action}))
}

fn sketch_array_shapes(doc: &Document, id: &str) -> Vec<Value> {
    doc.sketch_state().unwrap()["resolved_details"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["kind"] == "array" && record["id"] == id)
        .unwrap()["shapes"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn sketch_array_follows_sources_with_units_and_protects_locked_output() {
    let mut doc = Document::new_sketch(SketchUnit::Centimetres).unwrap();
    doc.edit(&[
        edit(json!({"action":"add_layer","id":"template","name":"Template"})),
        edit(json!({"action":"set_layer","id":"template","visible":false})),
        edit(json!({"action":"add_dimension","id":"radius","value":0.2})),
        add_entity("hole","template",json!({"kind":"circle","center":[0,0],"radius":{"dimension":"radius"}})),
        array_detail(json!({"action":"set_block","id":"bore","spec":{"name":"Bore","base":[0,0],"members":["hole"]}})),
        array_detail(json!({"action":"set_array","id":"grid","spec":{"block":"bore","layer":"drawing","at":[1,2],
            "pattern":{"kind":"rectangular","rows":1,"columns":3,"row_spacing":0,"column_spacing":-2}}})),
    ]).unwrap();
    let draw = sketch_array_shapes(&doc, "grid");
    assert_eq!(
        draw.iter()
            .map(|shape| shape["center"].clone())
            .collect::<Vec<_>>(),
        vec![
            json!([10.0, 20.0]),
            json!([-10.0, 20.0]),
            json!([-30.0, 20.0])
        ]
    );
    assert_eq!(draw[0]["radius"], 2.0);
    assert_eq!(
        doc.sketch_state().unwrap()["details"]["arrays"][0]["spec"]["pattern"]["column_spacing"],
        -20.0
    );
    let before = doc.sketch_state().unwrap();
    assert!(
        doc.edit(&[edit(json!({"action":"remove","kind":"entity","id":"hole"}))])
            .is_err()
    );
    assert!(
        doc.edit(&[array_detail(
            json!({"action":"remove_detail","kind":"block","id":"bore"})
        )])
        .is_err()
    );
    assert_eq!(doc.sketch_state().unwrap(), before);
    doc.edit(&[edit(
        json!({"action":"set_layer","id":"drawing","locked":true}),
    )])
    .unwrap();
    let change = edit(json!({"action":"set_dimension","id":"radius","value":0.25}));
    assert!(
        doc.edit(std::slice::from_ref(&change))
            .unwrap_err()
            .contains("locked")
    );
    assert!(
        doc.edit(&[array_detail(
            json!({"action":"remove_detail","kind":"array","id":"grid"})
        )])
        .unwrap_err()
        .contains("locked")
    );
    doc.edit(&[
        edit(json!({"action":"set_layer","id":"drawing","locked":false})),
        change,
    ])
    .unwrap();
    assert_eq!(sketch_array_shapes(&doc, "grid")[0]["radius"], 2.5);
    let saved = serde_json::to_vec(&doc).unwrap();
    let reopened: Document = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        sketch_array_shapes(&reopened, "grid"),
        sketch_array_shapes(&doc, "grid")
    );
    assert!(
        reopened
            .export_sketch_svg()
            .unwrap()
            .contains("id=\"array-grid\"")
    );
    assert!(
        reopened.sketch_dxf_report().unwrap()["losses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|loss| loss.as_str().unwrap().contains("Associative sketch arrays"))
    );
    assert!(reopened.export_sketch_dxf(false).is_err());
    let dxf = reopened.export_sketch_dxf(true).unwrap();
    assert_eq!(
        std::str::from_utf8(&dxf)
            .unwrap()
            .lines()
            .filter(|line| line.trim() == "INSERT")
            .count(),
        3
    );
}

#[test]
fn sketch_array_polar_endpoints_rotation_and_invalid_patterns() {
    let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
    doc.edit(&[
        add_entity("segment","drawing",json!({"kind":"line","from":[0,0],"to":[5,0]})),
        array_detail(json!({"action":"set_block","id":"link","spec":{"name":"Link","base":[0,0],"members":["segment"]}})),
    ]).unwrap();
    let array = |pattern| {
        array_detail(json!({"action":"set_array","id":"arc","spec":{
            "block":"link","layer":"drawing","at":[20,0],"pattern":pattern,
        }}))
    };
    let polar = |count, sweep, rotate| json!({"kind":"polar","center":[0,0],"count":count,"sweep":sweep,"rotate":rotate});
    let near = |point: &Value, expected: [f64; 2]| {
        for (index, value) in expected.into_iter().enumerate() {
            assert!(
                (point[index].as_f64().unwrap() - value).abs() < 1e-8,
                "{point}"
            );
        }
    };
    doc.edit(&[array(polar(3, 90.0, true))]).unwrap();
    let shape = sketch_array_shapes(&doc, "arc");
    assert_eq!(shape.len(), 3);
    near(
        &shape[1]["from"],
        [20.0 / 2.0_f64.sqrt(), 20.0 / 2.0_f64.sqrt()],
    );
    near(&shape[2]["from"], [0.0, 20.0]);
    near(&shape[2]["to"], [0.0, 25.0]);
    doc.edit(&[array(polar(4, -360.0, false))]).unwrap();
    let shape = sketch_array_shapes(&doc, "arc");
    assert_eq!(shape.len(), 4);
    near(&shape[1]["from"], [0.0, -20.0]);
    near(&shape[1]["to"], [5.0, -20.0]);
    near(&shape[3]["from"], [0.0, 20.0]);
    for invalid in [
        polar(3, 0.0, true),
        polar(3, 361.0, true),
        polar(65, 180.0, true),
        json!({"kind":"rectangular","rows":3,"columns":1,"row_spacing":0,"column_spacing":0}),
    ] {
        assert!(doc.edit(&[array(invalid)]).is_err());
        assert_eq!(sketch_array_shapes(&doc, "arc"), shape);
    }
    for single in [
        polar(1, 90.0, true),
        json!({"kind":"rectangular","rows":1,"columns":1,"row_spacing":0,"column_spacing":0}),
    ] {
        doc.edit(&[array(single)]).unwrap();
        let shape = sketch_array_shapes(&doc, "arc");
        assert_eq!(shape.len(), 1);
        near(&shape[0]["from"], [20.0, 0.0]);
        near(&shape[0]["to"], [25.0, 0.0]);
    }
}
