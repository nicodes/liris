use std::io::Cursor;

use serde_json::json;

use crate::{AnimationOptions, Document, png_render::encode_png, raster::SequencePlacement};

fn cut() -> Document {
    let mut doc = Document::new(96, 48).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":8})])
        .unwrap();
    doc
}

fn frames() -> Vec<(String, Vec<u8>)> {
    (0..6)
        .map(|i| {
            let rgba = [16 + i * 25, 40 + i * 11, 100 + i * 19, 255];
            (
                format!("pic{i:03}.png"),
                encode_png(96, 48, rgba.repeat(96 * 48)).unwrap(),
            )
        })
        .collect()
}

fn frame(doc: &Document, index: u32) -> Vec<u8> {
    doc.at_frame(index)
        .unwrap()
        .render_png(None, 1, None)
        .unwrap()
}

fn pixel(doc: &Document, index: u32, x: usize, y: usize) -> [u8; 4] {
    let png = frame(doc, index);
    let mut image = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    let mut data = vec![0; image.output_buffer_size().unwrap()];
    let shape = image.next_frame(&mut data).unwrap();
    let position = (y * shape.width as usize + x) * 4;
    data[position..position + 4].try_into().unwrap()
}

#[test]
fn compositions_precompose_and_reopen_preserve_paint_order_render_and_footage_handles() {
    let mut doc = cut();
    doc.apply_sequence(SequencePlacement::new(&frames(), "footage", 1, 0.0, 0.0).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"set_span","id":"footage","start":2,"end":6}),
        json!({"op":"add_composition","id":"marks","name":"Marks","width":96,"height":48,"frames":4}),
        json!({"op":"edit_composition","id":"marks","changes":[
            {"op":"create","kind":"rectangle","id":"orange","x":34,"y":15,"width":12,"height":10,"fill":"#ff762e"}
        ]}),
        json!({"op":"place_composition","id":"overlay","composition":"marks","start":3,"end":6,"source_in":1}),
    ]).unwrap();
    let before = (0..8).map(|n| frame(&doc, n)).collect::<Vec<_>>();
    assert_eq!(pixel(&doc, 3, 40, 20), [255, 118, 46, 255]);
    assert_eq!(pixel(&doc, 3, 2, 2), [66, 62, 138, 255]);
    doc.edit(&[
        json!({"op":"precompose","id":"insert","name":"Composite","instance":"cutaway",
        "layers":["overlay","footage"]}),
    ])
    .unwrap();
    let data = serde_json::to_vec(&doc).unwrap();
    let reopened: Document = serde_json::from_slice(&data).unwrap();
    assert_eq!(reopened.inspect(), doc.inspect());
    let scoped = reopened.read_composition("insert").unwrap();
    assert_eq!(scoped["timeline"]["frames"], 4);
    assert_eq!(scoped["layers"][0]["id"], "footage");
    assert_eq!(scoped["layers"][1]["id"], "overlay");
    assert_eq!(scoped["lanes"]["video"][0]["source_in"], 1);
    assert_eq!(scoped["lanes"]["video"][0]["source_out"], 5);
    assert_eq!(scoped["lanes"]["video"][1]["source_in"], 1);
    assert_eq!(reopened.video_lanes().unwrap()["video"][0]["start"], 2);
    for (i, expected) in before.iter().enumerate() {
        assert_eq!(&frame(&reopened, i as u32), expected, "frame {i}");
    }
    let options = AnimationOptions {
        from: Some(0),
        to: Some(7),
        ..Default::default()
    };
    let movie = reopened.render_mov(options, 90, false).unwrap();
    assert_eq!(movie, reopened.render_mov(options, 90, false).unwrap());
    assert!(
        reopened
            .composition_svg("insert", 1)
            .unwrap()
            .contains("#ff762e")
    );
    assert_eq!(serde_json::to_vec(&reopened).unwrap(), data);
}

