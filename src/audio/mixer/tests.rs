use std::io::{Cursor, Read};

use serde_json::json;
use zip::ZipArchive;

use super::*;
use crate::{
    ProjectEdit, StemsGroup, StemsOptions, WavDepth,
    audio::{BounceContainer, Format, WavPlacement, wav::header},
};

fn wave(rate: u32, channels: u16, frames: &[[f32; 2]]) -> Vec<u8> {
    let mut output = header(Format {
        sample_rate: rate,
        channels,
        frames: frames.len() as u32,
        depth: WavDepth::Float32,
    });
    for frame in frames {
        for sample in &frame[..channels as usize] {
            output.extend(sample.to_le_bytes());
        }
    }
    output
}

fn float_frames(data: &[u8]) -> Vec<[f32; 2]> {
    data[56..]
        .chunks_exact(8)
        .map(|frame| {
            [
                f32::from_le_bytes(frame[..4].try_into().unwrap()),
                f32::from_le_bytes(frame[4..].try_into().unwrap()),
            ]
        })
        .collect()
}

fn take(doc: &Document, from: Option<u32>, to: Option<u32>) -> Vec<[f32; 2]> {
    float_frames(
        &doc.bounce_wav_with_depth(from, to, WavDepth::Float32)
            .unwrap(),
    )
}

fn near(value: f32, expected: f64) {
    assert!(
        (f64::from(value) - expected).abs() < 1e-6,
        "sample {value} != {expected}"
    );
}

#[test]
fn mixer_keeps_legacy_bytes_and_automates_centered_mono_gain_and_balance() {
    let input = wave(48_000, 1, &[[0.5, 0.0]; 10]);
    let mut doc = Document::from_wav(&input, "mono").unwrap();
    let legacy = doc
        .bounce_wav_with_depth(None, None, WavDepth::Float32)
        .unwrap();
    assert!(doc.inspect()["audio"]["mixer"].is_null());
    doc.edit(&[json!({"op":"save_audio_tracks"})]).unwrap();
    assert_eq!(
        doc.bounce_wav_with_depth(None, None, WavDepth::Float32)
            .unwrap(),
        legacy
    );
    assert_eq!(
        doc.read_mixer().unwrap()["tracks"][0]["clips"],
        json!(["mono"])
    );
    doc.edit(
        &[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
            "gain_db":0,"pan":0,"gain_keys":[{"frame":2,"value":-12},{"frame":4,"value":0}],
            "pan_keys":[{"frame":2,"value":-1},{"frame":4,"value":1}]
        }})],
    )
    .unwrap();
    let mixed = take(&doc, None, None);
    let mono = 0.5 * 10_f64.powf(-3.0 / 20.0);
    near(mixed[0][0], mono);
    near(mixed[1][0], 0.5 * 0.92412984 * 10_f64.powf(-6.0 / 20.0));
    near(mixed[1][1], 0.5 * 0.38394322 * 10_f64.powf(-6.0 / 20.0));
    near(mixed[2][0], 0.5 * 10_f64.powf(-12.0 / 20.0));
    assert_eq!(mixed[2][1], 0.0);
    near(mixed[3][0], mono * 10_f64.powf(-6.0 / 20.0));
    assert_eq!(mixed[5][0], 0.0);
    near(mixed[5][1], 0.5);
    doc.edit(&[
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"gain_keys":[],"pan_keys":[]}}),
    ])
    .unwrap();
    assert_eq!(
        doc.bounce_wav_with_depth(None, None, WavDepth::Float32)
            .unwrap(),
        legacy
    );
    assert!(doc.inspect()["audio"]["mixer"].is_null());
}

#[test]
fn mixer_mixed_track_uses_mono_pan_and_preserves_stereo_balance() {
    let mut doc = Document::from_wav(&wave(48_000, 1, &[[0.25, 0.0]; 8]), "mono").unwrap();
    doc.apply_wav(WavPlacement::new(&wave(48_000, 2, &[[0.125, 0.375]; 8]), "stereo", 8).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"save_audio_tracks"}),
        json!({"op":"move_to_track","id":"stereo","track":"audio-1"}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":0.5}}),
    ])
    .unwrap();
    let mix = take(&doc, None, None);
    near(mix[0][0], 0.25 * 0.38394322);
    near(mix[0][1], 0.25 * 0.92412984);
    near(mix[8][0], 0.125 * 0.5_f64.sqrt());
    near(mix[8][1], 0.375);
    doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":1}})])
        .unwrap();
    let hard_right = take(&doc, None, None);
    assert_eq!(hard_right[..8], [[0.0, 0.25]; 8]);
    assert_eq!(hard_right[8..], [[0.0, 0.375]; 8]);
}

#[test]
fn mixer_ranged_echo_and_filter_bounces_match_full_output_and_respect_tail_bounds() {
    let mut source = vec![[0.0, 0.0]; 75];
    source[0] = [0.25, -0.5];
    source[74] = [0.125, 0.25];
    let mut doc = Document::from_wav(&wave(48_000, 2, &source), "pulse").unwrap();
    doc.edit(&[
        json!({"op":"set_mix_track","track":"master","mix":{"echo":{"delay_ms":1,"mix":0.5}}}),
    ])
    .unwrap();
    let natural = take(&doc, None, None);
    assert_eq!(natural.len(), 75);
    near(natural[0][0], 0.125);
    near(natural[48][1], -0.25);
    let tail = take(&doc, Some(75), Some(140));
    assert_eq!(tail[122 - 75], [0.0625, 0.125]);
    doc.edit(&[
        json!({"op":"set_mix_track","track":"master","mix":{"low_pass_hz":2200,"pan":0.1}}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"gain_keys":[{"frame":90,"value":-10}],"echo":{"delay_ms":1,"mix":0.3},"low_pass_hz":4000}}),
    ]).unwrap();
    let wide = take(&doc, None, Some(280));
    assert_eq!(take(&doc, Some(119), Some(235)), wide[119..235]);
    assert_eq!(take(&doc, Some(16), Some(200)), wide[16..200]);
    assert!(wide[250..].iter().all(|&sample| sample == [0.0; 2]));
}

