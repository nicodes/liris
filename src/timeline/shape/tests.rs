use std::io::Cursor;

use serde_json::{Value, json};

use super::*;
mod compound;

fn scene() -> crate::Document {
    let mut doc = crate::Document::new(160, 112).unwrap();
    doc.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":9}),
        json!({"op":"create","id":"art","kind":"rectangle","x":12,"y":16,"width":40,"height":32,"fill":"#ed6a2c","stroke":"#020202","stroke_width":2}),
    ]).unwrap();
    doc
}

fn key(frame: u32, kind: &str, width: f64, height: f64, fill: &str) -> Value {
    json!({"op":"set_key","id":"art","frame":frame,
        "shape":{"kind":kind,"width":width,"height":height,"fill":fill}})
}

fn layer(doc: &crate::Document, frame: u32) -> Value {
    doc.sample_frame(frame).unwrap()["layers"][0].clone()
}

#[test]
fn shape_keys_keep_exact_primitives_and_independent_eased_size_color_and_position() {
    let mut doc = scene();
    let mut first = key(0, "rectangle", 40.0, 32.0, "#ed6a2c");
    first["x"] = json!(12);
    first["y"] = json!(16);
    let mut last = key(8, "rectangle", 64.0, 40.0, "#1b86ce");
    last["x"] = json!(76);
    last["y"] = json!(48);
    doc.edit(&[first, last]).unwrap();
    let middle = layer(&doc, 4);
    assert_eq!(middle["kind"], "rectangle");
    assert_eq!(middle["width"], 52.0);
    assert_eq!(middle["height"], 36.0);
    assert_eq!(middle["x"], 44.0);
    assert_eq!(middle["y"], 32.0);
    assert_eq!(middle["fill"], "#84787d");
    assert_eq!(middle["stroke_width"], 2.0);
    assert!(middle.get("shape_segments").is_none());
    doc.edit(&[json!({"op":"set_key","id":"art","frame":0,"easing":{"shape":"hold"}})])
        .unwrap();
    assert_eq!(layer(&doc, 4)["width"], 40.0);
    assert_eq!(layer(&doc, 4)["x"], 44.0);
    assert_eq!(layer(&doc, 8)["width"], 64.0);
    doc.edit(&[json!({"op":"set_key","id":"art","frame":0,"easing":{"shape":"ease-in"}})])
        .unwrap();
    assert_ne!(layer(&doc, 4)["width"], 52.0);
    assert_eq!(layer(&doc, 4)["x"], 44.0);
    doc.edit(&[json!({"op":"remove_key","id":"art","frame":0,"property":"shape"})])
        .unwrap();
    assert_eq!(layer(&doc, 0)["width"], 64.0);
    let state = doc.inspect();
    let first = &state["layers"][0]["keyframes"][0];
    assert_eq!(first["x"], 12.0);
    assert!(first.get("easing").is_none());
    assert!(first.get("shape").is_none());
}

#[test]
fn mixed_primitive_tween_keeps_contact_extrema_and_applies_effective_motion_center() {
    let mut doc = scene();
    doc.edit(&[
        key(0, "rectangle", 40.0, 32.0, "#ed6a2c"),
        key(8, "ellipse", 64.0, 40.0, "#1b86ce"),
        json!({"op":"set_key","id":"art","frame":4,"rotation":90}),
    ])
    .unwrap();
    assert_eq!(layer(&doc, 0)["kind"], "rectangle");
    assert_eq!(layer(&doc, 8)["kind"], "ellipse");
    let middle = layer(&doc, 4);
    assert_eq!(middle["kind"], "path");
    assert_eq!(middle["view_width"], 52.0);
    assert_eq!(middle["view_height"], 36.0);
    assert_eq!(middle["motion"]["anchor_x"], 26.0);
    assert_eq!(middle["motion"]["anchor_y"], 18.0);
    let pair = &middle["shape_segments"][0];
    assert_eq!(pair["from"], 0);
    assert_eq!(pair["to"], 8);
    assert_eq!(pair["a"].as_array().unwrap().len(), 50);
    assert_eq!(pair["a"][0], 20.0);
    assert_eq!(pair["b"][0], 32.0);
    assert_eq!(pair["a"][1], 0.0);
    assert_eq!(pair["b"][1], 0.0);

    let path = middle["d"].as_str().unwrap();
    let data = PathData::try_from(path.to_owned()).unwrap();
    let segments = data.segments();
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for segment in &segments {
        for (i, pair) in segment.coordinates.chunks_exact(2).enumerate() {
            if i + 1 == segment.coordinates.len() / 2 {
                for axis in 0..2 {
                    min[axis] = min[axis].min(pair[axis].value);
                    max[axis] = max[axis].max(pair[axis].value);
                }
            }
        }
    }
    assert_eq!(min, [0.0, 0.0]);
    assert_eq!(max, [52.0, 36.0]);

    assert!(
        doc.render_lottie(Default::default(), crate::LottieMode::Vector)
            .is_ok()
    );
    assert!(
        doc.render_lottie(Default::default(), crate::LottieMode::Frames)
            .is_ok()
    );
    let png = doc.render_apng(Default::default(), 0).unwrap();
    let reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    assert_eq!(reader.info().animation_control.unwrap().num_frames, 9);
}

