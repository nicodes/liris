use super::*;

use crate::{
    audio::{self, WavPlacement},
    png_render::encode_png,
    raster::SequencePlacement,
};
use serde_json::json;

fn picture(id: &str, color: impl Fn(u8) -> [u8; 4]) -> SequencePlacement {
    let frames = (0..12)
        .map(|index| {
            (
                format!("frame{index:03}.png"),
                encode_png(2, 2, color(index).repeat(4)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    SequencePlacement::new(&frames, id, 0, 0.0, 0.0).unwrap()
}

fn seed() -> Document {
    let mut doc = Document::new(2, 2).unwrap();
    doc.set_timeline(super::super::Timeline {
        fps: 24.0,
        frames: 12,
    })
    .unwrap();
    doc.apply_sequence(picture("west", |index| [60 + index, 100, 140, 255]))
        .unwrap();
    doc.apply_sequence(picture("east", |index| [155, 70 + index, 30, 255]))
        .unwrap();
    doc.apply_sequence(picture("closer", |index| [25, 100, 177 + index, 255]))
        .unwrap();
    doc.edit(&[
        json!({"op":"set","id":"east","visible":false}),
        json!({"op":"set","id":"closer","visible":false}),
    ])
    .unwrap();
    let audio = audio::tests::tone(1, 48_000, 24_000);
    doc.apply_wav(WavPlacement::new(&audio, "recorder", 0).unwrap())
        .unwrap();
    doc
}

fn edit(value: Value) -> Value {
    json!({"op":"edit_multicam","edit":value})
}

fn create() -> Value {
    edit(json!({
        "kind":"create","id":"program","start":2,"end":10,"audio":"recorder",
        "angles":[{"layer":"west","offset":2},{"layer":"east","offset":-3}],
    }))
}

fn cuts() -> Vec<Value> {
    vec![
        create(),
        edit(json!({"kind":"switch","frame":5,"angle":"east"})),
        edit(json!({"kind":"switch","frame":8,"angle":"west"})),
    ]
}

fn pixel(png: &[u8]) -> [u8; 4] {
    let (_, _, samples) = decode_rgba(png, false).unwrap();
    samples[..4].try_into().unwrap()
}

fn rendered(doc: &Document, frame: u32) -> [u8; 4] {
    pixel(
        &doc.at_frame(frame)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap(),
    )
}

#[test]
fn multicam_render_switches_on_exact_boundaries_with_continuous_unmodified_audio() {
    let mut doc = seed();
    let mix = doc.bounce_wav(None, None).unwrap();
    doc.edit(&cuts()).unwrap();
    for (frame, expected) in [
        (2, [62, 100, 140, 255]),
        (4, [64, 100, 140, 255]),
        (5, [155, 70, 30, 255]),
        (7, [155, 72, 30, 255]),
        (8, [68, 100, 140, 255]),
        (9, [69, 100, 140, 255]),
    ] {
        assert_eq!(pixel(&doc.multicam_png(frame, None).unwrap()), expected);
        assert_eq!(rendered(&doc, frame), expected);
    }
    assert!(doc.multicam_png(4, Some("east")).is_err());
    assert!(doc.multicam_png(10, None).is_err());
    assert_eq!(doc.bounce_wav(None, None).unwrap(), mix);
    let report = doc.inspect();
    assert_eq!(report["audio"]["clips"].as_array().unwrap().len(), 1);
    assert_eq!(report["multicam"]["audio"], "recorder");
    assert!(!report["layers"][0]["visible"].as_bool().unwrap());
    assert_eq!(
        doc.export_fcpxml().unwrap_err(),
        doc.export_otio().unwrap_err()
    );
    assert!(
        doc.export_otio()
            .unwrap_err()
            .contains("cannot preserve multicam")
    );
}

#[test]
fn multicam_grades_survive_reload_and_replacement_changes_every_referenced_cut() {
    let mut doc = seed();
    doc.edit(&cuts()).unwrap();
    doc.edit(&[
        edit(json!({"kind":"set_grade","angle":"east","grade":{"saturation":0}})),
        edit(json!({"kind":"set_grade","frame":5,"grade":{"exposure":1.0}})),
    ])
    .unwrap();
    let angle = pixel(&doc.multicam_png(5, Some("east")).unwrap());
    let program = rendered(&doc, 5);
    let sampled = doc.at_frame(5).unwrap();
    assert_eq!(
        serde_json::to_value(&sampled).unwrap(),
        serde_json::to_value(&doc).unwrap()
    );
    assert_eq!(angle[0], angle[1]);
    assert_eq!(angle[1], angle[2]);
    assert!(program[0] > angle[0]);
    assert_eq!(rendered(&doc, 8), [68, 100, 140, 255]);
    let reopened = serde_json::from_slice::<Document>(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(rendered(&reopened, 5), program);
    let mut doc = reopened;
    doc.edit(&[edit(
        json!({"kind":"set_angle","angle":"east","layer":"closer"}),
    )])
    .unwrap();
    assert_ne!(rendered(&doc, 5), program);
    assert_eq!(doc.inspect_multicam()["cuts"][1]["angle"], "closer");
    assert_eq!(
        doc.inspect_multicam()["angles"][1]["grade"]["saturation"],
        0.0
    );
    doc.edit(&[edit(json!({"kind":"set_range","start":3,"end":9}))])
        .unwrap();
    assert_eq!(rendered(&doc, 3), [63, 100, 140, 255]);
    doc.edit(&[edit(json!({"kind":"remove"}))]).unwrap();
    assert!(doc.inspect_multicam().is_null());
    assert!(doc.inspect()["layers"][0]["visible"].as_bool().unwrap());
    assert!(!doc.inspect()["layers"][1]["visible"].as_bool().unwrap());
    assert!(!doc.inspect()["layers"][2]["visible"].as_bool().unwrap());
}

#[test]
fn multicam_rejects_uncovered_offsets_outside_ranges_and_dangling_references_atomically() {
    let mut doc = seed();
    doc.edit(&cuts()).unwrap();
    let previous = doc.inspect();
    for (change, reason) in [
        (
            edit(json!({"kind":"set_angle","angle":"east","offset":-6})),
            "no source coverage",
        ),
        (
            edit(json!({"kind":"set_angle","angle":"west","layer":"east"})),
            "separate timed",
        ),
        (
            edit(json!({"kind":"switch","frame":10,"angle":"east"})),
            "within the multicam program",
        ),
        (
            edit(json!({"kind":"remove_cut","frame":2})),
            "first camera choice",
        ),
        (
            edit(json!({"kind":"set_range","start":2,"end":13})),
            "layer span",
        ),
        (
            edit(json!({"kind":"set_grade","angle":"east","grade":{"exposure":4.1}})),
            "between -4 and 4",
        ),
        (
            json!({"op":"set_timeline","fps":25,"frames":12}),
            "frame rate",
        ),
        (json!({"op":"set","id":"west","visible":true}), "is hidden"),
        (json!({"op":"delete","id":"west"}), "unknown layer"),
        (json!({"op":"remove_clip","id":"recorder"}), "audio"),
    ] {
        let error = doc.edit(&[change]).unwrap_err();
        assert!(error.contains(reason), "{error:?} lacks {reason:?}");
        assert_eq!(doc.inspect(), previous);
    }
}

#[test]
fn apng_tracks_cuts_and_grades_between_static_camera_sources() {
    let mut doc = Document::new(2, 2).unwrap();
    doc.set_timeline(super::super::Timeline {
        fps: 24.0,
        frames: 12,
    })
    .unwrap();
    for (id, rgba) in [("west", [60, 100, 140, 255]), ("east", [155, 70, 30, 255])] {
        doc.apply_sequence(picture(id, |_| rgba)).unwrap();
    }
    doc.edit(&[
        edit(json!({"kind":"create","id":"program","start":0,"end":12,
            "angles":[{"layer":"west","offset":0},{"layer":"east","offset":0}]})),
        edit(json!({"kind":"switch","frame":4,"angle":"east"})),
        edit(json!({"kind":"switch","frame":8,"angle":"west"})),
        edit(json!({"kind":"set_grade","frame":8,"grade":{"exposure":-0.75}})),
    ])
    .unwrap();
    let bytes = doc
        .render_apng(crate::AnimationOptions::default(), 0)
        .unwrap();
    let mut png = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut rgba = vec![0; png.output_buffer_size().unwrap()];
    let mut frame = 0;
    for _ in 0..png.info().animation_control.unwrap().num_frames {
        png.next_frame(&mut rgba).unwrap();
        let info = png.info().frame_control.unwrap();
        let ticks = u32::from(info.delay_num) * 24;
        assert_eq!(ticks % u32::from(info.delay_den), 0);
        for _ in 0..ticks / u32::from(info.delay_den) {
            assert_eq!(rgba[..4], rendered(&doc, frame));
            frame += 1;
        }
    }
    assert_eq!(frame, 12);
}