#[test]
fn mixer_routes_beats_and_audio_stems_through_master_and_solo_mute_rules() {
    let mut doc = Document::from_wav(&wave(48_000, 2, &[[0.25, 0.1]; 640]), "first").unwrap();
    doc.apply_wav(WavPlacement::new(&wave(48_000, 2, &[[0.1, -0.3]; 640]), "second", 320).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"add_pattern","id":"bass"}),
        json!({"op":"add_note","pattern":"bass","id":"n","start":0,"length":8,"voice":"bass","key":48}),
        json!({"op":"place_pattern","id":"beat","pattern":"bass","start":0,"track":2}),
        json!({"op":"set_mix_track","track":"master","mix":{"gain_db":-6,"echo":{"delay_ms":1,"mix":0.2}}}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":-0.75}}),
        json!({"op":"set_mix_track","track":"beats:3","mix":{"gain_db":-4,"low_pass_hz":2000}}),
    ]).unwrap();
    let mixer = doc.read_mixer().unwrap();
    let beat = mixer["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "beats:3")
        .unwrap();
    assert_eq!(beat["placement_track"], 2);
    assert_eq!(beat["placements"], json!(["beat"]));
    let whole = take(&doc, None, Some(1400));
    let bytes = doc
        .export_stems(StemsOptions {
            group: StemsGroup::Track,
            start: None,
            end: Some(1400),
            ..StemsOptions::default()
        })
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut total = vec![[0.0; 2]; whole.len()];
    assert_eq!(zip.len(), 4);
    for name in ["track-03.wav", "audio-track-01.wav", "audio-track-02.wav"] {
        let mut bytes = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        for (out, frame) in total.iter_mut().zip(float_frames(&bytes)) {
            out[0] += f64::from(frame[0]);
            out[1] += f64::from(frame[1]);
        }
    }
    for (computed, mix) in total.iter().zip(whole) {
        near(mix[0], computed[0]);
        near(mix[1], computed[1]);
    }
    doc.edit(&[json!({"op":"set_mix_track","track":"beats:3","mix":{"solo":true}})])
        .unwrap();
    let solo = take(&doc, None, Some(1400));
    let isolated = doc
        .bounce_audio_checked(
            None,
            Some(1400),
            WavDepth::Float32,
            BounceContainer::Wav,
            Some(crate::audio::stems::StemSource::Track(2)),
            None,
            || Ok(()),
        )
        .unwrap();
    assert_eq!(solo, float_frames(&isolated));
    assert!(solo.iter().any(|&frame| frame != [0.0; 2]));
    doc.edit(&[json!({"op":"set_mix_track","track":"beats:3","mix":{"mute":true}})])
        .unwrap();
    assert!(
        take(&doc, None, Some(1400))
            .iter()
            .all(|&frame| frame == [0.0; 2])
    );
}

#[test]
fn mixer_rejects_invalid_automation_and_track_edits_without_changing_legacy_state() {
    let input = wave(44_100, 2, &[[0.5, -0.25]; 8]);
    let mut doc = Document::from_wav(&input, "take").unwrap();
    let before = doc.inspect();
    for (target, patch) in [
        (
            "audio:audio-1",
            json!({"gain_keys":[{"frame":12,"value":-6},{"frame":12,"value":-3}]}),
        ),
        ("audio:audio-1", json!({"low_pass_hz":433})),
        ("audio:missing", json!({"pan":0.2})),
        ("beats:17", json!({"pan":0})),
        ("master", json!({"mute":false})),
        ("master", json!({"echo":{"delay_ms":501,"mix":0.3}})),
        ("master", json!({"gain_keys":null})),
    ] {
        assert!(
            doc.edit(&[json!({"op":"set_mix_track","track":target,"mix":patch})])
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }
    // The typed edit used by HTTP and CLI remains the shared project edit.
    let _ = ProjectEdit::Batch(
        crate::EditBatch::try_from(vec![json!({
            "op":"set_mix_track","track":"master","mix":{"gain_db":-6}
        })])
        .unwrap(),
    );
}

#[test]
fn stereo_buses_chain_prefader_sends_and_keep_delay_across_range_boundaries() {
    let input = wave(48_000, 2, &[[0.4, -0.2], [0.2, 0.1], [0.0, 0.0]]);
    let mut doc = Document::from_wav(&input, "take").unwrap();
    doc.edit(&[
        json!({"op":"add_mix_bus","id":"a","name":"Return A"}),
        json!({"op":"add_mix_bus","id":"b","name":"Return B"}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"output":"none","gain_db":-36,"sends":[{"bus":"a","gain_db":-6,"pre_fader":true}]}}),
        json!({"op":"set_mix_track","track":"bus:a","mix":{"output":"bus:b","inserts":[{"effect":{"kind":"invert"}}]}}),
        json!({"op":"set_mix_track","track":"bus:b","mix":{"inserts":[{"effect":{"kind":"time_shift","samples":3}},{"effect":{"kind":"gain","db":-6}}]}}),
    ]).unwrap();
    let result = take(&doc, None, Some(8));
    assert_eq!(&result[..3], &[[0.0; 2]; 3]);
    near(result[3][0], -0.4 * 10_f64.powf(-12.0 / 20.0));
    near(result[3][1], 0.2 * 10_f64.powf(-12.0 / 20.0));
    assert_eq!(take(&doc, Some(4), Some(8)), result[4..]);
    let archive = doc
        .export_stems(StemsOptions {
            group: StemsGroup::Track,
            start: None,
            end: Some(8),
            depth: WavDepth::Float32,
            target: Default::default(),
        })
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut pcm = Vec::new();
    let name = zip
        .file_names()
        .filter_map(Result::ok)
        .find(|name| name.ends_with(".wav"))
        .unwrap()
        .into_owned();
    zip.by_name(&name).unwrap().read_to_end(&mut pcm).unwrap();
    assert_eq!(float_frames(&pcm), result);

    doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"mute":true}})])
        .unwrap();
    assert!(
        take(&doc, None, Some(8))
            .iter()
            .all(|frame| *frame == [0.0; 2])
    );
}

