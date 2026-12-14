use std::io::Cursor;

use serde_json::{Value, json};

use super::*;

fn scene() -> Document {
    let mut doc = Document::new(24, 12).unwrap();
    doc.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":7}),
        json!({"op":"create","id":"mark","kind":"rectangle","x":0,"y":2,"width":3,"height":3,"fill":"#ff0000"}),
        json!({"op":"set_key","id":"mark","frame":0,"x":0}),
        json!({"op":"set_key","id":"mark","frame":6,"x":18}),
    ]).unwrap();
    doc
}

fn image(doc: &Document, options: OnionOptions<'_>) -> Vec<u8> {
    let png = doc.render_onion(options).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut data).unwrap();
    data
}

fn pixel(data: &[u8], x: usize, y: usize) -> &[u8] {
    &data[(y * 24 + x) * 4..][..4]
}

#[test]
fn onion_ghosts_do_not_change_the_current_frame_and_fade_in_distance_order() {
    let doc = scene();
    let options = OnionOptions {
        frame: 3,
        overlay_only: true,
        ..Default::default()
    };
    let data = image(&doc, options);
    assert_eq!(pixel(&data, 3, 3), [66, 133, 255, 45]);
    assert_eq!(pixel(&data, 6, 3), [66, 133, 255, 89]);
    assert_eq!(pixel(&data, 9, 3), [0; 4]);
    assert_eq!(pixel(&data, 12, 3), [22, 184, 119, 89]);
    assert_eq!(pixel(&data, 15, 3), [22, 184, 119, 45]);
    let data = image(
        &doc,
        OnionOptions {
            overlay_only: false,
            ..options
        },
    );
    assert_eq!(pixel(&data, 9, 3), [255, 0, 0, 255]);
    let untinted = image(
        &doc,
        OnionOptions {
            tint: false,
            fade: false,
            ..options
        },
    );
    assert_eq!(pixel(&untinted, 3, 3), [255, 0, 0, 89]);
    let outlines = image(
        &doc,
        OnionOptions {
            outlines: true,
            ..options
        },
    );
    assert_eq!(pixel(&outlines, 6, 3), [66, 133, 255, 89]);
    assert_eq!(pixel(&outlines, 7, 3), [0; 4]);

    let mut stacked = Document::new(24, 12).unwrap();
    stacked.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":5}),
        json!({"op":"create","id":"static","kind":"rectangle","x":2,"y":2,"width":3,"height":3,"fill":"#fff"}),
    ]).unwrap();
    let data = image(
        &stacked,
        OnionOptions {
            frame: 2,
            before: 2,
            after: 1,
            opacity: 0.5,
            before_color: "#ff0000",
            after_color: "#0000ff",
            overlay_only: true,
            ..Default::default()
        },
    );
    let at = pixel(&data, 2, 2);
    assert!(at[2] > at[0] && at[3] > 200);
}

