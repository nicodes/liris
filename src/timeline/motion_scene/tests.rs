use super::*;
use crate::raster::decode_rgba;

fn make_scene() -> Document {
    let mut doc = Document::new(120, 80).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":18})])
        .unwrap();
    doc
}

fn edit(edit: Value) -> Value {
    json!({"op":"edit_motion","edit":edit})
}

fn rect(id: &str, x: i32, y: i32, w: u32, h: u32, paint: &str) -> Value {
    json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":w,"height":h,"fill":paint})
}

fn mask(layer: &str, frame: u32, x: u32, opacity: f64) -> Value {
    edit(
        json!({"kind":"set_mask_key","layer":layer,"key":{"frame":frame,"value":{
            "x":x,"y":4,"width":46,"height":46,"opacity":opacity
        }}}),
    )
}

fn pixels(doc: &Document, frame: u32) -> Vec<u8> {
    let png = doc
        .at_frame(frame)
        .unwrap()
        .render_png(None, 1, None)
        .unwrap();
    let (width, height, rgba) = decode_rgba(&png, false).unwrap();
    assert_eq!((width, height), (120, 80));
    rgba
}

fn bounds(rgba: &[u8]) -> [usize; 4] {
    let mut bounds = [120, 80, 0, 0];
    for (index, p) in rgba
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, pixel)| pixel[3] != 0)
    {
        let (x, y) = (index % 120, index / 120);
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x + 1);
        bounds[3] = bounds[3].max(y + 1);
        assert_ne!(p[3], 0);
    }
    bounds
}

fn pixel(rgba: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y * 120 + x) * 4;
    rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn motion_scene_keyed_mask_and_animated_track_matte_hold_their_endpoints() {
    let mut doc = make_scene();
    doc.edit(&[
        rect("card", 18, 12, 84, 56, "#ce7140"),
        rect("shutter", 23, 5, 50, 70, "#aaaaaa"),
        json!({"op":"set_key","id":"shutter","frame":0,"x":23}),
        json!({"op":"set_key","id":"shutter","frame":12,"x":47}),
        mask("card", 0, 4, 1.0),
        mask("card", 12, 30, 0.4),
        edit(
            json!({"kind":"set_matte","layer":"card","matte":{"source":"shutter","mode":"alpha"}}),
        ),
    ])
    .unwrap();
    for (frame, region, alpha) in [
        (0, [23, 16, 68, 62], 255_i16),
        (6, [35, 16, 81, 62], 179),
        (12, [48, 16, 94, 62], 102),
        (17, [48, 16, 94, 62], 102),
    ] {
        let rgba = pixels(&doc, frame);
        assert_eq!(bounds(&rgba), region, "frame {frame}");
        let center = pixel(&rgba, (region[0] + region[2]) / 2, 39);
        assert!(
            (i16::from(center[3]) - alpha).abs() <= 1,
            "frame {frame}: {center:?}"
        );
    }
    let sample = doc.inspect_motion(Some(6)).unwrap();
    assert_eq!(sample["sample"]["layers"]["card"]["mask"]["x"], 17.0);
    assert!(
        (sample["sample"]["layers"]["card"]["mask"]["opacity"]
            .as_f64()
            .unwrap()
            - 0.7)
            .abs()
            < 1e-9
    );
    let reopened: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(pixels(&doc, 6), pixels(&reopened, 6));
    assert!(
        doc.export_otio()
            .unwrap_err()
            .contains("animated picture masks")
    );
    assert!(
        doc.export_fcpxml()
            .unwrap_err()
            .contains("animated picture masks")
    );
}

#[test]
fn motion_scene_all_mattes_handle_source_alpha_luma_and_absence() {
    let mut doc = make_scene();
    doc.edit(&[
        rect("card", 8, 8, 80, 64, "#ff8000"),
        rect("gray", 30, 12, 50, 56, "#aaaaaa"),
        json!({"op":"set","id":"gray","opacity":0.5}),
        json!({"op":"set_span","id":"gray","start":0,"end":12}),
    ])
    .unwrap();
    for (mode, inside, outside, end) in [
        ("alpha", 128_i16, 0_i16, 0_i16),
        ("alpha_inverted", 127, 255, 255),
        ("luma", 85, 0, 0),
        ("luma_inverted", 170, 255, 255),
    ] {
        doc.edit(&[edit(
            json!({"kind":"set_matte","layer":"card","matte":{"source":"gray","mode":mode}}),
        )])
        .unwrap();
        let rgba = pixels(&doc, 6);
        let inside_pixel = pixel(&rgba, 55, 40);
        assert!(
            (i16::from(inside_pixel[3]) - inside).abs() <= 1,
            "{mode} {inside_pixel:?}"
        );
        assert!(
            (i16::from(pixel(&rgba, 10, 40)[3]) - outside).abs() <= 1,
            "{mode}"
        );
        assert!(
            (i16::from(pixel(&pixels(&doc, 12), 55, 40)[3]) - end).abs() <= 1,
            "{mode}"
        );
        assert_eq!(pixel(&rgba, 100, 40)[3], 0, "{mode}");
    }
}