#[test]
fn compositions_keep_a_linear_clock_on_trim_move_slip_and_split() {
    let mut doc = cut();
    doc.edit(&[
        json!({"op":"add_composition","id":"mask","name":"Mask","width":10,"height":10,"frames":6}),
        json!({"op":"edit_composition","id":"mask","changes":[
            {"op":"create","kind":"rectangle","id":"colour","x":0,"y":0,"width":30,"height":30,"fill":"#2266aa"}
        ]}),
        json!({"op":"place_composition","id":"clip","composition":"mask","start":2,"end":5,"source_in":1,"x":4,"y":6}),
    ]).unwrap();
    assert_eq!(pixel(&doc, 2, 8, 11), [34, 102, 170, 255]);
    assert_eq!(pixel(&doc, 2, 18, 11), [0, 0, 0, 0]);
    assert_eq!(doc.sample_frame(2).unwrap()["layers"][0]["symbol_frame"], 1);
    assert_eq!(doc.sample_frame(4).unwrap()["layers"][0]["symbol_frame"], 3);
    assert!(doc.sample_frame(5).unwrap()["layers"][0]["symbol_frame"].is_null());
    doc.edit(&[json!({"op":"move_span","id":"clip","start":3})])
        .unwrap();
    assert_eq!(doc.sample_frame(3).unwrap()["layers"][0]["symbol_frame"], 1);
    doc.edit(&[json!({"op":"set_span","id":"clip","start":4,"end":6})])
        .unwrap();
    assert_eq!(doc.sample_frame(4).unwrap()["layers"][0]["symbol_frame"], 2);
    doc.edit(&[json!({"op":"set_composition_instance","id":"clip","source_in":3})])
        .unwrap();
    assert_eq!(doc.sample_frame(4).unwrap()["layers"][0]["symbol_frame"], 3);
    doc.edit(&[json!({"op":"split_layer","id":"clip","new_id":"right","frame":5})])
        .unwrap();
    assert_eq!(doc.sample_frame(5).unwrap()["layers"][1]["symbol_frame"], 4);
    let before = doc.inspect();
    assert!(
        doc.edit(&[json!({"op":"set_span","id":"right","start":5,"end":8})])
            .is_err()
    );
    assert_eq!(doc.inspect(), before);
}

#[test]
fn compositions_reject_locked_noncontiguous_and_dangling_edits_atomically() {
    let mut doc = cut();
    doc.edit(&[
        json!({"op":"create","kind":"rectangle","id":"a","x":0,"y":0,"width":8,"height":8,"fill":"#dd8822"}),
        json!({"op":"create","kind":"rectangle","id":"b","x":0,"y":0,"width":8,"height":8,"fill":"#dd8822"}),
        json!({"op":"create","kind":"rectangle","id":"c","x":0,"y":0,"width":8,"height":8,"fill":"#dd8822","locked":true}),
    ]).unwrap();
    let before = doc.inspect();
    for layers in [json!(["c"]), json!(["a", "c"]), json!(["a", "a"])] {
        assert!(doc.edit(&[json!({"op":"precompose","id":"root","instance":"root-1","name":"Root","layers":layers})]).is_err());
        assert_eq!(doc.inspect(), before);
    }
    doc.edit(&[
        json!({"op":"precompose","id":"root","instance":"root-1","name":"Root","layers":["a","b"]}),
    ])
    .unwrap();
    let saved = doc.inspect();
    for change in [
        json!({"op":"remove_composition","id":"root"}),
        json!({"op":"edit_composition","id":"root","changes":[{"op":"place_composition","id":"cycle","composition":"root","start":0}]}),
        json!({"op":"set_composition","id":"root","frames":2}),
    ] {
        assert!(doc.edit(&[change]).is_err());
        assert_eq!(doc.inspect(), saved);
    }
}

#[test]
fn compositions_bound_repeated_raster_work_even_when_footage_assets_are_shared() {
    let mut doc = cut();
    let png = encode_png(1024, 1024, [78, 99, 210, 255].repeat(1024 * 1024)).unwrap();
    doc.apply_sequence(
        SequencePlacement::new(
            &[
                ("image001.png".into(), png.clone()),
                ("image002.png".into(), png),
            ],
            "large",
            0,
            0.0,
            0.0,
        )
        .unwrap(),
    )
    .unwrap();
    doc.edit(&[json!({"op":"precompose","id":"heavy","instance":"first","name":"Footage","layers":["large"]})]).unwrap();
    let duplicates=(1..34).map(|n|json!({"op":"place_composition","id":format!("copy-{n}"),"composition":"heavy","start":0})).collect::<Vec<_>>();
    doc.edit(&duplicates).unwrap();
    let before = doc.inspect();
    assert!(
        doc.edit(&[
            json!({"op":"place_composition","id":"excess","composition":"heavy","start":0})
        ])
        .is_err()
    );
    assert_eq!(doc.inspect(), before);
    assert_eq!(
        serde_json::to_value(&doc).unwrap()["assets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn page_proofs_keep_footage_in_shared_compositions_and_ignore_other_boards() {
    let mut doc = cut();
    doc.apply_sequence(SequencePlacement::new(&frames(), "footage", 0, 0.0, 0.0).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"precompose","id":"take","name":"Film","instance":"clip","layers":["footage"]}),
        json!({"op":"publication","edit":{"action":"start","width_mm":101.6,"height_mm":152.4}}),
    ])
    .unwrap();
    let blank = doc.publication_page_preview_png("page-1").unwrap();
    let board = &doc.publication_info().unwrap()["pages"][0]["board"];
    doc.edit(&[json!({
        "op":"move","id":"clip","x":board["x"].as_f64().unwrap()+25.0,"y":board["y"].as_f64().unwrap()+35.0
    })]).unwrap();
    let page = doc.publication_page_preview_png("page-1").unwrap();
    assert_ne!(page, blank);
    assert!(doc.publication_story_svg("page-1").is_ok());
    assert!(doc.publication_overlay_svg("page-1").is_ok());
    let at = doc.at_frame(3).unwrap();
    assert_ne!(at.publication_page_preview_png("page-1").unwrap(), page);
    assert!(at.publication_proof(Default::default(), || false).is_ok());
}

