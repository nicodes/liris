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

#[test]
fn marker_range_matches_relative_pixels_and_tie_order() {
    let mut doc = scene();
    doc.edit(&[json!({"op":"set_key","id":"mark","frame":6,"x":6})])
        .unwrap();
    let options = OnionOptions {
        frame: 3,
        before: 2,
        after: 2,
        overlay_only: true,
        ..Default::default()
    };
    assert_eq!(
        doc.render_onion(options).unwrap(),
        doc.render_onion(OnionOptions {
            range: OnionRange::Fixed { from: 1, to: 5 },
            ..options
        })
        .unwrap(),
    );
    assert_eq!(
        doc.render_onion(OnionOptions {
            range: OnionRange::All,
            ..options
        })
        .unwrap(),
        doc.render_onion(OnionOptions {
            before: 3,
            after: 3,
            ..options
        })
        .unwrap(),
    );
    assert_eq!(
        neighbors(&doc, options, 0..=6),
        [(0, 3), (6, 3), (1, 2), (5, 2), (2, 1), (4, 1)],
    );
}

#[test]
fn marker_range_can_be_before_after_or_equal_to_playhead() {
    let doc = scene();
    let options = OnionOptions {
        frame: 3,
        overlay_only: true,
        ..Default::default()
    };
    for (range, x, expected) in [
        (OnionRange::Fixed { from: 0, to: 1 }, 0, [66, 133, 255, 30]),
        (OnionRange::Fixed { from: 5, to: 6 }, 18, [22, 184, 119, 30]),
    ] {
        let result = image(&doc, OnionOptions { range, ..options });
        assert_eq!(pixel(&result, x, 3), expected);
        assert_eq!(pixel(&result, 9, 3), [0; 4]);
    }
    let only_now = OnionOptions {
        range: OnionRange::Fixed { from: 3, to: 3 },
        ..options
    };
    assert!(image(&doc, only_now).iter().all(|&byte| byte == 0));
    let current = doc.at_frame(3).unwrap().render_png(None, 1, None).unwrap();
    assert_eq!(
        doc.render_onion(OnionOptions {
            overlay_only: false,
            ..only_now
        })
        .unwrap(),
        current
    );
}

#[test]
fn fixed_and_all_ranges_validate_before_render_and_skip_the_distance_to_them() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":1000000}),
        json!({"op":"set_key","id":"mark","frame":999999,"x":3}),
    ])
    .unwrap();
    let options = OnionOptions {
        overlay_only: true,
        keys_only: true,
        fade: false,
        ..Default::default()
    };
    for (range, message) in [
        (OnionRange::All, "exceeds 600"),
        (OnionRange::Fixed { from: 1, to: 601 }, "exceeds 600"),
        (OnionRange::Fixed { from: 2, to: 1 }, "ordered"),
        (
            OnionRange::Fixed {
                from: 0,
                to: 1000000,
            },
            "endpoints",
        ),
    ] {
        assert!(
            doc.render_onion(OnionOptions { range, ..options })
                .unwrap_err()
                .contains(message)
        );
    }
    let distant = OnionRange::Fixed {
        from: 999400,
        to: 999999,
    };
    let result = image(
        &doc,
        OnionOptions {
            range: distant,
            ..options
        },
    );
    assert_eq!(pixel(&result, 3, 3), [22, 184, 119, 89]);
    assert_eq!(pixel(&result, 10, 3), [0; 4]);

    let mut polls = 0;
    let result = doc.render_onion_with_cancel(
        OnionOptions {
            range: distant,
            ..options
        },
        || {
            polls += 1;
            polls == 2
        },
    );
    assert!(result.unwrap_err().contains("cancelled"));

    let mut single = Document::new(24, 12).unwrap();
    single
        .edit(&[json!({"op":"set_timeline","fps":12,"frames":1})])
        .unwrap();
    assert!(
        image(
            &single,
            OnionOptions {
                range: OnionRange::All,
                ..options
            }
        )
        .iter()
        .all(|&byte| byte == 0)
    );
}

#[test]
fn marker_range_obeys_existing_aggregate_render_budget() {
    let mut doc = Document::new(800, 800).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":600})])
        .unwrap();
    assert!(
        doc.render_onion(OnionOptions {
            range: OnionRange::All,
            overlay_only: true,
            ..Default::default()
        })
        .unwrap_err()
        .contains("pixel work budget")
    );
}
