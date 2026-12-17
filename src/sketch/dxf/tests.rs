use super::*;

fn source() -> Document {
    let mut doc = Document::new_sketch(SketchUnit::Centimetres).unwrap();
    let changes = json!([
        {"op":"edit_sketch","edit":{"action":"add_layer","id":"template","name":"Template","color":"#789abc"}},
        {"op":"edit_sketch","edit":{"action":"set_layer","id":"template","visible":false,"locked":false}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"plate","layer":"drawing","geometry":{
            "kind":"rectangle","origin":[0,0],"width":10,"height":5
        }}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"hole","layer":"template","geometry":{
            "kind":"circle","center":[1,2],"radius":0.4
        }}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_block","id":"bore","spec":{
            "name":"Bore","base":[1,2],"members":["hole"]
        }}}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_block_instance","id":"left","spec":{
            "block":"bore","layer":"drawing","at":[1.5,1.5],"rotation":30,"scale":1.25
        }}}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_block_instance","id":"right","spec":{
            "block":"bore","layer":"drawing","at":[8.5,1.5]
        }}}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_hatch","id":"cut","spec":{
            "layer":"drawing","boundary":"plate","cutouts":[{"instance":"left","member":"hole"},{"instance":"right","member":"hole"}],"spacing":0.25,"angle":32
        }}}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_measurement","id":"width","spec":{
            "layer":"drawing","kind":"horizontal","from":[0,5],"to":[10,5],"offset":1
        }}}}
    ]);
    doc.edit(changes.as_array().unwrap()).unwrap();
    doc
}

#[test]
fn editable_round_trip_preserves_physical_units_and_detail_geometry() {
    let doc = source();
    let dxf = doc.export_sketch_dxf(false).unwrap();
    assert!(
        dxf.windows(18)
            .any(|part| part == b"$INSUNITS\r\n70\r\n5\r\n")
    );
    assert_eq!(dxf, doc.export_sketch_dxf(false).unwrap());
    let checked = SketchDxfImport::read(&dxf).unwrap();
    let report = checked.report();
    assert_eq!(report["unit"], "cm");
    assert_eq!(report["blocks"], 1);
    assert_eq!(report["instances"], 2);
    assert_eq!(report["hatches"], 1);
    assert_eq!(report["measurements"], 1);
    assert_eq!(report["requires_allow_loss"], false);
    let swapped = checked.into_document(false).unwrap();
    let states = [doc.sketch_state().unwrap(), swapped.sketch_state().unwrap()];
    let shapes = |state: &Value, kind: &str| {
        state["resolved_details"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|mark| mark["kind"] == kind)
            .map(|mark| mark["shapes"].clone())
            .collect::<Vec<_>>()
    };
    for kind in ["measurement", "instance"] {
        assert_eq!(shapes(&states[0], kind), shapes(&states[1], kind));
    }
    let a = shapes(&states[0], "hatch");
    let b = shapes(&states[1], "hatch");
    let [a, b] = [a[0].as_array().unwrap(), b[0].as_array().unwrap()];
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        for endpoint in ["from", "to"] {
            for axis in 0..2 {
                assert!(close(
                    a[endpoint][axis].as_f64().unwrap(),
                    b[endpoint][axis].as_f64().unwrap()
                ));
            }
        }
    }
    let again = SketchDxfImport::read(&swapped.export_sketch_dxf(false).unwrap())
        .unwrap()
        .report();
    assert_eq!(again["entities"], report["entities"]);
    assert_eq!(again["layers"], report["layers"]);
    let layers = states[1]["layers"].as_array().unwrap();
    let template = layers
        .iter()
        .find(|layer| layer["name"] == "Template")
        .unwrap();
    assert_eq!(template["color"], "#789abc");
    assert_eq!(template["visible"], false);
}

#[test]
fn import_refuses_unsupported_geometry_and_bounded_malformed_input() {
    let empty = "0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n";
    let unsupported = empty.replacen("0\nENDSEC", "0\nSPLINE\n5\n123\n0\nENDSEC", 1);
    assert!(
        SketchDxfImport::read(unsupported.as_bytes())
            .err()
            .unwrap()
            .contains("SPLINE")
    );
    let model_z = empty.replacen(
        "0\nENDSEC",
        "0\nCIRCLE\n10\n0\n20\n0\n30\n5\n40\n1\n0\nENDSEC",
        1,
    );
    assert!(
        SketchDxfImport::read(model_z.as_bytes())
            .err()
            .unwrap()
            .contains("model Z")
    );
    let unitless = SketchDxfImport::read(empty.as_bytes()).unwrap();
    assert_eq!(unitless.report()["requires_allow_loss"], true);
    assert!(unitless.into_document(false).is_err());
    assert!(
        SketchDxfImport::read(b"AutoCAD Binary DXF\r\n")
            .err()
            .unwrap()
            .contains("binary")
    );
    assert!(
        SketchDxfImport::read(&b"999\nx\n".repeat(MAX_PAIRS + 1))
            .err()
            .unwrap()
            .contains("group count")
    );
    assert!(
        SketchDxfImport::read(b"0\nSECTION\n2")
            .err()
            .unwrap()
            .contains("unpaired")
    );
}

#[test]
fn exported_drivers_and_plot_have_explicit_loss_diagnostics() {
    let mut doc = source();
    doc.edit(&[
        json!({"op":"edit_sketch","edit":{"action":"add_dimension","id":"width","value":10}}),
        json!({"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_plot","spec":{"paper":"a4","scale":2}}}}),
    ]).unwrap();
    let report = doc.sketch_dxf_report().unwrap();
    assert_eq!(report["requires_allow_loss"], true);
    assert_eq!(report["losses"].as_array().unwrap().len(), 2);
    assert!(doc.export_sketch_dxf(false).is_err());
    assert!(doc.export_sketch_dxf(true).is_ok());
}

#[test]
fn dwg_round_trip_is_editable_and_preserves_model_units_and_detail_counts() {
    let drawing = source();
    let bytes = drawing.export_sketch_dwg(true).unwrap();
    assert!(bytes.starts_with(b"AC1018"));
    let checked = SketchDxfImport::read_dwg(&bytes).unwrap();
    let report = checked.report();
    assert_eq!(report["unit"], "cm");
    assert_eq!(report["version"], "AC1018");
    assert_eq!(report["blocks"], 1);
    assert_eq!(report["instances"], 2);
    assert_eq!(report["hatches"], 1);
    assert_eq!(report["measurements"], 1);
    let restored = checked.into_document(true).unwrap();
    let marks = |doc: &Document, kind: &str| {
        doc.sketch_state().unwrap()["resolved_details"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|mark| mark["kind"] == kind)
            .map(|mark| mark["shapes"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        marks(&drawing, "measurement"),
        marks(&restored, "measurement")
    );
    assert_eq!(marks(&drawing, "instance"), marks(&restored, "instance"));
    let first = marks(&drawing, "hatch");
    let second = marks(&restored, "hatch");
    assert_eq!(first.len(), 1);
    let [a, b] = [first[0].as_array().unwrap(), second[0].as_array().unwrap()];
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        for key in ["from", "to"] {
            for axis in 0..2 {
                assert!(close(
                    a[key][axis].as_f64().unwrap(),
                    b[key][axis].as_f64().unwrap()
                ));
            }
        }
    }
    assert!(SketchDxfImport::read_dwg(&bytes[..100]).is_err());
    assert!(SketchDxfImport::read_dwg(b"AC1021").is_err());
    assert!(SketchDxfImport::read_dwg(&drawing.export_sketch_dxf(true).unwrap()).is_err());
}
