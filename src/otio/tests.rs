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
fn editable_video_exchange_refuses_solo_safe_even_on_an_empty_audio_track() {
    let (mut doc, _) = scene(4, 255);
    doc.edit(&[
        json!({"op":"save_tracks"}),
        json!({"op":"add_track","id":"reserved","kind":"audio","name":"Reserved recording"}),
    ])
    .unwrap();
    let set = |solo_safe| json!({"op":"set_mix_track","track":"audio:reserved","mix":{"solo_safe":solo_safe}});
    // The first mixer edit initializes the sample clock recorded in OTIO.
    doc.edit(&[set(false)]).unwrap();
    let original_otio = doc.export_otio().unwrap();
    let original_fcpxml = doc.export_fcpxml().unwrap();
    doc.edit(&[set(true)]).unwrap();
    for result in [doc.export_otio(), doc.export_fcpxml()] {
        assert!(result.unwrap_err().contains("Solo Safe"));
    }
    let lanes = doc.video_lanes().unwrap();
    let reserved = lanes["tracks"]["audio"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "reserved")
        .unwrap();
    assert_eq!(reserved["solo_safe"], true);
    assert!(lanes["audio"].as_array().unwrap().is_empty());
    doc.edit(&[set(false)]).unwrap();
    assert_eq!(doc.export_otio().unwrap(), original_otio);
    assert_eq!(doc.export_fcpxml().unwrap(), original_fcpxml);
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

fn rewrite_zip(bytes: Vec<u8>, rewrite: impl FnOnce(&mut Value)) -> Vec<u8> {
    use std::io::Write;
    let mut input = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let names = input
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect::<Vec<_>>();
    let mut timeline: Value = serde_json::from_slice(&entry(&mut input, "timeline.otio")).unwrap();
    rewrite(&mut timeline);
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in names {
        output
            .start_file(&name, zip::write::SimpleFileOptions::default())
            .unwrap();
        if name == "timeline.otio" {
            serde_json::to_writer(&mut output, &timeline).unwrap();
        } else {
            output.write_all(&entry(&mut input, &name)).unwrap();
        }
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn reopens_native_otio_with_trim_handles_locks_and_exact_audio() {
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
        json!({"op":"set","id":"shot","locked":true,"name":"Trimmed review"}),
        json!({"op":"set_clip","id":"cue","locked":true}),
    ])
    .unwrap();
    let zip = doc.export_otio().unwrap();
    let mut restored = Document::from_otio(&zip).unwrap();
    assert_eq!(restored.video_lanes().unwrap(), doc.video_lanes().unwrap());
    assert_eq!(
        restored.bounce_wav(None, None).unwrap(),
        doc.bounce_wav(None, None).unwrap()
    );
    assert_eq!(restored.layers[0].name.as_deref(), Some("Trimmed review"));
    restored
        .edit(&[
            json!({"op":"set","id":"shot","locked":false}),
            json!({"op":"clear_span","id":"shot"}),
        ])
        .unwrap();
    let lanes = restored.video_lanes().unwrap();
    assert_eq!(lanes["video"][0]["start"], 0);
    assert_eq!(lanes["video"][0]["end"], 6);
    assert_eq!(lanes["audio"][1]["linked_layer"], "shot");
}

#[test]
fn otio_rejects_conflicting_private_timing_external_paths_and_effects() {
    let (doc, _) = scene(4, 255);
    let zip = doc.export_otio().unwrap();
    for (edit, expected) in [
        (0, "source_in"),
        (1, "safe local"),
        (2, "effects"),
        (3, "missing or unreferenced"),
        (4, "unmatched"),
    ] {
        let forged = rewrite_zip(zip.clone(), |root| {
            let clip = &mut root["tracks"]["children"][0]["children"][0];
            match edit {
                0 => clip["metadata"]["liris"]["source_in"] = json!(1),
                1 => {
                    clip["media_references"]["DEFAULT_MEDIA"]["target_url"] =
                        json!("media/../clip.mov")
                }
                2 => clip["effects"] = json!([{"OTIO_SCHEMA":"LinearTimeWarp.1"}]),
                3 => {
                    clip["media_references"]["DEFAULT_MEDIA"]["target_url"] =
                        json!("media/missing.mov")
                }
                4 => clip["metadata"]["filmcraft"]["link"] = json!(8),
                _ => unreachable!(),
            }
        });
        let error = Document::from_otio(&forged).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn otio_reopens_external_frame_aligned_audio_without_native_metadata() {
    let (mut doc, _) = scene(4, 255);
    let wav = sound();
    doc.apply_wav(WavPlacement::new(&wav, "cue", 0).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"trim_clip","id":"cue","start":0,"end":3203}),
        json!({"op":"move_clip","id":"cue","start":14414}),
    ])
    .unwrap();
    let native = rewrite_zip(doc.export_otio().unwrap(), |root| {
        let audio = root["tracks"]["children"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|track| track["kind"] == "Audio")
            .unwrap();
        let items = audio["children"].as_array_mut().unwrap();
        let ntsc = 30_000.0 / 1001.0;
        // Old packages expressed this exact sample cue as a frame-clock cut.
        assert_eq!(seconds(&items[0]), 14_414.0 / 48_000.0);
        assert_eq!(items[1]["source_range"]["duration"]["value"], 3203);
        assert_eq!(items[1]["source_range"]["duration"]["rate"], 48_000.0);
        for (item, float_frames) in items.iter_mut().zip([9, 2, 1]) {
            item["source_range"]["start_time"]["rate"] = json!(ntsc);
            item["source_range"]["duration"]["rate"] = json!(ntsc);
            item["source_range"]["duration"]["value"] = json!(float_frames);
        }
    });
    let imported = Document::from_otio(&native).unwrap();
    assert_eq!(doc.video_lanes().unwrap(), imported.video_lanes().unwrap());
    assert_eq!(
        doc.bounce_wav(None, None).unwrap(),
        imported.bounce_wav(None, None).unwrap()
    );
    let external = rewrite_zip(native, |root| {
        root["metadata"].as_object_mut().unwrap().remove("liris");
        for track in root["tracks"]["children"].as_array_mut().unwrap() {
            for clip in track["children"].as_array_mut().unwrap() {
                clip["metadata"].as_object_mut().unwrap().remove("liris");
            }
        }
    });
    let imported = Document::from_otio(&external).unwrap();
    let lanes = imported.video_lanes().unwrap();
    assert_eq!(lanes["audio"][0]["sample_start"], 14415);
    assert_eq!(lanes["audio"][0]["sample_end"], 17617);
    assert_eq!(lanes["audio"][0]["offset"], 0);

    let overrun = rewrite_zip(external, |root| {
        root["tracks"]["children"][1]["children"][1]["source_range"]["start_time"]["value"] =
            json!(5);
    });
    assert!(
        Document::from_otio(&overrun)
            .unwrap_err()
            .contains("exceeds its source duration")
    );
}

