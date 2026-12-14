use std::io::{Cursor, Read};

use serde_json::{Value, json};
use zip::ZipArchive;

use super::*;
use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

fn scene(width: u32, alpha: u8) -> (Document, Vec<(String, Vec<u8>)>) {
    let mut doc = Document::new(width, 3).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":30000.0/1001.0,"frames":12})])
        .unwrap();
    let frames = (0..6)
        .map(|i| {
            let png = encode_png(4, 3, [20 + i * 30, 132, 58, alpha].repeat(12)).unwrap();
            (format!("pic{i}.png"), png)
        })
        .collect::<Vec<_>>();
    add_sequence(&mut doc, &frames, "shot", 0);
    (doc, frames)
}

fn add_sequence(doc: &mut Document, frames: &[(String, Vec<u8>)], id: &str, start: u32) {
    doc.apply_sequence(SequencePlacement::new(frames, id, start, 0.0, 0.0).unwrap())
        .unwrap();
}

fn sound() -> Vec<u8> {
    let mut wav = Vec::new();
    let samples = 9609_u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    for field in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
        wav.extend_from_slice(&field.to_le_bytes());
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 4).to_le_bytes());
    wav.resize(44 + samples as usize * 4, 0);
    wav[44] = 23;
    wav
}

fn entry(zip: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

fn seconds(item: &Value) -> f64 {
    let duration = &item["source_range"]["duration"];
    duration["value"].as_f64().unwrap() / duration["rate"].as_f64().unwrap()
}

#[test]
fn portable_otio_preserves_sources_lanes_links_and_sample_gaps() {
    let (mut doc, frames) = scene(4, 255);
    add_sequence(&mut doc, &frames, "upper", 4);
    let wav = sound();
    for id in ["paired", "cue"] {
        doc.apply_wav(WavPlacement::new(&wav, id, 0).unwrap())
            .unwrap();
    }
    doc.edit(&[
        json!({"op":"link","id":"shot","clip":"paired"}),
        json!({"op":"set_span","id":"shot","start":1,"end":5}),
        json!({"op":"trim_clip","id":"cue","start":0,"end":1600}),
    ])
    .unwrap();

    let bytes = doc.export_otio().unwrap();
    assert_eq!(bytes, doc.export_otio().unwrap());
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(zip.file_names().count(), 3);
    let timeline: Value = serde_json::from_slice(&entry(&mut zip, "timeline.otio")).unwrap();
    assert_eq!(
        timeline["metadata"]["filmcraft"]["settings"]["frame_rate"],
        json!({"num":30000, "den":1001})
    );
    let tracks = timeline["tracks"]["children"].as_array().unwrap();
    assert_eq!(tracks.len(), 3);
    let picture = &tracks[0]["children"][1];
    let sound = &tracks[2]["children"][2];
    assert_eq!(picture["metadata"]["liris"]["source_in"], 1);
    assert_eq!(
        picture["metadata"]["filmcraft"]["link"],
        sound["metadata"]["filmcraft"]["link"]
    );
    assert_eq!(sound["metadata"]["liris"]["offset"], 1601);
    assert_eq!(
        tracks[2]["children"][0]["source_range"]["duration"]["value"],
        1600
    );
    assert!((seconds(&tracks[2]["children"][1]) - 1.0 / 30_000.0).abs() < 1e-12);
    for track in tracks {
        let length = track["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(seconds)
            .sum::<f64>();
        assert!((length - 12.0 * 1001.0 / 30000.0).abs() < 1e-12);
    }
    let mov = entry(&mut zip, "media/clip-1.mov");
    let source = Document::from_mov(&mov, "reopened").unwrap();
    assert_eq!(source.require_timeline().unwrap().frames, 6);
    assert_eq!(entry(&mut zip, "media/audio-1.wav"), wav);
}

#[test]
fn otio_preflight_rejects_viewport_mismatch_and_alpha_and_honors_cancellation() {
    let (wrong_size, _) = scene(8, 255);
    assert!(
        wrong_size
            .export_otio()
            .unwrap_err()
            .contains("viewport dimensions")
    );
    let (translucent, _) = scene(4, 254);
    assert!(
        translucent
            .export_otio()
            .unwrap_err()
            .contains("transparency")
    );
    let (doc, _) = scene(4, 255);
    let mut calls = 0;
    let result = doc.export_otio_cancellable(|| {
        calls += 1;
        calls >= 13
    });
    assert!(result.unwrap_err().contains("cancelled"));
}