#[test]
fn path_pairs_match_winding_and_split_a_differently_sized_contour() {
    let mut doc = scene();
    let mut a = key(0, "path", 40.0, 32.0, "#ffffff");
    a["shape"]["d"] = json!("M20 0 L40 32 L0 32 Z");
    let mut b = key(8, "path", 40.0, 48.0, "#000000");
    b["shape"]["d"] = json!("M40 24 L20 0 L0 24 L20 48 Z");
    doc.edit(&[a, b]).unwrap();
    let middle = layer(&doc, 4);
    let pair = &middle["shape_segments"][0];
    let points = |side: &Value| {
        side.as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    let a = points(&pair["a"]);
    let b = points(&pair["b"]);
    assert_eq!(a.len(), 26);
    assert_eq!(&a[..2], &[20.0, 0.0]);
    assert_eq!(&b[..2], &[20.0, 0.0]);
    assert!((a[12] - 20.0).abs() < 1e-12);
    assert_eq!(a[13], 32.0);
    assert_eq!(&b[12..14], &[20.0, 48.0]);
    assert_eq!(middle["width"], 40.0);
    assert_eq!(middle["height"], 40.0);
    assert_eq!(middle["fill"], "#808080");

    let stored = serde_json::to_value(&doc).unwrap();
    assert!(stored["layers"][0].get("shape_segments").is_none());
    let reopened: crate::Document = serde_json::from_value(stored).unwrap();
    assert_eq!(
        reopened.sample_frame(4).unwrap(),
        doc.sample_frame(4).unwrap()
    );
}

#[test]
fn shape_cache_rebuilds_after_merges_and_uses_shifted_key_frames() {
    let mut doc = scene();
    doc.edit(&[
        key(0, "rectangle", 40.0, 32.0, "#ed6a2c"),
        key(6, "ellipse", 64.0, 40.0, "#1b86ce"),
        json!({"op":"set_span","id":"art","start":0,"end":7}),
    ])
    .unwrap();
    assert_eq!(doc.inspect()["layers"][0]["shape_segments"][0]["to"], 6);
    doc.edit(&[json!({"op":"move_span","id":"art","start":2})])
        .unwrap();
    let segment = &doc.inspect()["layers"][0]["shape_segments"][0];
    assert_eq!(segment["from"], 2);
    assert_eq!(segment["to"], 8);
    doc.edit(&[key(8, "rectangle", 64.0, 40.0, "#1b86ce")])
        .unwrap();
    assert!(doc.inspect()["layers"][0].get("shape_segments").is_none());
    assert_eq!(layer(&doc, 5)["width"], 52.0);
}

#[test]
fn shape_key_validation_rejects_malformed_payloads_atomically() {
    let mut doc = scene();
    let before = doc.inspect();
    let invalid = [
        key(1, "rectangle", 0.0, 3.0, "#ffffff"),
        key(1, "ellipse", f64::from_bits(1), 3.0, "#ffffff"),
        key(1, "rectangle", 4.0, 3.0, "#+00001"),
        key(1, "rectangle", 4.0, 3.0, "#fff"),
        key(1, "raster", 4.0, 3.0, "#ffffff"),
        json!({"op":"set_key","id":"art","frame":1,"shape":null}),
        json!({"op":"set_key","id":"art","frame":1,"shape":{"kind":"rectangle","width":4,"height":3,"fill":"#ffffff","d":"M0 0 L4 3 Z"}}),
        json!({"op":"set_key","id":"art","frame":1,"shape":{"kind":"path","width":4,"height":3,"fill":"#ffffff","d":"M0 0 L4 3"}}),
        json!({"op":"set_key","id":"art","frame":1,"shape":{"kind":"path","width":4,"height":3,"fill":"#ffffff","d":"M0 0 L4 3 Z M0 2 L3 3"}}),
        json!({"op":"set_key","id":"art","frame":1,"x":5,"easing":{"shape":"hold"}}),
    ];
    for edit in invalid {
        assert!(
            doc.edit(&[key(0, "rectangle", 40.0, 32.0, "#ed6a2c"), edit.clone()])
                .is_err(),
            "{edit}"
        );
        assert_eq!(doc.inspect(), before);
    }
}

#[test]
fn existing_unkeyed_layers_reopen_without_shape_cache_or_keyframes() {
    let document = scene();
    let stored = serde_json::to_value(&document).unwrap();
    assert!(stored["layers"][0].get("keyframes").is_none());
    assert!(stored["layers"][0].get("shape_cache").is_none());
    let reopened: crate::Document = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&reopened).unwrap(), stored);
    assert_eq!(reopened.inspect(), document.inspect());
}

