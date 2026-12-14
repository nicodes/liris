use base64::Engine;

use super::*;

fn scene() -> Document {
    let mut doc = Document::new(64, 48).unwrap();
    doc.edit(&[
        json!({"op":"set_timeline","fps":29.97,"frames":8}),
        json!({"op":"create","kind":"rectangle","id":"card","x":4,"y":8,"width":24,"height":16,"fill":"#2299bb"}),
        json!({"op":"create","kind":"path","id":"ink","x":6,"y":7,"width":20,"height":30,
            "d":"M0 0 Q6 3 12 0 C14 -1 15 -1 18 0 L18 10 L0 10 Z M2 8 L3 8 L3 9 Z",
            "fill":"#f80","stroke":"#102030","stroke_width":2,"fill_rule":"evenodd"}),
    ]).unwrap();
    doc
}

fn decode(doc: &Document, options: AnimationOptions<'_>, mode: LottieMode) -> Value {
    serde_json::from_slice(&doc.render_lottie(options, mode).unwrap()).unwrap()
}

#[test]
fn vector_lottie_keeps_editable_geometry_order_and_evenodd_stroke_paint() {
    let doc = scene();
    let rendered = decode(&doc, AnimationOptions::default(), LottieMode::Vector);
    assert_eq!(rendered["fr"], 29.97);
    assert_eq!(rendered["op"], 8);
    assert_eq!(rendered["assets"], json!([]));
    let layers = rendered["layers"].as_array().unwrap();
    assert_eq!(layers[0]["nm"], "ink");
    assert_eq!(layers[1]["nm"], "card");
    let items = layers[0]["shapes"][0]["it"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item["ty"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["sh", "sh", "st", "fl", "tr"]
    );
    assert_eq!(items[3]["r"], 2);
    assert_eq!(items[0]["ks"]["k"]["v"][1], json!([12.0, 0.0]));
    assert_eq!(items[0]["ks"]["k"]["o"][0], json!([4.0, 2.0]));
    assert_eq!(items[0]["ks"]["k"]["i"][1], json!([-4.0, 2.0]));
    assert_eq!(items[0]["ks"]["k"]["o"][1], json!([2.0, -1.0]));
}

#[test]
fn vector_lottie_uses_svg_dash_origins_and_preserves_document_time_after_rebase() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"set","id":"card","stroke":"#031","stroke_style":{"dashes":[5,3],"dash_offset":1}}),
        json!({"op":"set_span","id":"card","start":2,"end":7}),
        json!({"op":"set_key","id":"card","frame":2,"x":12,"rotation":0,"scale_x":1,"anchor_x":2}),
        json!({"op":"set_key","id":"card","frame":6,"x":40,"rotation":720,"scale_x":-1,"anchor_x":10}),
        json!({"op":"add_board","id":"offset","name":"Offset","x":5,"y":3,"width":60,"height":40}),
    ]).unwrap();
    let options = AnimationOptions {
        from: Some(3),
        to: Some(7),
        board: Some("offset"),
        scale: 2,
        ..Default::default()
    };
    let rendered = decode(&doc, options, LottieMode::Vector);
    assert_eq!(
        (rendered["ip"].as_u64(), rendered["op"].as_u64()),
        (Some(0), Some(5))
    );
    assert_eq!(
        (rendered["w"].as_u64(), rendered["h"].as_u64()),
        (Some(120), Some(80))
    );
    let layers = rendered["layers"].as_array().unwrap();
    let card = layers.iter().find(|layer| layer["nm"] == "card").unwrap();
    assert_eq!(card["ip"], 0);
    assert_eq!(card["op"], 4);
    let geometry = &card["shapes"][0]["it"];
    assert_eq!(
        geometry[0]["ks"]["k"]["v"],
        json!([[0.0, 0.0], [24.0, 0.0], [24.0, 16.0], [0.0, 16.0]])
    );
    assert_eq!(geometry[1]["d"][0]["v"]["k"], 5.0);
    assert_eq!(card["ks"]["r"]["k"][0]["s"], json!([180.0]));
    assert_eq!(card["ks"]["r"]["k"][1]["s"], json!([720.0]));
    assert_eq!(card["ks"]["a"]["k"][0]["s"], json!([4.0, 8.0, 0.0]));
    assert_eq!(card["ks"]["p"]["k"][0]["s"], json!([23.0, 16.0, 0.0]));
    assert_eq!(card["ks"]["s"]["k"][1]["s"], json!([-100.0, 100.0, 100.0]));
    assert_eq!(card["ks"]["o"]["k"][1]["s"], json!([0.0]));
    assert_eq!(
        layers.last().unwrap()["ks"]["p"]["k"],
        json!([-10.0, -6.0, 0.0])
    );
}

#[test]
fn rendered_lottie_deduplicates_visible_pngs_while_vector_refuses_raster() {
    let mut doc = Document::new_photo(16.0, 16.0, "#456789", "photo").unwrap();
    doc.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":6}),
        json!({"op":"add_mask","id":"photo","from":"hide"}),
        json!({"op":"set_mask","id":"photo","density":0.6}),
    ])
    .unwrap();
    assert!(
        doc.render_lottie(AnimationOptions::default(), LottieMode::Vector)
            .unwrap_err()
            .contains("frames mode")
    );
    let rendered = decode(&doc, AnimationOptions::default(), LottieMode::Frames);
    assert_eq!(rendered["layers"].as_array().unwrap().len(), 1);
    assert_eq!(rendered["layers"][0]["op"], 6);
    let assets = rendered["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["u"], "");
    assert_eq!(assets[0]["e"], 1);
    let png = assets[0]["p"]
        .as_str()
        .unwrap()
        .strip_prefix("data:image/png;base64,")
        .unwrap();
    assert_eq!(
        STANDARD.decode(png).unwrap(),
        doc.at_frame(0).unwrap().render_png(None, 1, None).unwrap()
    );
}

#[test]
fn lottie_handles_cancellation_bounds_and_visible_unsupported_shapes() {
    let mut doc = scene();
    assert!(
        doc.render_lottie_cancellable(AnimationOptions::default(), LottieMode::Vector, || true)
            .unwrap_err()
            .contains("cancelled")
    );
    let mut polls = 0;
    assert!(
        doc.render_lottie_cancellable(AnimationOptions::default(), LottieMode::Frames, || {
            polls += 1;
            polls == 6
        })
        .unwrap_err()
        .contains("cancelled")
    );
    let invalid = AnimationOptions {
        from: Some(7),
        to: Some(9),
        ..Default::default()
    };
    assert!(doc.render_lottie(invalid, LottieMode::Frames).is_err());
    doc.edit(&[json!({"op":"group","id":"group","members":["card","ink"]})])
        .unwrap();
    assert!(
        doc.render_lottie(AnimationOptions::default(), LottieMode::Vector)
            .unwrap_err()
            .contains("groups or clipping")
    );
    doc.edit(&[json!({"op":"set","id":"group","visible":false})])
        .unwrap();
    assert!(
        doc.render_lottie(AnimationOptions::default(), LottieMode::Vector)
            .is_ok()
    );
}