#[test]
fn unpack_preserves_negative_origin_sequence_handles_siblings_and_every_stage_png() {
    let mut doc = cut();
    doc.apply_sequence(SequencePlacement::new(&frames(), "footage", 1, 0.0, 0.0).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"create","kind":"rectangle","id":"early","x":3,"y":2,"width":6,"height":6,"fill":"#ce8972"}),
        json!({"op":"set_span","id":"early","start":1,"end":2}),
        json!({"op":"precompose","id":"insert","name":"Insert","instance":"original",
            "layers":["footage","early"]}),
        json!({"op":"place_composition","id":"copy","composition":"insert","start":1,"end":3,
            "source_in":4,"x":17.5,"y":-2.25}),
        json!({"op":"create","kind":"rectangle","id":"foreground","x":6,"y":8,"width":23,
            "height":12,"fill":"#397684","opacity":0.67}),
        json!({"op":"set_span","id":"foreground","start":2,"end":4}),
        json!({"op":"select","id":"copy"}),
    ])
    .unwrap();
    let plan = doc.inspect_unpack_composition("copy").unwrap();
    assert_eq!(plan["source_origin"], -3);
    assert_eq!(plan["children"][0]["span"], json!({"start":1,"end":3}));
    assert_eq!(plan["omitted_outside_span"], json!(["early"]));
    assert_eq!(doc.inspect_unpack_composition("copy").unwrap(), plan);
    let before = (0..8).map(|index| frame(&doc, index)).collect::<Vec<_>>();
    assert_eq!(
        doc.preview_unpack_composition_frame("copy", 1).unwrap().0,
        before[1]
    );
    assert_eq!(
        doc.read_compositions()["instances"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    doc.edit(&[json!({"op":"unpack_composition","id":"copy"})])
        .unwrap();
    assert_eq!(doc.read_compositions()["instances"][0]["id"], "original");
    assert_eq!(
        doc.read_compositions()["instances"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let inspected = doc.inspect();
    let copied_id = plan["children"][0]["id"].as_str().unwrap();
    assert_eq!(doc.selection.as_deref(), Some(copied_id));
    let expanded = inspected["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == copied_id)
        .unwrap();
    assert_eq!(expanded["raster"]["sequence"]["start"], -3);
    let group = inspected["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["id"] == "copy")
        .unwrap();
    assert_eq!(group["clip"], plan["viewport_clip"]);
    let reopened: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
    for (i, png) in before.iter().enumerate() {
        assert_eq!(&frame(&reopened, i as u32), png, "frame {i}");
    }
}

#[test]
fn unpack_refuses_locked_scaled_and_unsupported_layers_atomically() {
    let mut doc = cut();
    doc.edit(&[
        json!({"op":"add_composition","id":"source","name":"Source","width":24,"height":18,"frames":6}),
        json!({"op":"edit_composition","id":"source","changes":[
            {"op":"create","kind":"rectangle","id":"paint","x":-5,"y":2,"width":40,"height":30,"fill":"#ce8972"}
        ]}),
        json!({"op":"place_composition","id":"locked","composition":"source","start":0,"end":2}),
        json!({"op":"set","id":"locked","locked":true}),
        json!({"op":"place_composition","id":"scaled","composition":"source","start":2,"end":4}),
        json!({"op":"transform","id":"scaled","matrix":[2,0,0,1,0,0]}),
        json!({"op":"add_composition","id":"nested","name":"Nested","width":24,"height":18,"frames":6}),
        json!({"op":"edit_composition","id":"nested","changes":[
            {"op":"place_composition","id":"child","composition":"source","start":0}
        ]}),
        json!({"op":"place_composition","id":"outer","composition":"nested","start":4,"end":6}),
    ]).unwrap();
    let prior = serde_json::to_vec(&doc).unwrap();
    for id in ["locked", "scaled", "outer"] {
        assert!(doc.inspect_unpack_composition(id).is_err());
        assert!(
            doc.edit(&[json!({"op":"unpack_composition","id":id})])
                .is_err()
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), prior);
    }
}
