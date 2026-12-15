use serde_json::json;

use crate::{AnimationOptions, CaptionFormat, Document};

fn cut() -> Document {
    let mut doc = Document::new(320, 180).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":96})])
        .unwrap();
    doc
}

#[test]
fn captions_round_trip_utf8_and_snap_half_open_boundaries() {
    let mut doc = cut();
    let source = "\u{feff}1\r\n00:00:00,013 --> 00:00:00,040\r\nAlpée &amp; vallée\r\nשָׁלוֹם\r\n\r\n2\r\n00:00:00,042 --> 00:00:00,062\r\nPause\r\n";
    doc.edit(&[json!({"op":"import_captions","track":"srt","name":"Original","language":"fr","format":"srt","source":source})]).unwrap();
    let read = doc.read_captions().unwrap();
    let cues = &read["tracks"][0]["cues"];
    assert_eq!(cues[0]["start"], 0);
    assert_eq!(cues[0]["end"], 1);
    assert_eq!(cues[0]["text"], "Alpée & vallée\nשָׁלוֹם");
    assert_eq!(cues[1]["start"], 1);
    assert_eq!(cues[1]["end"], 2);
    let vtt = doc.export_captions("srt", CaptionFormat::Vtt).unwrap();
    assert_eq!(
        vtt,
        "WEBVTT\n\n00:00:00.000 --> 00:00:00.042\nAlpée &amp; vallée\nשָׁלוֹם\n\n00:00:00.042 --> 00:00:00.083\nPause\n\n"
    );
    doc.edit(&[json!({"op":"import_captions","track":"vtt","name":"Roundtrip","format":"vtt","source":vtt})]).unwrap();
    assert_eq!(doc.read_captions().unwrap()["tracks"][1]["cues"], *cues);
    let reopened: Document = serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
    assert_eq!(
        doc.read_captions().unwrap(),
        reopened.read_captions().unwrap()
    );
}

#[test]
fn captions_reject_ambiguous_imports_and_locked_or_out_of_range_edits() {
    let mut doc = cut();
    let baseline = doc.inspect();
    for body in [
        "STYLE\n::cue { color: red }\n\n00:00.000 --> 00:00.150\nCaption",
        "00:00.000 --> 00:00.150 line:20%\nCaption",
        "00:00.000 --> 00:00.150\n<i>Caption</i>",
        "00:00.000 --> 00:00.150\nA\n\n00:00.090 --> 00:00.250\nB",
        "00:03.000 --> 00:04.050\nCaption",
    ] {
        let change = json!({"op":"import_captions","track":"vtt","name":"Source","format":"vtt","source":format!("WEBVTT\n\n{body}")});
        assert!(doc.edit(&[change]).is_err(), "{body}");
        assert_eq!(doc.inspect(), baseline);
    }
    doc.edit(&[
        json!({"op":"add_caption_track","id":"en","name":"English","language":"en"}),
        json!({"op":"add_caption","track":"en","id":"a","start":3,"end":12,"text":"A"}),
        json!({"op":"split_caption","track":"en","id":"a","frame":7,"new_id":"b"}),
        json!({"op":"set_caption_track","id":"en","locked":true}),
    ])
    .unwrap();
    for change in [
        json!({"op":"set_caption","track":"en","id":"b","text":"B"}),
        json!({"op":"remove_caption_track","id":"en"}),
        json!({"op":"set_timeline","fps":24,"frames":11}),
    ] {
        assert!(doc.edit(&[change]).is_err());
    }
    let saved = doc.read_captions().unwrap();
    assert_eq!(saved["tracks"][0]["cues"][0]["end"], 7);
    assert_eq!(saved["tracks"][0]["cues"][1]["start"], 7);
}