#[test]
fn rack_order_bypass_and_rejections_share_the_atomic_project_edit() {
    let input = wave(48_000, 2, &[[0.4, -0.2], [-0.1, 0.2], [0.0, 0.0]]);
    let mut doc = Document::from_wav(&input, "take").unwrap();
    let invert = json!({"effect":{"kind":"invert"}});
    let rectifier = json!({"effect":{"kind":"rectifier","mode":"half","mix":1,"output_db":0}});
    doc.edit(&[
        json!({"op":"add_mix_bus","id":"return","name":"Return"}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"output":"bus:return"}}),
        json!({"op":"set_mix_track","track":"bus:return","mix":{"inserts":[invert,rectifier]}}),
    ])
    .unwrap();
    let first = take(&doc, None, Some(8));
    near(first[0][0], 0.0);
    near(first[0][1], 0.2);
    assert_eq!(take(&doc, Some(2), Some(8)), first[2..]);
    assert!(
        doc.export_stems(StemsOptions::default())
            .unwrap_err()
            .contains("rectifier inserts")
    );
    doc.edit(&[
        json!({"op":"set_mix_track","track":"bus:return","mix":{"inserts":[rectifier,invert]}}),
    ])
    .unwrap();
    let second = take(&doc, None, Some(8));
    near(second[0][0], -0.4);
    near(second[0][1], 0.0);
    assert_ne!(first, second);
    let before = doc.inspect();
    for change in [
        json!({"op":"set_mix_track","track":"bus:return","mix":{"output":"bus:return"}}),
        json!({"op":"remove_mix_bus","id":"return"}),
        json!({"op":"set_mix_track","track":"bus:return","mix":{"inserts":[{"effect":{"kind":"vst3","path":"arbitrary"}}]}}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"sends":[{"bus":"absent","gain_db":0}]}}),
        json!({"op":"set_mix_track","track":"master","mix":{"output":"none"}}),
    ] {
        assert!(doc.edit(std::slice::from_ref(&change)).is_err(), "{change}");
        assert_eq!(doc.inspect(), before);
    }
    let mut bypass = rectifier;
    bypass["bypass"] = json!(true);
    doc.edit(&[
        json!({"op":"set_mix_track","track":"bus:return","mix":{"inserts":[bypass,invert]}}),
    ])
    .unwrap();
    let clean = take(&doc, None, None);
    near(clean[0][0], -0.4);
    near(clean[0][1], 0.2);
}

#[test]
fn mixer_sidechain_ducks_using_an_inaudible_post_fader_bus_and_keeps_range_history() {
    let bed = [0.125, -0.1];
    let mut doc = Document::from_wav(&wave(48_000, 2, &vec![bed; 72_000]), "bed").unwrap();
    doc.apply_wav(
        WavPlacement::new(
            &wave(48_000, 2, &vec![[0.5, -0.25]; 24_000]),
            "voice",
            24_000,
        )
        .unwrap(),
    )
    .unwrap();
    doc.edit(&[
        json!({"op":"save_audio_tracks"}),
        json!({"op":"add_mix_bus","id":"key","name":"Voice detector"}),
        json!({"op":"set_mix_track","track":"audio:audio-2","mix":{"output":"bus:key"}}),
        json!({"op":"set_mix_track","track":"bus:key","mix":{"output":"none"}}),
    ])
    .unwrap();
    assert!(take(&doc, None, None).iter().all(|&sample| sample == bed));

    let key = json!({"key":"bus:key","threshold_db":-18,"ratio":4,"attack_ms":10,"release_ms":150});
    let patch = |track, mix| json!({"op":"set_mix_track","track":track,"mix":mix});
    doc.edit(&[patch("audio:audio-1", json!({"sidechain":key}))])
        .unwrap();
    let wet = take(&doc, None, None);
    assert_eq!(wet[23_999], bed);
    assert_eq!(wet[24_000], bed);
    let expected = (10.0_f64.powf(-18.0 / 20.0) / 0.5).powf(0.75);
    near(wet[47_999][0], f64::from(bed[0]) * expected);
    near(wet[47_999][1], f64::from(bed[1]) * expected);
    assert!(wet[25_000][0] < wet[24_500][0]);
    assert!(wet[50_000][0] > wet[47_999][0]);
    assert_eq!(wet[60_000], bed);
    assert_eq!(take(&doc, Some(29_001), Some(53_217)), wet[29_001..53_217]);

    let before = doc.read_mixer().unwrap();
    for invalid in [
        patch("audio:audio-1", json!({"output":"bus:key"})),
        patch(
            "audio:audio-1",
            json!({"sidechain":{"key":"bus:missing","threshold_db":-18,"ratio":4,"attack_ms":10,"release_ms":150}}),
        ),
        patch(
            "audio:audio-1",
            json!({"sidechain":{"key":"audio:audio-1","threshold_db":-18,"ratio":4,"attack_ms":10,"release_ms":150}}),
        ),
        json!({"op":"remove_mix_bus","id":"key"}),
    ] {
        assert!(doc.edit(&[invalid]).is_err());
        assert_eq!(doc.read_mixer().unwrap(), before);
    }

    doc.edit(&[patch("audio:audio-2", json!({"mute":true}))])
        .unwrap();
    assert!(take(&doc, None, None).iter().all(|&sample| sample == bed));
    doc.edit(&[
        patch("audio:audio-2", json!({"mute":false})),
        patch("audio:audio-1", json!({"solo":true})),
    ])
    .unwrap();
    assert!(take(&doc, None, None).iter().all(|&sample| sample == bed));
    doc.edit(&[patch("audio:audio-2", json!({"solo":true}))])
        .unwrap();
    assert_eq!(take(&doc, None, None), wet);
    doc.edit(&[patch("audio:audio-1", json!({"solo":false}))])
        .unwrap();
    assert!(
        take(&doc, None, None)
            .iter()
            .all(|&sample| sample == [0.0; 2])
    );
    doc.edit(&[
        patch("audio:audio-2", json!({"solo":false})),
        patch("audio:audio-1", json!({"sidechain":null})),
    ])
    .unwrap();
    assert!(take(&doc, None, None).iter().all(|&sample| sample == bed));
}