#[test]
fn a_shape_key_on_a_clip_does_not_paint_until_the_base_clip_fill_is_enabled() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"create","id":"panel","kind":"rectangle","x":0,"y":0,"width":140,"height":90,"fill":"#2244aa"}),
        json!({"op":"group","id":"g","members":["art","panel"]}),
        json!({"op":"clip","id":"g","mask":"art"}),
        key(0,"rectangle",10.0,10.0,"#ff0000"),
        key(8,"ellipse",40.0,32.0,"#00ff00"),
    ]).unwrap();
    let get_clip = |doc: &crate::Document| {
        doc.sample_frame(4).unwrap()["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "art")
            .unwrap()
            .clone()
    };
    let clip = get_clip(&doc);
    assert_eq!(clip["fill"], "none");
    assert_eq!(clip["kind"], "path");
    assert_eq!(clip["keyframes"][0]["shape"]["fill"], "#ff0000");
    let normal = doc.at_frame(4).unwrap().render_png(None, 1, None).unwrap();
    doc.edit(&[json!({"op":"set","id":"art","visible":false})])
        .unwrap();
    assert_eq!(
        doc.at_frame(4).unwrap().render_png(None, 1, None).unwrap(),
        normal
    );
    doc.edit(&[json!({"op":"set","id":"art","visible":true,"fill":"#aaa"})])
        .unwrap();
    assert_eq!(get_clip(&doc)["fill"], "#808000");
    assert_ne!(
        doc.at_frame(4).unwrap().render_png(None, 1, None).unwrap(),
        normal
    );
}

#[test]
fn shape_hints_snap_and_activate_without_changing_exact_keys() {
    let mut doc = scene();
    doc.edit(&[
        key(0, "rectangle", 40.0, 32.0, "#ff0000"),
        key(8, "rectangle", 40.0, 32.0, "#0000ff"),
    ])
    .unwrap();
    doc.edit(&[json!({"op":"select","id":"art"})]).unwrap();
    let original = layer(&doc, 4);
    doc.edit(&[json!({"op":"add_hint","id":"@selection","frame":0,"start":[4,1]})])
        .unwrap();
    let stored = doc.inspect()["layers"][0]["keyframes"][0]["hints"][0]["start"].clone();
    assert!((stored[0].as_f64().unwrap() - 4.0).abs() < 1e-6);
    assert_eq!(stored[1], 0.0);
    assert_eq!(layer(&doc, 4)["kind"], original["kind"]);
    assert!(doc.inspect()["layers"][0].get("shape_segments").is_none());
    doc.edit(&[
        json!({"op":"move_hint","id":"art","frame":0,"hint":"a","side":"end","x":40,"y":32}),
        json!({"op":"add_hint","id":"art","frame":0}),
    ])
    .unwrap();
    let mid = layer(&doc, 4);
    assert_eq!(mid["kind"], "path");
    assert_eq!(mid["fill"], "#800080");
    let segments = &mid["shape_segments"][0];
    assert_eq!(segments["from"], 0);
    assert_eq!(segments["to"], 8);
    assert_eq!(
        segments["a"].as_array().unwrap().len(),
        segments["b"].as_array().unwrap().len()
    );
    assert_eq!(
        segments["b"].as_array().unwrap()[0..2],
        [json!(40.0), json!(32.0)]
    );
    assert_eq!(layer(&doc, 0)["kind"], "rectangle");
    assert_eq!(layer(&doc, 8)["kind"], "rectangle");
    let mut reopened: crate::Document =
        serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
    assert_eq!(reopened.inspect(), doc.inspect());
    reopened
        .edit(&[json!({"op":"remove_hint","id":"art","frame":0,"hint":"a"})])
        .unwrap();
    assert_eq!(
        reopened.inspect()["layers"][0]["keyframes"][0]["hints"],
        json!([{}])
    );
    assert_eq!(layer(&reopened, 4)["kind"], "rectangle");
    reopened
        .edit(&[json!({"op":"clear_hints","id":"art","frame":0})])
        .unwrap();
    assert!(
        reopened.inspect()["layers"][0]["keyframes"][0]
            .get("hints")
            .is_none()
    );
}

