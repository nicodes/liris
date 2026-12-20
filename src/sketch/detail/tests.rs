use serde_json::{Value, json};

use super::*;
use crate::Document;

fn edit(action: Value) -> Value {
    json!({"op":"edit_sketch","edit":action})
}

fn detail(action: Value) -> Value {
    edit(json!({"action":"detail","edit":action}))
}

fn specimen() -> Document {
    let mut doc = Document::new_sketch(SketchUnit::Millimetres).unwrap();
    doc.edit(&[
        edit(json!({"action":"add_layer","id":"template","name":"Block source"})),
        edit(json!({"action":"set_layer","id":"template","visible":false})),
        edit(json!({"action":"add_layer","id":"annotation","name":"Measurements","color":"#174981"})),
        edit(json!({"action":"add_dimension","id":"span","value":100})),
        edit(json!({"action":"add_dimension","id":"radius","value":4})),
        edit(json!({"action":"add_entity","id":"plate","layer":"drawing","geometry":{"kind":"rectangle","origin":[0,0],"width":{"dimension":"span"},"height":50}})),
        edit(json!({"action":"add_entity","id":"hole","layer":"template","geometry":{"kind":"circle","center":[0,0],"radius":{"dimension":"radius"}}})),
        detail(json!({"action":"set_block","id":"bore","spec":{"name":"Mounting bore","base":[0,0],"members":["hole"]}})),
        detail(json!({"action":"set_block_instance","id":"left","spec":{"block":"bore","layer":"drawing","at":{"entity":"plate","feature":"bottom-left","offset":[12,12]}}})),
        detail(json!({"action":"set_block_instance","id":"right","spec":{"block":"bore","layer":"drawing","at":{"entity":"plate","feature":"bottom-right","offset":[-12,12]}}})),
        detail(json!({"action":"set_hatch","id":"cut","spec":{"layer":"drawing","boundary":"plate","cutouts":[{"instance":"left","member":"hole"},{"instance":"right","member":"hole"}],"spacing":2,"angle":45}})),
        detail(json!({"action":"set_measurement","id":"span","spec":{"layer":"annotation","kind":"horizontal","from":{"entity":"plate","feature":"top-left"},"to":{"entity":"plate","feature":"top-right"},"offset":10}})),
        detail(json!({"action":"set_plot","spec":{"paper":"a4","landscape":true,"scale":2,"margin_mm":10,"title":"Mounting bracket (section)"}})),
    ]).unwrap();
    doc
}

fn marks(doc: &Document, kind: &str) -> Vec<Value> {
    doc.sketch_state().unwrap()["resolved_details"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|mark| mark["kind"] == kind)
        .cloned()
        .collect()
}

fn check_hatch(doc: &Document, core: [[f64; 2]; 2], radius: f64) {
    let cut = marks(doc, "hatch");
    let lines = cut[0]["shapes"].as_array().unwrap();
    assert!(lines.len() > 30);
    let mut closest = f64::INFINITY;
    for line in lines {
        let a: [f64; 2] = serde_json::from_value(line["from"].clone()).unwrap();
        let b: [f64; 2] = serde_json::from_value(line["to"].clone()).unwrap();
        for centre in core {
            let axis = [b[0] - a[0], b[1] - a[1]];
            let relative = [centre[0] - a[0], centre[1] - a[1]];
            let t = ((relative[0] * axis[0] + relative[1] * axis[1])
                / (axis[0] * axis[0] + axis[1] * axis[1]))
                .clamp(0.0, 1.0);
            let gap = (relative[0] - axis[0] * t).hypot(relative[1] - axis[1] * t);
            closest = closest.min(gap);
            assert!(
                gap >= radius - 1e-10,
                "hatch stroke inside the bore at {centre:?}"
            );
        }
    }
    assert!((closest - radius).abs() < 1e-10);
}