#[test]
fn mixer_strip_presets_change_only_portable_fields() {
    let input = wave(48_000, 2, &[[0.5, -0.25]; 16]);
    let mut doc = Document::from_wav(&input, "cue").unwrap();
    assert!(doc.export_mix_strip("audio:audio-1").is_err());
    doc.edit(&[
        json!({"op":"save_audio_tracks"}),
        json!({"op":"add_mix_bus","id":"room","name":"Room"}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
            "gain_db":-9,"pan":0.4,"output":"none",
            "gain_keys":[{"frame":4,"value":-12}],
            "sends":[{"bus":"room","gain_db":-6,"pre_fader":true}],
            "sidechain":{"key":"beats:1","threshold_db":-18,"ratio":4,"attack_ms":10,"release_ms":150},
            "echo":{"delay_ms":30,"mix":0.5}
        }}),
        json!({"op":"set_mix_track","track":"beats:1","mix":{
            "gain_db":-3,"pan":-0.2,"low_pass_hz":1500,
            "inserts":[{"effect":{"kind":"invert"}},{"effect":{"kind":"time_shift","samples":7},"bypass":true}]
        }}),
    ]).unwrap();
    let target = "audio:audio-1";
    assert!(
        doc.export_mix_strip(target)
            .unwrap_err()
            .contains("sidechain")
    );
    let preset = doc.export_mix_strip("beats:1").unwrap();
    assert_eq!(Document::inspect_mix_strip(preset.clone()).unwrap(), preset);
    for (field, value) in [
        ("version", json!(2)),
        ("sidechain", Value::Null),
        ("output", json!("none")),
        ("pan", json!(2)),
        ("inserts", json!([{"effect":{"kind":"vst3"}}])),
    ] {
        let mut invalid = preset.clone();
        invalid[field] = value;
        assert!(Document::inspect_mix_strip(invalid).is_err(), "{field}");
    }
    let change = json!({"op":"apply_mix_strip","track":target,"preset":preset});
    let before = doc.read_mixer().unwrap();
    let preview = doc.preview_edit(change.clone()).unwrap();
    assert_eq!(preview["changes"].as_array().unwrap().len(), 5);
    assert_eq!(
        preview["retained"],
        json!({"gain_keys":1,"pan_keys":0,"sidechain":true})
    );
    assert_eq!(doc.read_mixer().unwrap(), before);
    doc.edit(std::slice::from_ref(&change)).unwrap();
    let after = doc.read_mixer().unwrap();
    let a = &after["tracks"][0];
    let b = &before["tracks"][0];
    for field in ["id", "name", "clips"] {
        assert_eq!(a[field], b[field]);
    }
    for field in [
        "output",
        "sends",
        "sidechain",
        "gain_keys",
        "pan_keys",
        "mute",
        "solo",
    ] {
        assert_eq!(a["mix"][field], b["mix"][field]);
    }
    assert_eq!(a["mix"]["gain_db"], -3.0);
    assert_eq!(a["mix"]["pan"], -0.2);
    assert_eq!(a["mix"]["inserts"], preset["inserts"]);
    assert!(a["mix"].get("echo").is_none());
    assert_eq!(
        doc.preview_edit(change.clone()).unwrap()["changes"],
        json!([])
    );
    assert!(doc.edit(&[change]).is_err());
    assert_eq!(doc.read_mixer().unwrap(), after);
}

#[test]
fn mixer_range_write_keeps_interpolation_and_boundaries_sample_exact() {
    let input = wave(48_000, 2, &[[0.5, -0.375]; 32]);
    let mut doc = Document::from_wav(&input, "cue").unwrap();
    doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
        "gain_db":-3,"pan":0.3,
        "gain_keys":[{"frame":4,"value":-11.1},{"frame":18,"value":-13.9},{"frame":27,"value":-3.2}],
        "pan_keys":[{"frame":9,"value":-0.75},{"frame":14,"value":0.125},{"frame":30,"value":0.1875}]
    }})]).unwrap();
    let original = take(&doc, None, None);
    let before = doc.read_mixer().unwrap();
    let gain = json!({"op":"write_mix_range","track":"audio:audio-1","lane":"gain","start":4,"end":18,"value":-6});
    let preview = doc.preview_edit(gain.clone()).unwrap();
    assert_eq!(preview["first_before"], json!({"sample":4,"value":-11.1}));
    assert_eq!(preview["outside_after"], json!({"sample":18,"value":-13.9}));
    assert_eq!(preview["underlying_keys"], 3);
    assert_eq!(doc.read_mixer().unwrap(), before);
    let mut flat = doc.clone();
    flat.edit(&[
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"gain_db":-6,"gain_keys":[]}}),
    ])
    .unwrap();
    doc.edit(std::slice::from_ref(&gain)).unwrap();
    let gain_only = take(&doc, None, None);
    assert_eq!(gain_only[..4], original[..4]);
    assert_eq!(gain_only[4..18], take(&flat, Some(4), Some(18)));
    assert_eq!(gain_only[18..], original[18..]);
    assert_eq!(doc.preview_edit(gain).unwrap()["changed"], false);
    assert_eq!(
        doc.read_mixer().unwrap()["tracks"][0]["mix"]["gain_keys"],
        before["tracks"][0]["mix"]["gain_keys"]
    );

    let pan = json!({"op":"write_mix_range","track":"audio:audio-1","lane":"pan","start":7,"end":14,"value":0.5});
    let mut flat_pan = doc.clone();
    flat_pan
        .edit(&[
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan":0.5,"pan_keys":[]}}),
        ])
        .unwrap();
    doc.edit(&[pan]).unwrap();
    let mixed = take(&doc, None, None);
    assert_eq!(mixed[..7], gain_only[..7]);
    assert_eq!(mixed[7..14], take(&flat_pan, Some(7), Some(14)));
    assert_eq!(mixed[14..], gain_only[14..]);
    for (start, end) in [(0, 1), (4, 18), (8, 20), (14, 32)] {
        assert_eq!(
            take(&doc, Some(start), Some(end)),
            mixed[start as usize..end as usize]
        );
    }
    let narrow = json!({"op":"write_mix_range","track":"audio:audio-1","lane":"gain","start":8,"end":9,"value":-12});
    assert_eq!(
        doc.preview_edit(narrow.clone()).unwrap()["resulting_holds"],
        json!([
            {"start":4,"end":8,"value":-6.0},{"start":8,"end":9,"value":-12.0},{"start":9,"end":18,"value":-6.0},
        ])
    );
    doc.edit(&[narrow]).unwrap();
    let corrected = take(&doc, None, None);
    assert_eq!(corrected[..8], mixed[..8]);
    assert_ne!(corrected[8], mixed[8]);
    assert_eq!(corrected[9..], mixed[9..]);
}