#[test]
fn shape_hints_protect_endpoints_and_reject_invalid_edits_atomically() {
    let mut doc = scene();
    doc.edit(&[
        key(0, "rectangle", 40.0, 32.0, "#ff0000"),
        key(8, "rectangle", 40.0, 32.0, "#0000ff"),
        json!({"op":"add_hint","id":"art","frame":0,"start":[0,0],"end":[0,0]}),
        json!({"op":"add_hint","id":"art","frame":0,"start":[40,0],"end":[40,0]}),
    ])
    .unwrap();
    let before = doc.inspect();
    for edit in [
        key(0, "rectangle", 41.0, 32.0, "#ff0000"),
        key(8, "ellipse", 40.0, 32.0, "#0000ff"),
        key(5, "rectangle", 40.0, 32.0, "#ff0000"),
        json!({"op":"remove_key","id":"art","frame":8,"property":"shape"}),
        json!({"op":"remove_key","id":"art","frame":0}),
        json!({"op":"add_hint","id":"art","frame":8}),
        json!({"op":"add_hint","id":"art","frame":0,"end":null}),
        json!({"op":"add_hint","id":"art","frame":0,"start":[0,0]}),
    ] {
        assert!(doc.edit(std::slice::from_ref(&edit)).is_err(), "{edit}");
        assert_eq!(doc.inspect(), before);
    }
    doc.edit(&[json!({"op":"add_hint","id":"art","frame":0,"start":[40,32],"end":[40,32]})])
        .unwrap();
    assert!(
        doc.edit(&[
            json!({"op":"move_hint","id":"art","frame":0,"hint":"b","side":"end","x":0,"y":32})
        ])
        .unwrap_err()
        .contains("cyclic")
    );
    doc.edit(&[json!({"op":"set_key","id":"art","frame":0,"easing":{"shape":"hold"}})])
        .unwrap();
    assert_eq!(layer(&doc, 4)["kind"], "rectangle");
    let mut malformed = serde_json::to_value(&doc).unwrap();
    malformed["layers"][0]["keyframes"][0]["hints"][0]["start"] = json!([1, 1]);
    assert!(
        serde_json::from_value::<crate::Document>(malformed)
            .unwrap_err()
            .to_string()
            .contains("contour")
    );
    let mut malformed = serde_json::to_value(&doc).unwrap();
    malformed["layers"][0]["keyframes"][1]["hints"] = json!([{}]);
    assert!(
        serde_json::from_value::<crate::Document>(malformed)
            .unwrap_err()
            .to_string()
            .contains("following")
    );
    doc.edit(&[json!({"op":"set","id":"art","locked":true})])
        .unwrap();
    assert!(
        doc.edit(&[json!({"op":"clear_hints","id":"art","frame":0})])
            .is_err()
    );
}

#[test]
fn shape_hint_letters_are_capped_and_empty_placements_reindex() {
    let mut doc = scene();
    doc.edit(&[
        key(0, "rectangle", 40.0, 32.0, "#ff0000"),
        key(8, "ellipse", 48.0, 30.0, "#0000ff"),
    ])
    .unwrap();
    let add = json!({"op":"add_hint","id":"art","frame":0});
    doc.edit(&vec![add.clone(); 26]).unwrap();
    assert!(
        doc.edit(std::slice::from_ref(&add))
            .unwrap_err()
            .contains("26")
    );
    doc.edit(&[
        json!({"op":"move_hint","id":"art","frame":0,"hint":"z","side":"end","x":24,"y":-5}),
        json!({"op":"remove_hint","id":"art","frame":0,"hint":"a"}),
    ])
    .unwrap();
    let state = doc.inspect();
    let hints = state["layers"][0]["keyframes"][0]["hints"]
        .as_array()
        .unwrap();
    assert_eq!(hints.len(), 25);
    assert_eq!(hints[24]["end"], json!([24.0, 0.0]));
}