#[test]
fn otio_reads_movie_audio_only_when_referenced_and_infers_plain_settings() {
    use std::io::Write;

    let (mut doc, _) = scene(4, 255);
    doc.apply_wav(WavPlacement::new(&sound(), "cue", 0).unwrap())
        .unwrap();
    let combined = doc
        .render_mov(
            AnimationOptions {
                from: Some(0),
                to: Some(5),
                ..Default::default()
            },
            95,
            true,
        )
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(doc.export_otio().unwrap())).unwrap();
    let mut timeline: Value = serde_json::from_slice(&entry(&mut zip, "timeline.otio")).unwrap();
    timeline["metadata"] = json!({});
    timeline["global_start_time"] = Value::Null;
    let tracks = timeline["tracks"]["children"].as_array_mut().unwrap();
    for track in tracks.iter_mut() {
        for clip in track["children"].as_array_mut().unwrap() {
            clip["metadata"] = json!({});
            if clip["OTIO_SCHEMA"] == "Clip.2" {
                clip["media_references"]["DEFAULT_MEDIA"]["target_url"] =
                    json!("media/combined.mov");
            }
        }
    }
    let pack = |timeline: &Value| {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("timeline.otio", opts).unwrap();
        serde_json::to_writer(&mut writer, timeline).unwrap();
        writer.start_file("media/combined.mov", opts).unwrap();
        writer.write_all(&combined).unwrap();
        writer.finish().unwrap().into_inner()
    };

    let imported = Document::from_otio(&pack(&timeline)).unwrap();
    assert_eq!((imported.width, imported.height), (4.0, 3.0));
    assert_eq!(
        imported.video_lanes().unwrap()["audio"][0]["linked_layer"],
        Value::Null
    );
    assert_eq!(
        imported.bounce_wav(None, None).unwrap(),
        doc.bounce_wav(None, None).unwrap()
    );

    let mut linked = timeline.clone();
    let linked_tracks = linked["tracks"]["children"].as_array_mut().unwrap();
    linked_tracks[0]["children"][0]["metadata"]["filmcraft"]["link"] = json!(7);
    let picture_range = linked_tracks[0]["children"][0]["source_range"].clone();
    linked_tracks[1]["children"][0]["source_range"] = picture_range;
    // Both tracks still use the same source file.
    linked_tracks[1]["children"][0]["metadata"]["filmcraft"]["link"] = json!(7);
    // Audio now exposes a frame-aligned tail, so use the picture's matching gap.
    linked_tracks[1]["children"][1] = linked_tracks[0]["children"][1].clone();
    let imported = Document::from_otio(&pack(&linked)).unwrap();
    assert_eq!(
        imported.video_lanes().unwrap()["audio"][0]["linked_layer"],
        "shot"
    );
    assert_eq!(
        imported.bounce_wav(None, None).unwrap(),
        doc.bounce_wav(None, None).unwrap()
    );

    let mut silent = timeline.clone();
    silent["tracks"]["children"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    let imported = Document::from_otio(&pack(&silent)).unwrap();
    assert!(imported.audio.is_none());
    assert_eq!(imported.audio_assets.field_bytes(), 0);

    timeline["metadata"]["filmcraft"]["settings"]["width"] = json!(7);
    assert!(
        Document::from_otio(&pack(&timeline))
            .unwrap_err()
            .contains("dimensions conflict")
    );
}