#[test]
fn mixer_range_checks_invalid_bounds_limits_and_mixed_pan_routes() {
    let mut doc = Document::from_wav(&wave(48_000, 1, &[[0.25, 0.0]; 12]), "mono").unwrap();
    doc.apply_wav(WavPlacement::new(&wave(48_000, 2, &[[0.25, 0.25]; 12]), "stereo", 12).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"save_audio_tracks"}),
        json!({"op":"move_to_track","id":"stereo","track":"audio-1"}),
    ])
    .unwrap();
    let untouched = doc.read_mixer().unwrap();
    let edit = |track, lane, start, end, value| json!({"op":"write_mix_range","track":track,"lane":lane,"start":start,"end":end,"value":value});
    for malformed in [
        edit("audio:audio-1", "pan", 1, 2, 0.5),
        edit("audio:missing", "gain", 0, 2, -6.0),
        edit("master", "gain", 20, 10, -6.0),
        edit("master", "gain", 0, 1, -145.0),
        edit("master", "gain", AUDIO_MAX_END, AUDIO_MAX_END + 1, -6.0),
    ] {
        assert!(doc.preview_edit(malformed.clone()).is_err());
        assert!(doc.edit(&[malformed]).is_err());
        assert_eq!(doc.read_mixer().unwrap(), untouched);
    }
    assert!(
        doc.preview_edit(edit("master", "gain", 0, 1, -6.0))
            .unwrap()["outside_before"]
            .is_null()
    );
    assert!(
        doc.preview_edit(edit(
            "master",
            "gain",
            AUDIO_MAX_END - 1,
            AUDIO_MAX_END,
            -6.0
        ))
        .unwrap()["outside_after"]
            .is_null()
    );

    let holds = (0..MIXER_MAX_KEYS as u32)
        .map(|index| write::Hold {
            ramp: None,
            start: index * 2,
            end: index * 2 + 1,
            value: -6.0,
        })
        .collect();
    doc.audio.as_mut().unwrap().mixer.master.gain_holds = holds;
    let excessive = edit("master", "gain", 500, 501, -3.0);
    assert!(doc.preview_edit(excessive).unwrap_err().contains("128"));
    assert_eq!(
        doc.audio.as_ref().unwrap().mixer.master.gain_holds.len(),
        MIXER_MAX_KEYS
    );
}

#[test]
fn thinning_preserves_endpoints_sharp_change_and_exact_outside_pcm() {
    let input = wave(48_000, 2, &[[0.25, -0.125]; 64]);
    let mut doc = Document::from_wav(&input, "cue").unwrap();
    let gain_keys = [
        (0, 0.),
        (8, 1.),
        (16, 2.),
        (24, 3.),
        (25, -5.),
        (33, -4.),
        (41, -3.),
        (42, 0.),
    ]
    .map(|(frame, value)| json!({"frame":frame,"value":value}));
    doc.edit(
        &[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
            "gain_keys":gain_keys, "pan_keys":[{"frame":8,"value":0.25}]
        }})],
    )
    .unwrap();
    let before = doc.read_mixer().unwrap();
    let original = take(&doc, None, None);
    let change = json!({"op":"thin_mix_automation","track":"audio:audio-1","lane":"gain",
        "start":8,"end":42,"tolerance":0});
    let report = doc.preview_edit(change.clone()).unwrap();
    assert_eq!(report["before_points"], 8);
    assert_eq!(report["after_points"], 6);
    assert_eq!(report["anchors"], json!([8, 41]));
    assert_eq!(report["peak_error"]["deviation"], 0.0);
    assert_eq!(
        report["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key["frame"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [0, 8, 24, 25, 41, 42]
    );
    assert_eq!(doc.read_mixer().unwrap(), before);
    doc.edit(std::slice::from_ref(&change)).unwrap();
    assert_eq!(take(&doc, None, None), original);
    assert_eq!(
        doc.read_mixer().unwrap()["tracks"][0]["mix"]["pan_keys"],
        before["tracks"][0]["mix"]["pan_keys"]
    );
    assert_eq!(doc.preview_edit(change.clone()).unwrap()["changed"], false);
    assert!(doc.edit(&[change]).is_err());
}