#[test]
fn motion_scene_camera_and_light_match_the_planar_reference_and_preserve_screen_space() {
    let mut doc = make_scene();
    doc.edit(&[
        rect("card",40,25,40,30,"#ce7140"),
        rect("hud",1,1,2,2,"#ffffff"),
        edit(json!({"kind":"set_depth_key","layer":"card","key":{"frame":0,"value":0}})),
        edit(json!({"kind":"set_camera_key","key":{"frame":0,"value":{"x":60,"y":40,"zoom":80,"distance":80}}})),
        edit(json!({"kind":"set_camera_key","key":{"frame":12,"value":{"x":72,"y":40,"zoom":120,"distance":80}}})),
        edit(json!({"kind":"set_light_key","key":{"frame":0,"value":{"intensity":1,"color":[1,1,1]}}})),
        edit(json!({"kind":"set_light_key","key":{"frame":12,"value":{"intensity":0.4,"color":[1,1,1]}}})),
    ]).unwrap();
    for (frame, region, expected) in [
        (0, [40, 25, 80, 55], [206, 113, 64, 255]),
        (6, [27, 21, 78, 59], [144, 79, 45, 255]),
        (12, [12, 17, 72, 63], [82, 45, 26, 255]),
    ] {
        let mut rgba = pixels(&doc, frame);
        assert_eq!(pixel(&rgba, 1, 1), [255; 4]);
        for y in 1..3 {
            for x in 1..3 {
                rgba[(y * 120 + x) * 4 + 3] = 0;
            }
        }
        let center = pixel(&rgba, (region[0] + region[2]) / 2, 40);
        assert!(
            center
                .into_iter()
                .zip(expected)
                .all(|(a, b)| a.abs_diff(b) <= 1),
            "{frame}: {center:?}"
        );
        assert_eq!(bounds(&rgba), region, "frame {frame}");
    }
    assert_eq!(pixels(&doc, 12), pixels(&doc, 17));
}

#[test]
fn motion_scene_rejects_invalid_rig_perspective_and_matte_cycles_atomically() {
    let mut doc = make_scene();
    doc.edit(&[
        rect("a",8,8,50,40,"#ff0000"),
        rect("b",16,16,50,40,"#00ff00"),
        edit(json!({"kind":"set_matte","layer":"a","matte":{"source":"b","mode":"alpha"}})),
        edit(json!({"kind":"set_depth_key","layer":"a","key":{"frame":0,"value":0}})),
        edit(json!({"kind":"set_camera_key","key":{"frame":0,"value":{"x":60,"y":40,"zoom":80,"distance":80}}})),
    ]).unwrap();
    let old = doc.inspect();
    for change in [
        edit(json!({"kind":"set_matte","layer":"b","matte":{"source":"a","mode":"alpha"}})),
        edit(json!({"kind":"set_depth_key","layer":"a","key":{"frame":3,"value":-90}})),
        edit(
            json!({"kind":"set_mask_key","layer":"a","key":{"frame":18,"value":{"x":0,"y":0,"width":4,"height":4,"opacity":1}}}),
        ),
        json!({"op":"delete","id":"b"}),
    ] {
        assert!(doc.edit(&[change]).is_err());
        assert_eq!(old, doc.inspect());
    }
    doc.edit(&[edit(json!({"kind":"clear_layer","layer":"a"}))])
        .unwrap();
    assert_eq!(pixel(&pixels(&doc, 6), 20, 20), [0, 255, 0, 255]);
}

