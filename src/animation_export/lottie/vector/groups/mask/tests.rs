use super::*;
use crate::{AnimationOptions, Document, LottieMode, animation_export::lottie::vector::Budget};

fn rectangular_tween() -> Document {
    let mut document = Document::new(64, 48).unwrap();
    document
        .edit(&[
            json!({"op":"set_timeline","fps":12,"frames":5}),
            json!({"op":"create","kind":"rectangle","id":"mask","x":2,"y":3,"width":10,"height":8,"fill":"none"}),
            json!({"op":"transform","id":"mask","matrix":[1,0,0,1,3,-2]}),
            json!({"op":"set_key","id":"mask","frame":0,"shape":{
                "kind":"rectangle","width":10,"height":8,"fill":"#112233"
            },"rotation":90,"scale_x":1}),
            json!({"op":"set_key","id":"mask","frame":4,"shape":{
                "kind":"rectangle","width":20,"height":8,"fill":"#cc8844"
            },"scale_x":-1}),
        ])
        .unwrap();
    document
}

fn render(document: &Document, options: AnimationOptions<'_>) -> Value {
    serde_json::from_slice(&document.render_lottie(options, LottieMode::Vector).unwrap()).unwrap()
}

fn vertex_bounds(vertices: &Value) -> [f64; 4] {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for vertex in vertices.as_array().unwrap() {
        let x = vertex[0].as_f64().unwrap();
        let y = vertex[1].as_f64().unwrap();
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    }
    bounds
}

#[test]
fn tween_mask_uses_sampled_pivot_through_signed_scale_and_collapse() {
    let document = rectangular_tween();
    let layer = &document.layers[0];
    let mask = ClipGeometry::new(layer).unwrap();
    let range = Range {
        start: 1,
        end: 4,
        origin: 1,
    };
    let mut work = Work {
        budget: &mut Budget::default(),
        mask_samples: 0,
        cancelled: &mut || false,
    };
    let result = mask
        .export(layer, range, [1.0, 2.0], 0.64, &mut work)
        .unwrap();
    let keys = &result.mask["pt"]["k"];
    assert_eq!(keys[0]["t"], 0);
    assert_eq!(keys[2]["t"], 2);
    assert_eq!(
        vertex_bounds(&keys[0]["s"][0]["v"]),
        [6.25, -0.125, 14.25, 6.125]
    );
    assert_eq!(
        vertex_bounds(&keys[2]["s"][0]["v"]),
        [8.75, -1.375, 16.75, 7.375]
    );
    assert_eq!(result.opacity["k"][0]["s"], json!([64.0]));
    assert_eq!(result.opacity["k"][1]["s"], json!([0.0]));
    assert_eq!(result.opacity["k"][2]["s"], json!([64.0]));
}