#[test]
fn thinning_measures_actual_pan_errors_and_keeps_holds() {
    let input = wave(48_000, 2, &[[0.25, -0.125]; 32]);
    let mut doc = Document::from_wav(&input, "cue").unwrap();
    doc.edit(&[
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"pan_keys":[
            {"frame":0,"value":0},{"frame":8,"value":0.26},{"frame":16,"value":0.5} ]}}),
        json!({"op":"write_mix_range","track":"audio:audio-1","lane":"pan","start":8,"end":9,"value":-0.5}),
    ]).unwrap();
    let original = take(&doc, None, None);
    let change = |limit| {
        json!({"op":"thin_mix_automation","track":"audio:audio-1","lane":"pan",
        "start":0,"end":17,"tolerance":limit})
    };
    assert!(doc.preview_edit(change(-1.0)).is_err());
    assert_eq!(doc.preview_edit(change(0.005)).unwrap()["changed"], false);
    let report = doc.preview_edit(change(0.011)).unwrap();
    assert_eq!(report["holds"], 1);
    assert_eq!(report["underlying_peak_error"]["frame"], 8);
    assert_eq!(
        report["underlying_peak_error"]["deviation"]
            .as_f64()
            .unwrap(),
        0.26 - 0.25
    );
    let effective = report["peak_error"]["deviation"].as_f64().unwrap();
    assert!(effective > 0.008 && effective < 0.009);
    doc.edit(&[change(0.011)]).unwrap();
    let actual = take(&doc, None, None);
    assert_eq!(original[8], actual[8]);
    assert_eq!(original[16..], actual[16..]);
    assert_ne!(original[7], actual[7]);
}

#[test]
fn mixer_transfer_copies_exact_samples_and_preserves_phase_after_overwrite() {
    let mut doc = Document::from_wav(&wave(48_000, 2, &[[0.25, 0.0]; 64]), "left").unwrap();
    doc.apply_wav(WavPlacement::new(&wave(48_000, 2, &[[0.0, 0.25]; 64]), "right", 0).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"save_audio_tracks"}),
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
            "gain_db":-1.125,"gain_keys":[{"frame":12,"value":-11.1},{"frame":25,"value":-2.9}]
        }}),
        json!({"op":"write_mix_range","track":"audio:audio-1","lane":"gain","start":8,"end":10,"value":-4}),
    ]).unwrap();
    assert_eq!(
        doc.read_mixer().unwrap()["tracks"][1]["clips"],
        json!(["right"])
    );
    let original = take(&doc, None, None);
    let edit = json!({
        "op":"transfer_mix_automation","action":"copy","source":"audio:audio-1",
        "lane":"gain","start":5,"end":22,"destination":"audio:audio-2","at":31,
    });
    let preview = doc.preview_edit(edit.clone()).unwrap();
    assert_eq!(preview["destination"]["segments"][0]["ramp"]["phase"], 5);
    assert_eq!(take(&doc, None, None), original);

    doc.edit(std::slice::from_ref(&edit)).unwrap();
    let copied = take(&doc, None, None);
    for frame in 0..64 {
        assert_eq!(copied[frame][0], original[frame][0]);
        let right = if (31..48).contains(&frame) {
            original[frame - 31 + 5][0]
        } else {
            original[frame][1]
        };
        assert_eq!(copied[frame][1], right, "frame {frame}");
    }
    assert!(doc.preview_edit(edit.clone()).unwrap()["blocked"].is_string());
    assert!(doc.edit(&[edit]).is_err());
    assert_eq!(take(&doc, None, None), copied);

    let write = json!({"op":"write_mix_range","track":"audio:audio-2","lane":"gain","start":43,"end":44,"value":-5});
    doc.edit(&[write]).unwrap();
    let updated = take(&doc, None, None);
    assert_eq!(updated[..43], copied[..43]);
    assert_ne!(updated[43], copied[43]);
    assert_eq!(updated[44..], copied[44..]);
    for (start, end) in [(1, 49), (43, 49), (44, 48), (47, 48)] {
        assert_eq!(
            take(&doc, Some(start), Some(end)),
            updated[start as usize..end as usize]
        );
    }

    let clear = json!({"op":"transfer_mix_automation","action":"clear","source":"audio:audio-2","lane":"gain","start":31,"end":48});
    doc.edit(&[clear]).unwrap();
    assert_eq!(take(&doc, None, None), original);
}

#[test]
fn mixer_transfer_moves_one_lane_atomically_and_rejects_ambiguous_or_locked_edits() {
    let mut doc = Document::from_wav(&wave(44_100, 2, &[[0.25, -0.25]; 64]), "track").unwrap();
    doc.edit(
        &[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
            "pan":0,"pan_keys":[{"frame":12,"value":-0.4},{"frame":16,"value":0.25}],"gain_db":-3,
        }})],
    )
    .unwrap();
    let original = take(&doc, None, None);
    let move_pan = json!({
        "op":"transfer_mix_automation","action":"move","source":"audio:audio-1",
        "lane":"pan","start":10,"end":15,"destination":"audio:audio-1","at":30,"replace":true,
    });
    let mut overlap = move_pan.clone();
    overlap["at"] = json!(11);
    assert!(doc.edit(&[overlap]).unwrap_err().contains("overlapping"));
    assert_eq!(take(&doc, None, None), original);

    doc.edit(std::slice::from_ref(&move_pan)).unwrap();
    let moved = take(&doc, None, None);
    assert_eq!(moved[30..35], original[10..15]);
    assert!(moved[10..15].iter().all(|row| row == &original[0]));
    assert_eq!(moved[..10], original[..10]);
    assert_eq!(moved[15..30], original[15..30]);
    assert_eq!(moved[35..], original[35..]);

    doc.edit(&[json!({"op":"set_track","id":"audio-1","locked":true})])
        .unwrap();
    assert!(doc.preview_edit(move_pan).unwrap_err().contains("locked"));
    assert_eq!(take(&doc, None, None), moved);
}

