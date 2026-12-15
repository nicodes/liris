use std::io::Cursor;

use serde_json::json;

use crate::{AnimationOptions, Document};

fn doc() -> Document {
    let mut doc = Document::new(96, 48).unwrap();
    doc.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":8}),
        json!({"op":"add_symbol","id":"colors","name":"Colors","width":16,"height":16,"frames":3}),
        json!({"op":"edit_symbol","id":"colors","changes":[
            {"op":"create","kind":"rectangle","id":"red","x":0,"y":0,"width":12,"height":12,"fill":"#ff3300"},
            {"op":"set_span","id":"red","start":0,"end":1},
            {"op":"create","kind":"rectangle","id":"green","x":0,"y":0,"width":12,"height":12,"fill":"#22dd55"},
            {"op":"set_span","id":"green","start":1,"end":2},
            {"op":"create","kind":"rectangle","id":"blue","x":0,"y":0,"width":12,"height":12,"fill":"#3344ff"},
            {"op":"set_span","id":"blue","start":2,"end":3}
        ]}),
    ]).unwrap();
    doc
}

fn pixel(doc: &Document, frame: u32, x: usize, y: usize) -> [u8; 4] {
    let png = doc
        .at_frame(frame)
        .unwrap()
        .render_png(None, 1, None)
        .unwrap();
    let mut image = png::Decoder::new(Cursor::new(&png)).read_info().unwrap();
    let mut data = vec![0; image.output_buffer_size().unwrap()];
    let size = image.next_frame(&mut data).unwrap();
    let start = (y * size.width as usize + x) * 4;
    data[start..start + 4].try_into().unwrap()
}

#[test]
fn symbols_match_offset_loop_once_and_hold_on_an_original_color_fixture() {
    let mut doc = doc();
    for (id, x, playback) in [
        ("looped", 4, "loop"),
        ("once", 28, "once"),
        ("held", 52, "hold"),
    ] {
        doc.edit(&[
            json!({"op":"place_symbol","id":id,"symbol":"colors","x":x,"y":4,
            "offset":1,"playback":playback,"start":1,"end":8}),
        ])
        .unwrap();
    }
    let colors = [[255, 51, 0, 255], [34, 221, 85, 255], [51, 68, 255, 255]];
    for frame in 1..8 {
        assert_eq!(pixel(&doc, frame, 8, 8), colors[frame as usize % 3]);
        assert_eq!(pixel(&doc, frame, 32, 8), colors[frame.min(2) as usize]);
        assert_eq!(pixel(&doc, frame, 56, 8), colors[1]);
    }
    assert_eq!(pixel(&doc, 0, 8, 8), [0, 0, 0, 0]);
    assert!(!doc.svg().unwrap().contains("#22dd55"));
    assert_eq!(doc.sample_frame(1).unwrap()["layers"][0]["symbol_frame"], 1);
    assert_eq!(doc.sample_frame(3).unwrap()["layers"][0]["symbol_frame"], 0);
    assert!(doc.sample_frame(0).unwrap()["layers"][0]["symbol_frame"].is_null());
}

#[test]
fn symbols_nested_render_retains_order_and_independent_outer_motion_after_reopen() {
    let mut doc = doc();
    doc.edit(&[
        json!({"op":"add_symbol","id":"box","name":"Box","width":26,"height":26,"frames":4}),
        json!({"op":"edit_symbol","id":"box","changes":[
            {"op":"create","kind":"rectangle","id":"back","x":0,"y":0,"width":26,"height":26,"fill":"#401544"},
            {"op":"place_symbol","id":"core","symbol":"colors","x":4,"y":4,"offset":1,"playback":"once","start":1,"end":4}
        ]}),
        json!({"op":"create","kind":"rectangle","id":"_expanded_symbol_1","x":70,"y":3,"width":4,"height":4,"fill":"#ffffff"}),
        json!({"op":"place_symbol","id":"tower","symbol":"box","x":5,"y":5,"offset":2,"playback":"loop"}),
        json!({"op":"set_key","id":"tower","frame":0,"x":5}),
        json!({"op":"set_key","id":"tower","frame":2,"x":15}),
        json!({"op":"place_symbol","id":"other","symbol":"box","x":40,"y":5,"offset":1,"playback":"hold"}),
    ]).unwrap();
    let saved = serde_json::to_vec(&doc).unwrap();
    let reopened: Document = serde_json::from_slice(&saved).unwrap();
    assert_eq!(reopened.inspect(), doc.inspect());
    assert_eq!(pixel(&reopened, 0, 11, 11), [51, 68, 255, 255]);
    assert_eq!(pixel(&reopened, 0, 47, 11), [34, 221, 85, 255]);
    assert_eq!(pixel(&reopened, 1, 16, 11), [51, 68, 255, 255]);
    assert_eq!(pixel(&reopened, 2, 22, 11), [64, 21, 68, 255]);
    assert_eq!(pixel(&reopened, 3, 22, 11), [34, 221, 85, 255]);
    assert_eq!(pixel(&reopened, 3, 71, 4), [255, 255, 255, 255]);
    let first = reopened.at_frame(1).unwrap().svg().unwrap();
    assert_eq!(first, reopened.at_frame(1).unwrap().svg().unwrap());
    assert!(reopened.symbol_svg("box", 1).unwrap().contains("#22dd55"));
}

#[test]
fn symbols_dag_and_timeline_guards_are_atomic() {
    let mut doc = doc();
    doc.edit(&[
        json!({"op":"add_symbol","id":"outer","name":"Outer","width":26,"height":26,"frames":4}),
        json!({"op":"edit_symbol","id":"outer","changes":[{"op":"place_symbol","id":"inner","symbol":"colors","x":5,"y":3,"offset":2}]}),
    ]).unwrap();
    let before = doc.inspect();
    for edit in [
        json!({"op":"edit_symbol","id":"colors","changes":[{"op":"place_symbol","id":"cycle","symbol":"outer","x":0,"y":0}]}),
        json!({"op":"remove_symbol","id":"colors"}),
        json!({"op":"set_symbol","id":"colors","frames":2}),
        json!({"op":"place_symbol","id":"bad","symbol":"colors","x":0,"y":0,"offset":3}),
        json!({"op":"edit_symbol","id":"colors","changes":[{"op":"set_timeline","fps":1,"frames":5}]}),
    ] {
        assert!(doc.edit(&[edit]).is_err());
        assert_eq!(doc.inspect(), before);
    }
}

#[test]
fn symbols_apng_preserves_the_internal_frames_of_an_unkeyed_instance() {
    let mut doc = doc();
    doc.edit(&[json!({"op":"place_symbol","id":"signal","symbol":"colors","x":4,"y":4})])
        .unwrap();
    let options = AnimationOptions {
        from: Some(0),
        to: Some(5),
        ..Default::default()
    };
    let apng = doc.render_apng(options, 0).unwrap();
    let at = apng
        .windows(4)
        .position(|window| window == b"acTL")
        .unwrap();
    assert_eq!(
        u32::from_be_bytes(apng[at + 4..at + 8].try_into().unwrap()),
        6
    );
    assert!(
        doc.render_lottie(options, crate::LottieMode::Vector)
            .is_err()
    );
    assert!(
        doc.render_lottie(options, crate::LottieMode::Frames)
            .is_ok()
    );
}