#[test]
fn shape_masks_cut_an_ellipse_and_follow_the_picture_without_changing_keyed_masks() {
    let mut doc = make_scene();
    let add =
        json!({"id":"window","shape":"rectangle","mode":"add","x":0,"y":0,"width":40,"height":30});
    let cut = json!({"id":"hole","shape":"ellipse","mode":"subtract","x":12,"y":4,"width":18,"height":20});
    let stack =
        |shapes: Value| edit(json!({"kind":"set_mask_stack","layer":"badge","shapes":shapes}));
    doc.edit(&[
        rect("badge", 18, 10, 48, 30, "#ed6015"),
        json!({"op":"set_key","id":"badge","frame":0,"x":18}),
        json!({"op":"set_key","id":"badge","frame":12,"x":42}),
        stack(json!([add, cut])),
    ])
    .unwrap();
    let first = pixels(&doc, 0);
    assert_eq!(bounds(&first), [18, 10, 58, 40]);
    assert_eq!(pixel(&first, 38, 23)[3], 0);
    assert_eq!(pixel(&first, 20, 12)[3], 255);
    let coverage: f64 = first
        .chunks_exact(4)
        .map(|pixel| f64::from(pixel[3]) / 255.0)
        .sum();
    assert!((coverage - 918.87843).abs() < 5.0, "coverage {coverage}");
    let middle = pixels(&doc, 6);
    assert_eq!(bounds(&middle), [30, 10, 70, 40]);
    assert_eq!(pixel(&middle, 50, 23)[3], 0);
    let snapshot = doc.inspect();
    let preview = doc
        .preview_layer_masks("badge", json!([cut, add]), 0)
        .unwrap();
    let (_, _, reordered) = decode_rgba(&preview, false).unwrap();
    assert_eq!(pixel(&reordered, 38, 23)[3], 255);
    assert_eq!(bounds(&reordered), [18, 10, 66, 40]);
    let subtract = doc.preview_layer_masks("badge", json!([cut]), 0).unwrap();
    let (_, _, subtract) = decode_rgba(&subtract, false).unwrap();
    assert_eq!(bounds(&subtract), [18, 10, 66, 40]);
    assert_eq!(pixel(&subtract, 38, 23)[3], 0);
    assert_eq!(pixel(&subtract, 65, 23)[3], 255);
    assert_eq!(snapshot, doc.inspect());
    doc.edit(&[
        rect("cutter", 26, 10, 20, 30, "#ffffff"),
        stack(json!([cut])),
        edit(
            json!({"kind":"set_mask_key","layer":"badge","key":{"frame":0,
            "value":{"x":0,"y":0,"width":20,"height":30,"opacity":1}}}),
        ),
        edit(
            json!({"kind":"set_matte","layer":"badge","matte":{"source":"cutter","mode":"alpha"}}),
        ),
    ])
    .unwrap();
    let narrowed = pixels(&doc, 0);
    assert_eq!(bounds(&narrowed), [26, 10, 38, 40]);
    assert_eq!(pixel(&narrowed, 36, 23)[3], 0);
    doc.edit(&[stack(json!([]))]).unwrap();
    assert_eq!(pixel(&pixels(&doc, 0), 36, 23)[3], 255);
    assert!(
        doc.require_no_motion_exchange()
            .unwrap_err()
            .contains("picture masks")
    );
}

#[test]
fn shape_masks_reject_duplicate_ids_and_orphaned_targets() {
    let mut doc = make_scene();
    let shape =
        json!({"id":"hole","shape":"ellipse","mode":"subtract","x":1,"y":2,"width":12,"height":12});
    let stack = |layer: &str, shapes: Value| {
        edit(json!({"kind":"set_mask_stack","layer":layer,"shapes":shapes}))
    };
    doc.edit(&[rect("badge", 10, 10, 36, 36, "#123abc")])
        .unwrap();
    let before = doc.inspect();
    assert!(
        doc.edit(&[stack("badge", json!([shape, shape]))])
            .unwrap_err()
            .contains("distinct valid IDs")
    );
    assert!(doc.edit(&[stack("orphan", json!([shape]))]).is_err());
    assert_eq!(doc.inspect(), before);
}