#[test]
fn stereo_split_preserves_trim_fade_impulses_and_unaffected_mix() {
    let mut samples = [[0., 0.]; 48];
    samples[5][0] = 0.25;
    samples[24][1] = -0.125;
    let input = wave(48_000, 2, &samples);
    let mut doc = Document::from_wav(&input, "interview").unwrap();
    doc.apply_wav(
        WavPlacement::new(&wave(48_000, 2, &[[0.03125, 0.0625]; 72]), "companion", 10).unwrap(),
    )
    .unwrap();
    doc.edit(&[
        json!({"op":"trim_clip","id":"interview","start":2,"end":44}),
        json!({"op":"fade_clip","id":"interview","side":"in","length":7,"shape":"linear"}),
    ])
    .unwrap();
    let original = take(&doc, Some(0), Some(90));
    let asset = doc.audio.as_ref().unwrap().clips[0].asset.clone();
    let initial = doc.audio_assets.0[&asset].bytes.clone();
    let edit = json!({"op":"split_audio_track_mono","source":"audio-1","left":"speech-left","right":"speech-right"});
    let report = doc.preview_edit(edit.clone()).unwrap();
    assert_eq!(report["saves_track_layout"], true);
    assert_eq!(report["clips"][0]["offset"], 2);
    assert_eq!(report["outputs"][0]["pan"], -1);
    assert_eq!(take(&doc, Some(0), Some(90)), original);
    doc.edit(&[edit]).unwrap();
    assert_eq!(take(&doc, Some(0), Some(90)), original);
    assert_eq!(doc.audio_assets.0[&asset].bytes, initial);
    let clips = &doc.audio.as_ref().unwrap().clips;
    for (index, derived) in clips[2..].iter().enumerate() {
        assert_eq!(
            (
                derived.channels,
                derived.start,
                derived.offset,
                derived.length
            ),
            (1, 2, 2, 42)
        );
        assert_eq!(derived.fade_in.as_ref().unwrap().length, 7);
        let mono = &doc.audio_assets.0[&derived.asset];
        let pcm: Vec<_> = samples
            .iter()
            .flat_map(|frame| frame[index].to_le_bytes())
            .collect();
        assert_eq!(mono.samples(0, 48), pcm);
    }
    doc.edit(&[json!({"op":"set_clip","id":"speech-left-clip-1","muted":true})])
        .unwrap();
    let edited = take(&doc, Some(0), Some(90));
    assert_eq!(edited[5][0], 0.0);
    assert_ne!(edited[5], original[5]);
    assert_eq!(edited[24], original[24]);
    assert_eq!(edited[50], original[50]);
}

#[test]
fn stereo_split_transfers_solo_and_refuses_muted_or_mixed_sources() {
    let input = wave(44_100, 2, &[[0.25, -0.125]; 24]);
    let mut doc = Document::from_wav(&input, "recording").unwrap();
    doc.apply_wav(
        WavPlacement::new(&wave(44_100, 2, &[[0.125, 0.125]; 24]), "companion", 32).unwrap(),
    )
    .unwrap();
    doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"mute":true}})])
        .unwrap();
    let edit = json!({"op":"split_audio_track_mono","source":"audio-1","left":"separate-left","right":"separate-right"});
    let snapshot = doc.inspect();
    assert!(
        doc.edit(std::slice::from_ref(&edit))
            .unwrap_err()
            .contains("muted")
    );
    assert_eq!(doc.inspect(), snapshot);
    doc.edit(&[
        json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"mute":false,"solo":true}}),
    ])
    .unwrap();
    let original = take(&doc, None, None);
    assert_eq!(original[33], [0., 0.]);
    doc.edit(std::slice::from_ref(&edit)).unwrap();
    let routes = doc.read_mixer().unwrap();
    assert_eq!(routes["tracks"][0]["mix"]["mute"], true);
    assert_eq!(routes["tracks"][0]["mix"]["solo"], false);
    assert_eq!(routes["tracks"][1]["mix"]["solo"], true);
    assert_eq!(routes["tracks"][2]["mix"]["solo"], true);
    assert_eq!(take(&doc, None, None), original);
    doc.edit(&[
        json!({"op":"set_mix_track","track":"audio:separate-left","mix":{"solo":false}}),
        json!({"op":"set_mix_track","track":"audio:separate-right","mix":{"solo":false}}),
    ])
    .unwrap();
    assert_eq!(take(&doc, None, None)[33], [0.125, 0.125]);

    let mut mixed = Document::from_wav(&input, "stereo").unwrap();
    mixed
        .apply_wav(WavPlacement::new(&wave(44_100, 1, &[[0.25, 0.]; 24]), "mono", 32).unwrap())
        .unwrap();
    mixed
        .edit(&[
            json!({"op":"save_audio_tracks"}),
            json!({"op":"move_to_track","id":"mono","track":"audio-1"}),
        ])
        .unwrap();
    assert!(mixed.preview_edit(edit).unwrap_err().contains("not stereo"));
}

