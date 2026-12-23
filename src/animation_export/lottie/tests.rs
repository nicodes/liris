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
        scale: 2.0,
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
    doc.edit(&[json!({"op":"set","id":"group","blend":"multiply"})])
        .unwrap();
    assert!(
        doc.render_lottie(AnimationOptions::default(), LottieMode::Vector)
            .unwrap_err()
            .contains("non-normal group blending")
    );
    doc.edit(&[json!({"op":"set","id":"group","visible":false})])
        .unwrap();
    assert!(
        doc.render_lottie(AnimationOptions::default(), LottieMode::Vector)
            .is_ok()
    );
}

#[test]
fn nested_lottie_groups_preserve_composite_opacity_transforms_and_paint_order() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"create","kind":"ellipse","id":"top","x":8,"y":6,"width":12,"height":12,"fill":"#fb2"}),
        json!({"op":"group","id":"inner","members":["card","ink"]}),
        json!({"op":"set","id":"inner","opacity":0.5,"name":"Inner group"}),
        json!({"op":"transform","id":"inner","matrix":[1,0,0,1,-60,-5]}),
        json!({"op":"group","id":"outer","members":["inner","top"]}),
        json!({"op":"set","id":"outer","opacity":0.75}),
        json!({"op":"transform","id":"outer","matrix":[0,1,-1,0,130,50]}),
        json!({"op":"set_span","id":"ink","start":2,"end":6}),
        json!({"op":"set_key","id":"ink","frame":2,"x":18}),
        json!({"op":"set_key","id":"ink","frame":5,"x":24}),
    ]).unwrap();
    let options = AnimationOptions {
        from: Some(1),
        to: Some(6),
        ..Default::default()
    };
    let output = decode(&doc, options, LottieMode::Vector);
    let root = &output["layers"][0];
    assert_eq!(root["ty"], 0);
    assert_eq!(root["nm"], "outer");
    assert_eq!(root["ks"]["o"]["k"], 75.0);
    assert_eq!(root["ks"]["r"]["k"], 90.0);
    let asset = |layer: &Value| {
        output["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|asset| asset["id"] == layer["refId"])
            .unwrap()
    };
    let children = &asset(root)["layers"];
    assert_eq!(children[0]["nm"], "top");
    assert_eq!(children[1]["nm"], "Inner group");
    assert_eq!(children[1]["ks"]["o"]["k"], 50.0);
    let inner = &asset(&children[1])["layers"];
    assert_eq!(inner[0]["nm"], "ink");
    assert_eq!(inner[0]["ip"], 1);
    assert_eq!(inner[0]["op"], 5);
    assert_eq!(inner[0]["ks"]["p"]["k"][0]["s"], json!([18.0, 7.0, 0.0]));
    assert_eq!(inner[1]["nm"], "card");
    assert!(inner[2]["ks"]["p"]["k"][0].as_f64().unwrap() != 0.0);
    assert_eq!(inner[0]["ks"]["o"]["k"], 100.0);
}

#[test]
fn lottie_group_masks_keep_animated_contours_and_hide_collapsed_frames() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"create","kind":"path","id":"mask","x":20,"y":9,"width":16,"height":16,
            "d":"M0 0 Q4 8 8 8 C12 8 16 4 16 0 L16 16 L0 16 Z","fill":"#fff"}),
        json!({"op":"group","id":"group","members":["card","ink","mask"]}),
        json!({"op":"clip","id":"group","mask":"mask"}),
        json!({"op":"set_span","id":"mask","start":2,"end":7}),
        json!({"op":"set_key","id":"mask","frame":2,"x":20,"scale_x":1}),
        json!({"op":"set_key","id":"mask","frame":6,"x":24,"scale_x":-1}),
    ])
    .unwrap();
    let options = AnimationOptions {
        from: Some(1),
        to: Some(7),
        ..Default::default()
    };
    let output = decode(&doc, options, LottieMode::Vector);
    let group = &output["layers"][0];
    assert_eq!(group["ip"], 1);
    assert_eq!(group["op"], 6);
    assert_eq!(group["hasMask"], true);
    let mask = &group["masksProperties"][0];
    assert_eq!(mask["mode"], "a");
    assert_eq!(mask["pt"]["a"], 1);
    assert_eq!(mask["pt"]["k"][0]["t"], 1);
    assert_eq!(mask["pt"]["k"][0]["s"][0]["v"][0], json!([21.0, 10.0]));
    assert_eq!(
        mask["pt"]["k"][0]["s"][0]["o"][0],
        json!([8.0 / 3.0, 16.0 / 3.0])
    );
    assert_eq!(group["ks"]["o"]["k"][2]["s"], json!([0.0]));
    assert_eq!(group["ks"]["o"]["k"][2]["t"], 3);
    assert!(
        output["assets"][0]["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|layer| layer["nm"] != "mask")
    );
    doc.edit(&[json!({"op":"set","id":"mask","fill":"#aaa"})])
        .unwrap();
    assert!(
        doc.render_lottie(options, LottieMode::Vector)
            .unwrap_err()
            .contains("painted clipping masks")
    );
    assert!(doc.render_lottie(options, LottieMode::Frames).is_ok());
}