#[test]
fn captions_burn_on_the_selected_board_and_titles_remain_editable() {
    let mut doc = cut();
    doc.edit(&[
        json!({"op":"add_board","id":"crop","name":"Crop","x":48.5,"y":23.25,"width":120,"height":80}),
        json!({"op":"add_caption_track","id":"en","name":"English"}),
        json!({"op":"set_caption_track","id":"en","style":{"size":0.11,"margin":0.1,"align":"right","anchor":"bottom","fill":"#ffdd88"}}),
        json!({"op":"add_caption","track":"en","id":"greeting","start":1,"end":3,"text":"Café\nValley"}),
        json!({"op":"add_title","id":"intro","text":"Snowline","start":0,"end":1,"x":10,"y":16,"size":18,"fill":"#ffffff"}),
        json!({"op":"set_text","id":"intro","text":"Above the snowline"}),
    ]).unwrap();
    assert_eq!(
        doc.inspect()["layers"][0]["typography"]["text"],
        "Above the snowline"
    );
    assert!(
        doc.at_frame(0).unwrap().inspect()["layers"][0]["visible"]
            .as_bool()
            .unwrap()
    );
    assert!(
        !doc.at_frame(1).unwrap().inspect()["layers"][0]["visible"]
            .as_bool()
            .unwrap()
    );
    let clean = doc
        .at_frame(1)
        .unwrap()
        .render_png(Some("crop"), 1, None)
        .unwrap();
    let burned = doc
        .at_frame_with_captions(1, Some("crop"), "en")
        .unwrap()
        .render_png(Some("crop"), 1, None)
        .unwrap();
    assert_ne!(clean, burned);
    assert!(
        doc.caption_overlay(0, Some("crop"), "en")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    let overlay = doc.caption_overlay(2, Some("crop"), "en").unwrap();
    assert_eq!(overlay.as_array().unwrap().len(), 2);
    assert_eq!(overlay[1]["fill"], "#ffdd88");
    let rect = &overlay[0];
    let x = rect["x"].as_f64().unwrap();
    let y = rect["y"].as_f64().unwrap();
    assert!((x + rect["width"].as_f64().unwrap() - 160.5).abs() < 1e-9);
    assert!((y + rect["height"].as_f64().unwrap() - 95.25).abs() < 1e-9);
    assert_eq!(
        doc.at_frame_with_captions(3, Some("crop"), "en")
            .unwrap()
            .render_png(Some("crop"), 1, None)
            .unwrap(),
        clean
    );
    let options = AnimationOptions {
        board: Some("crop"),
        from: Some(0),
        to: Some(3),
        ..Default::default()
    };
    let movie = doc
        .render_mov_with_captions_cancellable(options, 90, false, "en", || false)
        .unwrap();
    assert_ne!(movie, doc.render_mov(options, 90, false).unwrap());
    doc.edit(&[json!({"op":"set_caption_track","id":"en","enabled":false})])
        .unwrap();
    assert!(doc.at_frame_with_captions(1, None, "en").is_err());
    assert!(
        !doc.export_captions("en", CaptionFormat::Vtt)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn captions_fractional_frame_rate_sidecar_round_trip_retains_exact_frames() {
    let fps = 30_000.0 / 1_001.0;
    let mut doc = Document::new(200, 100).unwrap();
    doc.edit(&[
        json!({"op":"set_timeline","fps":fps,"frames":80_000}),
        json!({"op":"add_caption_track","id":"original","name":"Original"}),
        json!({"op":"add_caption","track":"original","id":"a","start":14_489,"end":16_000,"text":"Montagne"}),
        json!({"op":"add_caption","track":"original","id":"b","start":16_000,"end":16_003,"text":"Descent"}),
    ]).unwrap();
    let sidecar = doc.export_captions("original", CaptionFormat::Vtt).unwrap();
    doc.edit(&[json!({"op":"import_captions","track":"copy","name":"Copy","format":"vtt","source":sidecar})]).unwrap();
    let tracks = doc.read_captions().unwrap();
    for index in 0..2 {
        for key in ["start", "end", "text"] {
            assert_eq!(
                tracks["tracks"][0]["cues"][index][key],
                tracks["tracks"][1]["cues"][index][key]
            );
        }
    }
}

#[test]
fn captions_keep_the_selected_project_font_after_title_removal() {
    let mut doc = cut();
    doc.edit(&[
        json!({"op":"add_title","id":"temporary","text":"Title","x":0,"y":0,"size":18,"start":0,"end":12}),
        json!({"op":"add_caption_track","id":"en","name":"English"}),
        json!({"op":"add_caption","track":"en","id":"a","start":0,"end":2,"text":"Névé"}),
    ]).unwrap();
    let font = doc.inspect()["layers"][0]["typography"]["font"]
        .as_str()
        .unwrap()
        .to_owned();
    doc.edit(&[
        json!({"op":"set_caption_track","id":"en","style":{"font":font,"size":0.06}}),
        json!({"op":"set_caption_track","id":"en","style":{"margin":0.11}}),
        json!({"op":"delete","id":"temporary"}),
    ])
    .unwrap();
    let wire = serde_json::to_value(&doc).unwrap();
    assert_eq!(wire["font_assets"][0]["asset"], font);
    let reopened: Document = serde_json::from_value(wire).unwrap();
    let style = &reopened.read_captions().unwrap()["tracks"][0]["style"];
    assert_eq!(style["font"], font);
    assert_eq!(style["size"], 0.06);
    assert_eq!(style["margin"], 0.11);
    assert_eq!(
        reopened
            .caption_overlay(1, None, "en")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    doc.edit(&[json!({"op":"set_caption_track","id":"en","style":{"font":""}})])
        .unwrap();
    assert!(serde_json::to_value(doc).unwrap()["font_assets"].is_null());
}