#[test]
fn solo_safe_follows_saved_source_audibility_through_returns_and_stems() {
    let samples = |value| wave(48_000, 2, &[value; 16]);
    let mut doc = Document::from_wav(&samples([0.125, 0.]), "solo").unwrap();
    doc.apply_wav(WavPlacement::new(&samples([0., 0.25]), "safe", 0).unwrap())
        .unwrap();
    doc.apply_wav(WavPlacement::new(&samples([0.0625, 0.0625]), "plain", 0).unwrap())
        .unwrap();
    let edit = |track, mix| json!({"op":"set_mix_track","track":track,"mix":mix});
    doc.edit(&[
        json!({"op":"add_mix_bus","id":"room","name":"Room"}),
        edit(
            "audio:audio-2",
            json!({"output":"none",
            "sends":[{"bus":"room","gain_db":0,"pre_fader":true}]}),
        ),
        edit(
            "bus:room",
            json!({"inserts":[{"effect":{"kind":"time_shift","samples":2}}]}),
        ),
    ])
    .unwrap();
    let baseline = take(&doc, None, Some(20));
    doc.edit(&[edit("audio:audio-2", json!({"solo_safe":true}))])
        .unwrap();
    assert_eq!(take(&doc, None, Some(20)), baseline);
    assert_eq!(
        doc.read_mixer().unwrap()["tracks"][1]["mix"]["solo_safe"],
        true
    );
    assert_eq!(
        doc.read_mixer().unwrap()["tracks"][2]["mix"]["solo_safe"],
        false
    );
    doc.edit(&[edit("audio:audio-1", json!({"solo":true}))])
        .unwrap();

    let expected: Vec<_> = (0..20)
        .map(|frame| {
            [
                if frame < 16 { 0.125 } else { 0. },
                if (2..18).contains(&frame) { 0.25 } else { 0. },
            ]
        })
        .collect();
    assert_eq!(take(&doc, None, Some(20)), expected);
    assert_eq!(take(&doc, Some(7), Some(19)), expected[7..19]);
    let streamed = doc
        .bounce_flac_with_depth(Some(7), Some(19), WavDepth::Pcm24)
        .unwrap();
    assert_eq!(
        crate::audio::flac::normalize(&streamed)
            .unwrap()
            .bytes
            .as_slice(),
        doc.bounce_wav_with_depth(Some(7), Some(19), WavDepth::Pcm24)
            .unwrap()
    );
    let mut timeline = doc.clone();
    timeline
        .edit(&[json!({"op":"set_timeline","fps":24,"frames":2})])
        .unwrap();
    let range = timeline.video_audio_range(Some(0), Some(1)).unwrap();
    assert_eq!(timeline.inspect()["tracks"]["audio"][1]["solo_safe"], true);
    assert_eq!(
        take(&timeline, Some(range.start), Some(range.end))[..20],
        expected
    );

    let archive = doc
        .export_stems(StemsOptions {
            group: StemsGroup::Track,
            end: Some(20),
            ..StemsOptions::default()
        })
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(archive)).unwrap();
    for (track, index) in [
        ("audio-track-01.wav", 0),
        ("audio-track-02.wav", 1),
        ("audio-track-03.wav", 2),
    ] {
        let mut bytes = Vec::new();
        zip.by_name(track).unwrap().read_to_end(&mut bytes).unwrap();
        let track_pcm = expected
            .iter()
            .map(|frame| match index {
                0 => [frame[0], 0.],
                1 => [0., frame[1]],
                _ => [0., 0.],
            })
            .collect::<Vec<_>>();
        assert_eq!(float_frames(&bytes), track_pcm);
    }
    let ready = doc.inspect();
    for target in ["master", "bus:room"] {
        assert!(
            doc.edit(&[edit(target, json!({"solo_safe":true}))])
                .is_err()
        );
        assert_eq!(doc.inspect(), ready);
    }
    doc.edit(&[edit("audio:audio-2", json!({"mute":true}))])
        .unwrap();
    assert_eq!(
        take(&doc, None, Some(20)),
        expected
            .iter()
            .map(|frame| [frame[0], 0.])
            .collect::<Vec<_>>()
    );
    doc.edit(&[
        edit("audio:audio-2", json!({"mute":false})),
        edit("bus:room", json!({"mute":true})),
    ])
    .unwrap();
    assert_eq!(
        take(&doc, None, Some(20)),
        expected
            .iter()
            .map(|frame| [frame[0], 0.])
            .collect::<Vec<_>>()
    );
}

#[test]
fn solo_safe_beats_keep_playing_with_soloed_pcm() {
    let input = wave(48_000, 2, &[[0.125, -0.0625]; 400]);
    let mut doc = Document::from_wav(&input, "pcm").unwrap();
    doc.edit(&[
        json!({"op":"add_pattern","id":"phrase"}),
        json!({"op":"add_note","pattern":"phrase","id":"hit","voice":"keys","start":0,"length":24,"key":64}),
        json!({"op":"place_pattern","id":"line","pattern":"phrase","track":4,"start":0}),
    ]).unwrap();
    let both = take(&doc, None, Some(400));
    doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"solo":true}})])
        .unwrap();
    assert_eq!(take(&doc, None, Some(400)), [[0.125, -0.0625]; 400]);
    doc.edit(&[json!({"op":"set_mix_track","track":"beats:5","mix":{"solo_safe":true}})])
        .unwrap();
    assert_eq!(take(&doc, None, Some(400)), both);
    doc.edit(&[json!({"op":"set_mix_track","track":"beats:5","mix":{"mute":true}})])
        .unwrap();
    assert_eq!(take(&doc, None, Some(400)), [[0.125, -0.0625]; 400]);
}

#[test]
fn a_reverb_bus_is_equal_in_each_range_and_its_stems_add_up() {
    let mut doc = Document::new(20, 20).unwrap();
    doc.edit(&[
        json!({"op":"add_pattern","id":"p"}),
        json!({"op":"add_note","pattern":"p","id":"a","voice":"snare","start":0}),
        json!({"op":"add_note","pattern":"p","id":"b","voice":"keys","start":48,"length":96}),
        json!({"op":"place_pattern","id":"p1","pattern":"p","start":0}),
        json!({"op":"add_mix_bus","id":"hall","name":"Hall"}),
        json!({"op":"set_mix_track","track":"beats:1","mix":{"sends":[{"bus":"hall","gain_db":-6}]}}),
    ])
    .unwrap();
    let dry = take(&doc, None, None);
    let hall = |t60: f64| {
        json!({"op":"set_mix_track","track":"bus:hall","mix":{"inserts":[
            {"effect":{"kind":"reverb","t60":t60}}]}})
    };
    assert!(doc.edit(&[hall(60.0)]).is_err());
    doc.edit(&[hall(1.5)]).unwrap();
    let whole = take(&doc, None, None);
    assert_ne!(dry[90_000], whole[90_000]);
    assert_eq!(
        take(&doc, Some(50_001), Some(60_000)),
        whole[50_001..60_000]
    );
    let bytes = doc.export_stems(StemsOptions::default()).unwrap();
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut total = vec![[0.0; 2]; whole.len()];
    for name in ["voice-snare.wav", "voice-keys.wav"] {
        let mut bytes = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        for (out, frame) in total.iter_mut().zip(float_frames(&bytes)) {
            out[0] += f64::from(frame[0]);
            out[1] += f64::from(frame[1]);
        }
    }
    for (computed, mix) in total.iter().zip(whole) {
        near(mix[0], computed[0]);
        near(mix[1], computed[1]);
    }
}