#[test]
fn onion_defaults_toggle_solo_duplicate_and_restore_while_locked_layers_keep_state() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"duplicate","id":"mark","new_id":"copy"}),
        json!({"op":"duplicate","id":"mark","new_id":"locked"}),
        json!({"op":"set","id":"locked","locked":true}),
    ])
    .unwrap();
    let state = doc.inspect();
    let stored = serde_json::to_value(&doc).unwrap();
    assert!(
        state["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|layer| layer["onion"] == true)
    );
    assert!(
        stored["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|layer| layer.get("onion").is_none())
    );
    let before = doc.at_frame(3).unwrap().render_png(None, 1, None).unwrap();
    doc.edit(&[json!({"op":"select","id":"mark"})]).unwrap();
    doc.edit(&[json!({"op":"set_onion","id":"@selection","solo":true})])
        .unwrap();
    let state = doc.inspect();
    assert!(onion(&state, "mark"));
    assert!(!onion(&state, "copy"));
    assert!(onion(&state, "locked"));
    let saved = serde_json::to_value(&doc).unwrap();
    let mut reopened: Document = serde_json::from_value(saved).unwrap();
    assert_eq!(reopened.inspect(), state);
    reopened
        .edit(&[json!({"op":"duplicate","id":"copy","new_id":"copied-disabled"})])
        .unwrap();
    assert!(!onion(&reopened.inspect(), "copied-disabled"));
    reopened
        .edit(&[json!({"op":"set_onion","id":"mark","solo":true})])
        .unwrap();
    assert!(
        reopened.inspect()["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|layer| layer["onion"] == true)
    );
    assert_eq!(
        before,
        doc.at_frame(3).unwrap().render_png(None, 1, None).unwrap()
    );
    assert!(
        doc.edit(&[json!({"op":"set_onion","id":"locked"})])
            .is_err()
    );
    assert_eq!(doc.inspect(), state);
}

fn onion(state: &Value, id: &str) -> bool {
    state["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == id)
        .unwrap()["onion"]
        .as_bool()
        .unwrap()
}

#[test]
fn onion_key_filter_retains_clip_geometry_and_does_not_ghost_locked_siblings() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"create","id":"locked","kind":"rectangle","x":2,"y":8,"width":12,"height":2,"fill":"#fff"}),
        json!({"op":"create","id":"mask","kind":"rectangle","x":4,"y":0,"width":4,"height":12,"fill":"#fff"}),
        json!({"op":"group","id":"g","members":["mark","locked","mask"]}),
        json!({"op":"clip","id":"g","mask":"mask"}),
        json!({"op":"set_onion","id":"mask","enabled":false}),
        json!({"op":"set","id":"locked","locked":true}),
        json!({"op":"set_span","id":"mark","start":2,"end":6}),
    ]).unwrap();
    let options = OnionOptions {
        frame: 3,
        before: 2,
        after: 1,
        overlay_only: true,
        keys_only: true,
        ..Default::default()
    };
    let data = image(&doc, options);
    assert_eq!(pixel(&data, 6, 3), [66, 133, 255, 89]);
    assert_eq!(pixel(&data, 7, 3), [66, 133, 255, 89]);
    assert_eq!(pixel(&data, 8, 3), [0; 4]);
    assert_eq!(pixel(&data, 6, 8), [0; 4]);
    doc.edit(&[json!({"op":"set_onion","id":"mark","enabled":false})])
        .unwrap();
    assert!(image(&doc, options).iter().all(|&byte| byte == 0));
    assert!(
        doc.edit(&[json!({"op":"set_onion","id":"g","enabled":false})])
            .is_err()
    );
}

#[test]
fn onion_refuses_invalid_inputs_and_is_cancellable() {
    let mut doc = scene();
    let state = doc.inspect();
    for invalid in [
        json!({"op":"set_onion","id":"mark","enabled":true,"solo":true}),
        json!({"op":"set_onion","id":"mark","solo":false}),
        json!({"op":"set_onion","id":"mark","enabled":null}),
    ] {
        assert!(
            doc.edit(&[json!({"op":"set_onion","id":"mark"}), invalid])
                .is_err()
        );
        assert_eq!(doc.inspect(), state);
    }
    for options in [
        OnionOptions {
            frame: 7,
            ..Default::default()
        },
        OnionOptions {
            before: 0,
            after: 0,
            ..Default::default()
        },
        OnionOptions {
            before: 13,
            ..Default::default()
        },
        OnionOptions {
            opacity: 1.01,
            ..Default::default()
        },
        OnionOptions {
            before_color: "#zz0011",
            ..Default::default()
        },
        OnionOptions {
            board: Some("missing"),
            ..Default::default()
        },
    ] {
        assert!(doc.render_onion(options).is_err());
    }
    let mut polls = 0;
    let error = doc
        .render_onion_with_cancel(
            OnionOptions {
                frame: 3,
                ..Default::default()
            },
            || {
                polls += 1;
                polls == 4
            },
        )
        .unwrap_err();
    assert!(error.contains("cancelled"));
}