#[test]
fn whole_stage_camera_frames_animated_picture_without_editing_layer_keys() {
    let mut doc = make_scene();
    doc.edit(&[
        rect("boat", 50, 28, 10, 12, "#ce7140"),
        json!({"op":"set_key","id":"boat","frame":0,"x":50}),
        json!({"op":"set_key","id":"boat","frame":12,"x":70}),
    ])
    .unwrap();
    let original = pixels(&doc, 12);
    assert_eq!(bounds(&original), [70, 28, 80, 40]);
    doc.edit(&[edit(json!({"kind":"add_stage_camera"}))])
        .unwrap();
    assert_eq!(original, pixels(&doc, 12));
    doc.edit(&[edit(
        json!({"kind":"set_stage_camera","frame":12,"x":80,"y":40,"zoom":200}),
    )])
    .unwrap();
    let inspection = doc.read_draw_camera(6).unwrap();
    assert_eq!(
        inspection["camera"],
        json!({"x":70.0,"y":40.0,"zoom_percent":150.0})
    );
    assert_eq!(inspection["bounds"]["x"], 30.0);
    assert_eq!(bounds(&pixels(&doc, 6)), [45, 22, 60, 40]);
    assert_eq!(bounds(&pixels(&doc, 12)), [40, 16, 60, 40]);
    assert_eq!(pixel(&pixels(&doc, 12), 48, 22), [206, 113, 64, 255]);

    let saved = doc.read_draw_camera(12).unwrap();
    assert!(doc.edit(&[edit(json!({"kind":"set_camera_key","key":{"frame":0,"value":{"x":60,"y":40,"zoom":80,"distance":80}}}))]).is_err());
    assert!(
        doc.edit(&[edit(
            json!({"kind":"set_depth_key","layer":"boat","key":{"frame":0,"value":0}})
        )])
        .is_err()
    );
    assert_eq!(doc.read_draw_camera(12).unwrap(), saved);
    doc.edit(&[
        edit(json!({"kind":"remove_stage_camera","frame":12})),
        edit(json!({"kind":"remove_stage_camera","frame":0})),
    ])
    .unwrap();
    assert_eq!(pixels(&doc, 12), original);
    assert_eq!(doc.inspect_motion(Some(12)).unwrap()["scene"], Value::Null);
}

/// A wall and a roof in one group: 10 to 30 across and 10 to 40 down, then 20 to the right.
fn make_house() -> Document {
    let mut doc = make_scene();
    doc.edit(&[
        rect("wall", 10, 10, 20, 20, "#ce7140"),
        rect("roof", 10, 30, 20, 10, "#402010"),
        json!({"op":"group","id":"house","members":["wall","roof"]}),
        json!({"op":"transform","id":"house","matrix":[1,0,0,1,20,0]}),
    ])
    .unwrap();
    doc
}

fn camera(x: u32) -> Value {
    edit(json!({"kind":"set_camera_key","key":{"frame":0,
        "value":{"x":x,"y":40,"zoom":160,"distance":80}}}))
}

fn depth(layer: &str) -> Value {
    edit(json!({"kind":"set_depth_key","layer":layer,"key":{"frame":0,"value":0}}))
}

fn matte(layer: &str, source: &str) -> Value {
    edit(json!({"kind":"set_matte","layer":layer,"matte":{"source":source,"mode":"alpha"}}))
}

#[test]
fn effects_treat_a_group_as_one_picture() {
    let house = make_house();
    assert_eq!(bounds(&pixels(&house, 0)), [30, 10, 50, 40]);

    let mut masked = house.clone();
    masked
        .edit(&[edit(json!({"kind":"set_mask_key","layer":"house",
            "key":{"frame":0,"value":{"x":10,"y":0,"width":10,"height":80,"opacity":1}}}))])
        .unwrap();
    assert_eq!(bounds(&pixels(&masked, 0)), [30, 10, 40, 40]);

    let mut near = house.clone();
    near.edit(&[depth("house"), camera(60)]).unwrap();
    assert_eq!(bounds(&pixels(&near, 0)), [0, 0, 40, 40]);

    let mut cut = house.clone();
    cut.edit(&[
        rect("hole", 35, 20, 50, 15, "#ffffff"),
        matte("house", "hole"),
    ])
    .unwrap();
    assert_eq!(bounds(&pixels(&cut, 0)), [35, 20, 50, 35]);

    let mut soft = house.clone();
    soft.edit(&[json!({"op":"edit_expression","edit":{"kind":"blur","layer":"house","radius":2}})])
        .unwrap();
    let soft = pixels(&soft, 0);
    assert!(bounds(&soft)[0] < 30);
    // One picture blurs as one: no seam between the wall and the roof.
    assert_eq!(pixel(&soft, 40, 30)[3], 255);
}

#[test]
fn effects_inside_a_moved_group_use_the_artboard() {
    let mut flat = make_scene();
    flat.edit(&[
        rect("wall", 30, 10, 20, 20, "#ce7140"),
        depth("wall"),
        camera(60),
    ])
    .unwrap();
    let mut nested = make_house();
    nested
        .edit(&[
            json!({"op":"set","id":"roof","visible":false}),
            depth("wall"),
            camera(60),
        ])
        .unwrap();
    assert_eq!(pixels(&nested, 0), pixels(&flat, 0));

    // The source and the masked layer are in different groups with different places.
    let mut cut = make_house();
    cut.edit(&[
        rect("hole", 0, 0, 10, 10, "#ffffff"),
        rect("rest", 100, 0, 5, 5, "#ffffff"),
        json!({"op":"group","id":"tools","members":["hole","rest"]}),
        json!({"op":"transform","id":"tools","matrix":[2,0,0,2,35,5]}),
        matte("wall", "hole"),
    ])
    .unwrap();
    let cut = pixels(&cut, 0);
    assert_eq!(pixel(&cut, 34, 20)[3], 0);
    assert_eq!(pixel(&cut, 36, 20), [206, 113, 64, 255]);
    assert_eq!(pixel(&cut, 34, 35)[3], 255);
}