#[test]
fn lottie_group_rejects_unbounded_precomposition_and_compound_clip() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"group","id":"group","members":["card","ink"]}),
        json!({"op":"clip","id":"group","mask":"ink"}),
    ])
    .unwrap();
    let options = AnimationOptions::default();
    assert!(
        doc.render_lottie(options, LottieMode::Vector)
            .unwrap_err()
            .contains("even-odd")
    );
    doc.edit(&[json!({"op":"set","id":"ink","fill_rule":"nonzero"})])
        .unwrap();
    assert!(
        doc.render_lottie(options, LottieMode::Vector)
            .unwrap_err()
            .contains("compound clip")
    );
    doc.edit(&[
        json!({"op":"unclip","id":"group"}),
        json!({"op":"transform","id":"group","matrix":[0.000001,0,0,0.000001,0,0]}),
    ])
    .unwrap();
    assert!(
        doc.render_lottie(options, LottieMode::Vector)
            .unwrap_err()
            .contains("precomposition bounds")
    );
}

#[test]
fn vector_shape_tracks_keep_unpainted_base_and_sample_size_dependent_motion() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"set","id":"card","fill":"none"}),
        json!({"op":"set_span","id":"card","start":2,"end":7}),
        json!({"op":"set_key","id":"card","frame":0,"rotation":10,"shape":{"kind":"rectangle","width":18,"height":16,"fill":"#ed6a2c"}}),
        json!({"op":"set_key","id":"card","frame":6,"rotation":70,"shape":{"kind":"ellipse","width":36,"height":28,"fill":"#1b86ce"}}),
    ]).unwrap();
    let options = AnimationOptions {
        from: Some(1),
        to: Some(6),
        ..Default::default()
    };
    let rendered = decode(&doc, options, LottieMode::Vector);
    assert_eq!(rendered["assets"], json!([]));
    let card = rendered["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["nm"] == "card")
        .unwrap();
    assert_eq!(
        (card["ip"].as_u64(), card["op"].as_u64()),
        (Some(1), Some(6))
    );
    assert_eq!(card["ty"], 4);
    assert_eq!(card["ks"]["a"]["k"][0]["s"], json!([12.0, 10.0, 0.0]));
    let items = &card["shapes"][0]["it"];
    assert_eq!(items[0]["ty"], "sh");
    assert_eq!(items[0]["ks"]["a"], 1);
    assert_eq!(items[1]["ty"], "fl");
    assert_eq!(items[1]["c"]["a"], 1);
    for key in items[0]["ks"]["k"].as_array().unwrap() {
        for property in ["v", "i", "o"] {
            assert_eq!(key["s"][0][property].as_array().unwrap().len(), 8);
        }
    }
}

#[test]
fn vector_shape_tracks_preserve_true_cubic_closure_and_authored_holds() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"set","id":"card","stroke":"#031","stroke_style":{"dashes":[5,3],"dash_offset":2}}),
        json!({"op":"set_key","id":"card","frame":0,"easing":{"shape":"hold"},"shape":{"kind":"path","width":24,"height":24,"fill":"#ee8800","d":"M0 0 C20 0 20 20 0 0 Z"}}),
        json!({"op":"set_key","id":"card","frame":4,"shape":{"kind":"path","width":24,"height":24,"fill":"#0022ff","d":"M0 0 L0 10 L10 10 L10 0 Z"}}),
    ]).unwrap();
    let rendered = decode(&doc, Default::default(), LottieMode::Vector);
    let items = &rendered["layers"][1]["shapes"][0]["it"];
    let keys = items[0]["ks"]["k"].as_array().unwrap();
    assert_eq!(keys.iter().find(|key| key["t"] == 3).unwrap()["h"], 1);
    assert_eq!(keys[0]["s"][0]["v"][0], json!([0.0, 0.0]));
    assert_ne!(keys[0]["s"][0]["o"][0], json!([0.0, 0.0]));
    assert_eq!(keys[0]["s"][0]["v"].as_array().unwrap().len(), 4);
    assert_eq!(items[1]["ty"], "st");
    assert_eq!(items[1]["d"][0]["v"]["k"], 5.0);
}

#[test]
fn vector_shape_tracks_reject_excessive_vertex_samples_before_building_properties() {
    use std::fmt::Write;
    let mut doc = scene();
    let mut d = "M0 0".to_string();
    for x in 1..=120 {
        write!(d, " L{x} {}", 1 + x % 2).unwrap();
    }
    d.push_str(" Z");
    doc.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":600}),
        json!({"op":"set_key","id":"card","frame":0,"shape":{"kind":"path","width":120,"height":24,"fill":"#ee8800","d":d}}),
    ]).unwrap();
    assert!(
        doc.render_lottie(Default::default(), LottieMode::Vector)
            .unwrap_err()
            .contains("vertex sample budget")
    );
    assert!(
        doc.render_lottie(
            AnimationOptions {
                to: Some(2),
                ..Default::default()
            },
            LottieMode::Vector
        )
        .is_ok()
    );
}
