use std::io::{Cursor, Read};

use serde_json::json;
use zip::ZipArchive;

use super::*;
use crate::{
    audio::{WavPlacement, tests::tone},
    png_render::encode_png,
    raster::SequencePlacement,
};

fn scene() -> Document {
    let mut doc = Document::new(4, 3).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":30_000.0/1001.0,"frames":12})])
        .unwrap();
    let frames = (0..6)
        .map(|i| {
            (
                format!("pic{i}.png"),
                encode_png(4, 3, [20 + i * 30, 132, 58, 255].repeat(12)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    for (id, start) in [("primary", 0), ("upper", 3)] {
        doc.apply_sequence(SequencePlacement::new(&frames, id, start, 0.0, 0.0).unwrap())
            .unwrap();
    }
    // The MOV must retain the final sample beyond floor(6*48000/(30000/1001)).
    doc.apply_wav(WavPlacement::new(&tone(2, 48_000, 9610), "paired", 0).unwrap())
        .unwrap();
    doc.apply_wav(WavPlacement::new(&tone(1, 48_000, 300), "cue", 1601).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"link","id":"primary","clip":"paired"}),
        json!({"op":"set_span","id":"primary","start":2,"end":6}),
        json!({"op":"set_span","id":"upper","start":3,"end":5}),
        json!({"op":"set","id":"primary","name":"A & B \"<Review>\""}),
    ])
    .unwrap();
    doc
}

fn entry(zip: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
    let mut data = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut data).unwrap();
    data
}

#[test]
fn fcpxml_preserves_primary_ranges_connected_offsets_and_full_source_audio() {
    let doc = scene();
    let bytes = doc.export_fcpxml().unwrap();
    assert_eq!(bytes, doc.export_fcpxml().unwrap());
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(zip.len(), 3);
    let xml = String::from_utf8(entry(&mut zip, "timeline.fcpxml")).unwrap();
    let xml = xml.replace("<!DOCTYPE fcpxml>\n", "");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let root = parsed.root_element();
    assert_eq!(root.attribute("version"), Some("1.10"));
    let format = root
        .descendants()
        .find(|node| node.has_tag_name("format"))
        .unwrap();
    assert_eq!(format.attribute("frameDuration"), Some("1001/30000s"));
    let sequence = root
        .descendants()
        .find(|node| node.has_tag_name("sequence"))
        .unwrap();
    assert_eq!(sequence.attribute("duration"), Some("1001/2500s"));
    let parent = sequence
        .descendants()
        .find(|node| node.attribute("name") == Some("A & B \"<Review>\""))
        .unwrap();
    assert_eq!(parent.attribute("start"), Some("1001/15000s"));
    assert_eq!(parent.attribute("srcEnable"), Some("all"));
    let connected = parent
        .children()
        .find(|node| node.has_tag_name("asset-clip"))
        .unwrap();
    assert_eq!(connected.attribute("name"), Some("upper"));
    assert_eq!(connected.attribute("lane"), Some("1"));
    assert_eq!(connected.attribute("offset"), Some("1001/10000s"));
    assert_eq!(connected.attribute("srcEnable"), Some("video"));
    assert_eq!(connected.attribute("ref"), parent.attribute("ref"));
    let cue = sequence
        .descendants()
        .find(|node| node.attribute("name") == Some("cue"))
        .unwrap();
    assert_eq!(cue.parent_element().unwrap().tag_name().name(), "gap");
    assert_eq!(cue.attribute("offset"), Some("1601/48000s"));
    assert_eq!(cue.attribute("duration"), Some("1/160s"));
    assert_eq!(cue.attribute("srcEnable"), Some("audio"));
    let mov = Document::from_mov(&entry(&mut zip, "media/clip-1.mov"), "reopened").unwrap();
    assert_eq!(mov.require_timeline().unwrap().frames, 6);
    assert_eq!(mov.bounce_wav(None, None).unwrap(), tone(2, 48_000, 9610));
    assert_eq!(entry(&mut zip, "media/audio-1.wav"), tone(1, 48_000, 300));
}

#[test]
fn fcpxml_rejects_unrepresentable_state_and_honors_cancellation() {
    let mut doc = scene();
    let mut calls = 0;
    let error = doc
        .export_fcpxml_cancellable(|| {
            calls += 1;
            calls > 10
        })
        .unwrap_err();
    assert!(error.contains("cancelled"));
    doc.edit(&[json!({"op":"set_clip","id":"cue","gain_db":-2.0})])
        .unwrap();
    let error = doc.export_fcpxml().unwrap_err();
    assert!(error.contains("gain"), "{error}");
}

#[test]
fn fcpxml_converts_full_mono_float_soundtrack_with_the_shared_pcm_mixer() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"unlink","id":"primary"}),
        json!({"op":"remove_clip","id":"paired"}),
        json!({"op":"remove_clip","id":"cue"}),
        json!({"op":"clear_span","id":"primary"}),
    ])
    .unwrap();

    let samples = 9609_u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    for value in [16_u32, 0x10003, 48_000, 192_000, 0x200004] {
        wav.extend_from_slice(&value.to_le_bytes());
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 4).to_le_bytes());
    for i in 0..samples {
        let value = if i % 2 == 0 { 1.25_f32 } else { -0.25 };
        wav.extend_from_slice(&value.to_le_bytes());
    }
    doc.apply_wav(WavPlacement::new(&wav, "voice", 0).unwrap())
        .unwrap();
    doc.edit(&[json!({"op":"link","id":"primary","clip":"voice"})])
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(doc.export_fcpxml().unwrap())).unwrap();
    let mov = Document::from_mov(&entry(&mut zip, "media/clip-1.mov"), "reopened").unwrap();
    assert_eq!(
        mov.bounce_wav(None, None).unwrap(),
        doc.bounce_wav(None, None).unwrap()
    );
}