#[test]
fn hatch_and_instances_follow_shared_source_and_measurement_endpoints() {
    let mut doc = specimen();
    check_hatch(&doc, [[12.0, 12.0], [88.0, 12.0]], 4.0);
    let annotation = marks(&doc, "measurement");
    let shapes = annotation[0]["shapes"].as_array().unwrap();
    assert_eq!(shapes.len(), 6);
    assert_eq!(shapes[1]["filled"], true);
    assert_eq!(shapes[5]["text"], "100 mm");
    doc.edit(&[
        edit(json!({"action":"set_dimension","id":"radius","value":6})),
        edit(json!({"action":"set_dimension","id":"span","value":130})),
    ])
    .unwrap();
    let instances = marks(&doc, "instance");
    assert_eq!(instances[0]["shapes"][0]["radius"], 6.0);
    assert_eq!(instances[1]["shapes"][0]["center"], json!([118.0, 12.0]));
    check_hatch(&doc, [[12.0, 12.0], [118.0, 12.0]], 6.0);
    assert_eq!(marks(&doc, "measurement")[0]["shapes"][5]["text"], "130 mm");
    let stored = serde_json::to_vec(&doc).unwrap();
    let reopened: Document = serde_json::from_slice(&stored).unwrap();
    assert_eq!(
        reopened.sketch_state().unwrap(),
        doc.sketch_state().unwrap()
    );
    assert_eq!(
        reopened.export_sketch_plot_pdf().unwrap(),
        doc.export_sketch_plot_pdf().unwrap()
    );
}