fn nested_range(start: u32, duration: u32) -> Value {
    let time = |value| json!({"OTIO_SCHEMA":"RationalTime.1","value":value,"rate":30000.0/1001.0});
    json!({"OTIO_SCHEMA":"TimeRange.1","start_time":time(start),"duration":time(duration)})
}

#[test]
fn nested_otio_projects_repeated_trimmed_instances_with_independent_sync() {
    let (mut source, _) = scene(4, 255);
    source
        .apply_wav(WavPlacement::new(&sound(), "paired", 0).unwrap())
        .unwrap();
    source
        .edit(&[json!({"op":"link","id":"shot","clip":"paired"})])
        .unwrap();
    let archive = rewrite_zip(source.export_otio().unwrap(), |timeline| {
        let tracks = timeline["tracks"]["children"].as_array_mut().unwrap();
        let children = tracks.clone();
        for track in tracks {
            let gap = json!({"OTIO_SCHEMA":"Gap.1","source_range":nested_range(0,2)});
            let placement = json!({"OTIO_SCHEMA":"Stack.1","name":"Original child",
                "source_range":nested_range(1,3),"children":children,
                "metadata":{"filmcraft":{"clip":{"link":77}}}
            });
            track["children"] = json!([gap, placement, gap, placement]);
        }
        timeline["metadata"]["liris"] = Value::Null;
    });
    assert!(
        Document::from_otio(&archive)
            .unwrap_err()
            .contains("approval")
    );
    let prepared = Document::prepare_timeline_zip(&archive, Some("otio")).unwrap();
    assert_eq!(prepared.report()["flattened_nest_placements"], 4);
    let doc = prepared.into_document(true).unwrap();
    let lanes = doc.video_lanes().unwrap();
    assert_eq!(lanes["frames"], 10);
    let video = lanes["video"].as_array().unwrap();
    let audio = lanes["audio"].as_array().unwrap();
    assert_eq!(video.len(), 2);
    assert_eq!(audio.len(), 2);
    for (index, (picture, sound)) in video.iter().zip(audio).enumerate() {
        assert_eq!(picture["start"], 2 + index * 5);
        assert_eq!(picture["source_in"], 1);
        assert_eq!(picture["source_out"], 4);
        assert_eq!(sound["linked_layer"], picture["id"]);
    }
    let roundtrip = Document::from_otio(&doc.export_otio().unwrap()).unwrap();
    assert_eq!(
        doc.bounce_wav(None, None).unwrap(),
        roundtrip.bounce_wav(None, None).unwrap()
    );
}

#[test]
fn nested_otio_rejects_excessive_depth_and_out_of_range_trim() {
    let (source, _) = scene(4, 255);
    let original = source.export_otio().unwrap();
    let too_far = rewrite_zip(original.clone(), |timeline| {
        let track = &mut timeline["tracks"]["children"][0];
        let child = track.clone();
        track["children"] = json!([{"OTIO_SCHEMA":"Stack.1","children":[child],"source_range":nested_range(10,10)}]);
    });
    assert!(
        Document::prepare_timeline_zip(&too_far, None)
            .err()
            .unwrap()
            .contains("trim exceeds")
    );
    let too_deep = rewrite_zip(original, |timeline| {
        let mut child = timeline["tracks"]["children"][0].clone();
        for _ in 0..10 {
            child = json!({"OTIO_SCHEMA":"Track.1","kind":"Video","children":[
                {"OTIO_SCHEMA":"Stack.1","children":[child],"source_range":nested_range(0,6)}
            ]});
        }
        timeline["tracks"]["children"] = json!([child]);
    });
    assert!(
        Document::prepare_timeline_zip(&too_deep, None)
            .err()
            .unwrap()
            .contains("depth")
    );
}

#[test]
fn nested_otio_generic_stack_projects_its_picture_and_sound() {
    let (mut source, _) = scene(4, 255);
    source
        .apply_wav(WavPlacement::new(&sound(), "paired", 0).unwrap())
        .unwrap();
    source
        .edit(&[json!({"op":"link","id":"shot","clip":"paired"})])
        .unwrap();
    let archive = rewrite_zip(source.export_otio().unwrap(), |timeline| {
        let children = timeline["tracks"]["children"].clone();
        timeline["tracks"]["children"] = json!([{"OTIO_SCHEMA":"Track.1","kind":"Video","children":[
            {"OTIO_SCHEMA":"Stack.1","children":children,"source_range":nested_range(1,3)}
        ]}]);
        timeline["metadata"]["liris"] = Value::Null;
    });
    let prepared = Document::prepare_timeline_zip(&archive, None).unwrap();
    assert_eq!(prepared.report()["flattened_nest_placements"], 1);
    let doc = prepared.into_document(true).unwrap();
    let lanes = doc.video_lanes().unwrap();
    assert_eq!(lanes["video"][0]["source_in"], 1);
    assert_eq!(lanes["audio"][0]["linked_layer"], lanes["video"][0]["id"]);
}