#[test]
fn effects_treat_a_composition_as_one_picture() {
    let mut doc = make_scene();
    doc.edit(&[
        rect("wall", 30, 10, 20, 20, "#ce7140"),
        rect("roof", 30, 30, 20, 10, "#402010"),
        json!({"op":"precompose","id":"house","name":"House","instance":"home","layers":["wall","roof"]}),
        depth("home"),
        camera(60),
    ])
    .unwrap();
    assert_eq!(bounds(&pixels(&doc, 0)), [0, 0, 40, 40]);
    let sharp = pixels(&doc, 0);
    doc.edit(&[json!({"op":"edit_expression","edit":{"kind":"blur","layer":"home","radius":3}})])
        .unwrap();
    assert_ne!(pixels(&doc, 0), sharp);
}

#[test]
fn effects_refuse_cycles_double_depth_and_clip_masks() {
    let mut doc = make_house();
    let fails = |doc: &mut Document, edits: &[Value], text: &str| {
        let error = doc.edit(edits).unwrap_err();
        assert!(error.contains(text), "{error}");
    };
    fails(&mut doc, &[matte("wall", "house")], "separate pictures");
    fails(&mut doc, &[matte("house", "wall")], "separate pictures");
    fails(
        &mut doc,
        &[depth("house"), depth("wall")],
        "has a depth already",
    );
    doc.edit(&[rect("hole", 0, 0, 10, 10, "#ffffff")]).unwrap();
    fails(
        &mut doc,
        &[matte("wall", "hole"), matte("hole", "house")],
        "cannot have or contain a track matte",
    );
    fails(
        &mut doc,
        &[
            json!({"op":"clip","id":"house","mask":"wall"}),
            depth("wall"),
        ],
        "clip mask",
    );
    fails(&mut doc, &[depth("nobody")], "unknown layer or group");
}

#[test]
fn keys_move_turn_scale_and_fade_a_group() {
    let key = |frame: u32, values: Value| {
        let mut key = json!({"op":"set_key","id":"house","frame":frame});
        key.as_object_mut()
            .unwrap()
            .extend(values.as_object().unwrap().clone());
        key
    };
    let mut doc = make_house();
    doc.edit(&[
        key(0, json!({"x":0,"opacity":1})),
        key(12, json!({"x":24,"opacity":0.5})),
    ])
    .unwrap();
    assert_eq!(bounds(&pixels(&doc, 0)), [30, 10, 50, 40]);
    assert_eq!(bounds(&pixels(&doc, 6)), [42, 10, 62, 40]);
    assert_eq!(pixel(&pixels(&doc, 12), 60, 20)[3], 128);
    // Only the evaluated frame moves. The saved place stays.
    assert_eq!(doc.bounds("house").unwrap().x, 30.0);

    let mut grown = make_house();
    grown
        .edit(&[key(0, json!({"scale_x":2,"scale_y":1}))])
        .unwrap();
    assert_eq!(bounds(&pixels(&grown, 0)), [20, 10, 60, 40]);
    let mut turned = make_house();
    turned
        .edit(&[key(0, json!({"rotation":90,"anchor_x":10,"anchor_y":10}))])
        .unwrap();
    assert_eq!(bounds(&pixels(&turned, 0)), [0, 10, 30, 30]);
    let mut gone = make_house();
    gone.edit(&[key(0, json!({"scale_x":0}))]).unwrap();
    assert!(pixels(&gone, 0).iter().all(|&value| value == 0));

    assert!(
        doc.edit(&[json!({"op":"ungroup","id":"house"})])
            .unwrap_err()
            .contains("remove the group's keys")
    );
    assert!(
        doc.edit(&[json!({"op":"set_timeline","fps":12,"frames":6})])
            .unwrap_err()
            .contains("keyframe 12 on group")
    );
    assert!(doc.require_no_motion_exchange().is_err());
    doc.edit(&[
        json!({"op":"remove_key","id":"house","frame":0}),
        json!({"op":"remove_key","id":"house","frame":12}),
        json!({"op":"ungroup","id":"house"}),
    ])
    .unwrap();
    assert_eq!(bounds(&pixels(&doc, 6)), [30, 10, 50, 40]);
}