#[test]
fn svg_and_pdf_preserve_paper_size_and_two_to_one_reduction() {
    let doc = specimen();
    let info = doc.sketch_plot_info().unwrap();
    assert_eq!(info["paper_mm"], json!([297.0, 210.0]));
    assert_eq!(info["sheet"]["scale"], 2.0);
    let svg = doc.export_sketch_plot_svg().unwrap();
    let dom = roxmltree::Document::parse(&svg).unwrap();
    assert_eq!(dom.root_element().attribute("width"), Some("297mm"));
    assert_eq!(dom.root_element().attribute("height"), Some("210mm"));
    let circles = dom
        .descendants()
        .filter(|node| node.has_tag_name("circle"))
        .collect::<Vec<_>>();
    assert_eq!(circles.len(), 2);
    assert_eq!(circles[0].attribute("r"), Some("2"));
    let coord = |i: usize| circles[i].attribute("cx").unwrap().parse::<f64>().unwrap();
    assert_eq!(coord(1) - coord(0), 38.0);
    let pdf = doc.export_sketch_plot_pdf().unwrap();
    let input = String::from_utf8_lossy(&pdf);
    let numbers = input
        .split_once("/MediaBox [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0
        .split_ascii_whitespace()
        .map(|value| value.parse::<f64>().unwrap())
        .collect::<Vec<_>>();
    assert!((numbers[2] * 25.4 / 72.0 - 297.0).abs() < 1e-7);
    assert!((numbers[3] * 25.4 / 72.0 - 210.0).abs() < 1e-7);
    assert!(input.contains("(100 mm) Tj"));
    assert!(input.contains("(Mounting bracket \\(section\\)) Tj"));
}

#[test]
fn unsupported_geometry_budget_and_fit_fail_without_silently_editing() {
    let mut doc = specimen();
    let baseline = serde_json::to_vec(&doc).unwrap();
    let rejected = [
        detail(json!({"action":"remove_detail","kind":"block","id":"bore"})),
        detail(
            json!({"action":"set_hatch","id":"cut","spec":{"layer":"drawing","boundary":"plate","spacing":0.000001}}),
        ),
        detail(
            json!({"action":"set_measurement","id":"span","spec":{"layer":"annotation","from":[0,0],"to":[0,8],"kind":"horizontal","offset":5}}),
        ),
        detail(json!({"action":"set_plot","spec":{"paper":"a4","scale":0}})),
    ];
    for edit in rejected {
        assert!(doc.edit(&[edit]).is_err());
        assert_eq!(serde_json::to_vec(&doc).unwrap(), baseline);
    }
    doc.edit(&[edit(
        json!({"action":"set_dimension","id":"span","value":600}),
    )])
    .unwrap();
    assert!(
        doc.export_sketch_plot_pdf()
            .unwrap_err()
            .contains("does not fit")
    );
}

fn radial_drawing() -> Document {
    let mut drawing = Document::new_sketch(SketchUnit::Centimetres).unwrap();
    drawing
        .edit(&[
            edit(json!({"action":"add_layer","id":"labels","name":"Circle callouts"})),
            edit(json!({"action":"add_entity","id":"bore","layer":"drawing","geometry":{
                "kind":"circle","center":[3.1,0.5],"radius":0.35
            }})),
            detail(json!({"action":"set_radial_measurement","id":"rim","spec":{
                "layer":"labels","circle":"bore","kind":"radius","angle":0,"leader":0.8,"precision":3
            }})),
            detail(json!({"action":"set_radial_measurement","id":"size","spec":{
                "layer":"labels","circle":"bore","kind":"diameter","angle":180,"leader":0.8,"precision":3
            }})),
        ])
        .unwrap();
    drawing
}

#[test]
fn radial_labels_reopen_and_follow_their_circle_in_physical_units() {
    let document = radial_drawing();
    let input = serde_json::to_string(&document).unwrap();
    let mut document: Document = serde_json::from_str(&input).unwrap();
    let state = document.sketch_state().unwrap();
    assert_eq!(state["radial_values_mm"], json!({"rim":3.5,"size":7.0}));
    assert_eq!(
        state["details"]["radial_measurements"][0]["spec"]["leader"],
        8.0
    );
    let shapes = marks(&document, "radial");
    assert_eq!(
        shapes[0]["shapes"][0],
        json!({"kind":"line","from":[34.5,5.0],"to":[42.5,5.0]})
    );
    assert_eq!(shapes[0]["shapes"][1]["points"][0], json!([34.5, 5.0]));
    assert_eq!(shapes[0]["shapes"][3]["text"], "R 0.35 cm");
    assert_eq!(shapes[1]["shapes"][4]["text"], "DIA 0.7 cm");

    document
        .edit(&[
            edit(json!({"action":"set_unit","unit":"mm"})),
            edit(json!({"action":"set_entity","id":"bore","geometry":{
                "kind":"circle","center":[23,9],"radius":7
            }})),
        ])
        .unwrap();
    assert_eq!(
        document.sketch_state().unwrap()["radial_values_mm"],
        json!({"rim":7.0,"size":14.0})
    );
    assert_eq!(
        marks(&document, "radial")[0]["shapes"][0]["from"],
        json!([30.0, 9.0])
    );
    let svg = document.export_sketch_svg().unwrap();
    assert!(svg.contains("R 7 mm") && svg.contains("DIA 14 mm"));
    let report = document.sketch_dxf_report().unwrap();
    assert_eq!(report["requires_allow_loss"], true);
    assert!(
        report["losses"]
            .to_string()
            .contains("omits 2 associative circle")
    );
    assert!(
        document
            .export_sketch_dxf(false)
            .unwrap_err()
            .contains("radius or diameter")
    );
    let dxf = String::from_utf8(document.export_sketch_dxf(true).unwrap()).unwrap();
    assert!(dxf.contains("CIRCLE") && !dxf.contains("DIA 14 mm"));
}

#[test]
fn radial_dependencies_and_lock_guards_are_atomic() {
    let mut drawing = radial_drawing();
    let saved = drawing.sketch_state().unwrap();
    let remove = edit(json!({"action":"remove","kind":"entity","id":"bore"}));
    let swap = edit(
        json!({"action":"set_entity","id":"bore","geometry":{"kind":"line","from":[0,0],"to":[1,1]}}),
    );
    for kind in [remove.clone(), swap] {
        assert!(
            drawing
                .edit(&[kind])
                .unwrap_err()
                .contains("requires circle")
        );
        assert_eq!(drawing.sketch_state().unwrap(), saved);
    }
    drawing
        .edit(&[edit(
            json!({"action":"set_layer","id":"labels","locked":true}),
        )])
        .unwrap();
    // Unit changes affect wording while respecting physical leader geometry.
    drawing
        .edit(&[edit(json!({"action":"set_unit","unit":"in"}))])
        .unwrap();
    assert_eq!(
        drawing.sketch_state().unwrap()["radial_values_mm"],
        json!({"rim":3.5,"size":7.0})
    );
    let update = edit(json!({"action":"set_entity","id":"bore","geometry":{
        "kind":"circle","center":[2,2],"radius":1
    }}));
    assert!(
        drawing
            .edit(&[update])
            .unwrap_err()
            .contains("locked layer")
    );
    let remove_radius = detail(json!({"action":"remove_detail","id":"rim","kind":"radial"}));
    assert!(
        drawing
            .edit(std::slice::from_ref(&remove_radius))
            .unwrap_err()
            .contains("locked")
    );
    drawing
        .edit(&[
            edit(json!({"action":"set_layer","id":"labels","locked":false})),
            remove_radius,
            detail(json!({"action":"remove_detail","id":"size","kind":"radial"})),
            remove,
        ])
        .unwrap();
    let state = drawing.sketch_state().unwrap();
    assert_eq!(state["entities"].as_array().unwrap().len(), 0);
    assert!(state.get("radial_values_mm").is_none());
}