#[test]
fn nested_tween_mask_respects_crop_span_and_invisible_paint() {
    let mut document = rectangular_tween();
    document
        .edit(&[
            json!({"op":"set_timeline","fps":12,"frames":8}),
            json!({"op":"create","kind":"rectangle","id":"card","x":0,"y":0,"width":32,"height":32,"fill":"#407090"}),
            json!({"op":"group","id":"clipped","members":["card","mask"]}),
            json!({"op":"clip","id":"clipped","mask":"mask"}),
            json!({"op":"set","id":"mask","visible":false,"fill":"#123456"}),
            json!({"op":"set_span","id":"mask","start":2,"end":7}),
            json!({"op":"set_key","id":"mask","frame":4,"shape":{
                "kind":"ellipse","width":20,"height":16,"fill":"#cc8844"
            },"easing":{"shape":"hold"}}),
            json!({"op":"set_key","id":"mask","frame":6,"shape":{
                "kind":"path","width":15,"height":10,"fill":"#aabbcc","d":"M0 0 L15 0 L5 10 Z"
            }}),
            json!({"op":"create","kind":"rectangle","id":"corner","x":1,"y":1,"width":2,"height":2,"fill":"#630"}),
            json!({"op":"group","id":"outer","members":["clipped","corner"]}),
            json!({"op":"transform","id":"outer","matrix":[0,1,-1,0,40,0]}),
        ])
        .unwrap();
    let options = AnimationOptions {
        from: Some(1),
        to: Some(6),
        ..Default::default()
    };
    let animation = render(&document, options);
    let outer = &animation["layers"][0];
    assert_eq!(outer["nm"], "outer");
    let assets = animation["assets"].as_array().unwrap();
    assert!(assets.iter().all(|asset| asset["layers"].is_array()));
    let outer_asset = assets
        .iter()
        .find(|asset| asset["id"] == outer["refId"])
        .unwrap();
    let clipped = outer_asset["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["nm"] == "clipped")
        .unwrap();
    assert_eq!(clipped["ip"], 1);
    assert_eq!(clipped["op"], 6);
    let mask = &clipped["masksProperties"][0];
    let keys = mask["pt"]["k"].as_array().unwrap();
    assert_eq!(keys.first().unwrap()["t"], 1);
    assert_eq!(keys.last().unwrap()["t"], 5);
    assert_eq!(keys.last().unwrap()["s"][0]["c"], true);
    assert_eq!(keys[keys.len() - 2]["h"], 1);
    let clipped_asset = assets
        .iter()
        .find(|asset| asset["id"] == clipped["refId"])
        .unwrap();
    assert!(
        clipped_asset["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["nm"] != "mask")
    );

    document
        .edit(&[json!({"op":"set","id":"mask","visible":true})])
        .unwrap();
    let error = document
        .render_lottie(options, LottieMode::Vector)
        .unwrap_err();
    assert!(error.contains("painted clipping masks"), "{error}");
    assert!(document.render_lottie(options, LottieMode::Frames).is_ok());
}

#[test]
fn tween_mask_obeys_aggregate_budget_and_cancellation() {
    let document = rectangular_tween();
    let layer = &document.layers[0];
    let mask = ClipGeometry::new(layer).unwrap();
    let range = Range {
        start: 0,
        end: 5,
        origin: 0,
    };
    let mut work = Work {
        budget: &mut Budget::default(),
        mask_samples: MAX_MASK_SAMPLES - 1,
        cancelled: &mut || false,
    };
    let result = mask.export(layer, range, [0.0; 2], 1.0, &mut work);
    assert!(result.err().unwrap().contains("mask sample budget"));
    let mut work = Work {
        budget: &mut Budget::default(),
        mask_samples: 0,
        cancelled: &mut || true,
    };
    let result = mask.export(layer, range, [0.0; 2], 1.0, &mut work);
    assert!(result.err().unwrap().contains("cancel"));
}

#[test]
fn tween_mask_refuses_sampled_even_odd_paths() {
    let mut document = rectangular_tween();
    document
        .edit(&[
            json!({"op":"create","kind":"path","id":"even","x":0,"y":0,"width":10,"height":8,
                "d":"M0 0 L10 0 L10 8 L0 8 Z","fill":"none","fill_rule":"evenodd"}),
            json!({"op":"set_key","id":"even","frame":0,"shape":{
                "kind":"rectangle","width":10,"height":8,"fill":"#ffffff"
            }}),
            json!({"op":"set_key","id":"even","frame":4,"shape":{
                "kind":"path","width":10,"height":8,"fill":"#ffffff","d":"M0 0 L10 0 L5 8 Z"
            }}),
        ])
        .unwrap();
    let layer = document
        .layers
        .iter()
        .find(|layer| layer.id == "even")
        .unwrap();
    let mask = ClipGeometry::new(layer).unwrap();
    let mut work = Work {
        budget: &mut Budget::default(),
        mask_samples: 0,
        cancelled: &mut || false,
    };
    assert!(
        mask.export(
            layer,
            Range {
                start: 0,
                end: 1,
                origin: 0
            },
            [0.0; 2],
            1.0,
            &mut work
        )
        .is_ok()
    );
    let error = mask
        .export(
            layer,
            Range {
                start: 1,
                end: 2,
                origin: 1,
            },
            [0.0; 2],
            1.0,
            &mut work,
        )
        .err()
        .unwrap();
    assert!(error.contains("even-odd path clipping rules"), "{error}");
}
