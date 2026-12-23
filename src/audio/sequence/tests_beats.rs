use std::io::{Cursor, Read};

use serde_json::{Value, json};
use zip::ZipArchive;

use super::*;
use crate::audio::{StemsGroup, StemsOptions, WavDepth, wav};

fn authored_sample(rate: u32, frames: u32) -> Vec<u8> {
    let mut bytes = wav::header(wav::Format {
        sample_rate: rate,
        channels: 2,
        frames,
        depth: WavDepth::Pcm16,
    });
    for index in 0..frames {
        bytes.extend((16_384 + (index % 512) as i16).to_le_bytes());
        bytes.extend((-8192_i16).to_le_bytes());
    }
    bytes
}

fn fixture(rate: u32, playback: SamplePlayback) -> Document {
    let mut doc = Document::new(20, 20).unwrap();
    doc.audio = Some(Audio::new(rate));
    let sample = authored_sample(44_100, 35_280);
    doc.apply_beat_sample(
        BeatSample::new(
            &sample,
            "keys",
            BeatSampleOptions {
                release_ms: 0.0,
                ..BeatSampleOptions::new("Stereo markers", 60, playback)
            },
        )
        .unwrap(),
    )
    .unwrap();
    doc.edit(&[
        json!({"op":"set_tempo_map","points":[{"tick":96,"bpm":60},{"tick":192,"bpm":180}]}),
        json!({"op":"add_pattern","id":"p"}),
    ])
    .unwrap();
    doc
}

fn raw(bytes: &[u8]) -> &[[u8; 8]] {
    let data = &bytes[WavDepth::Float32.header_bytes()..];
    let (frames, incomplete) = data.as_chunks();
    assert!(incomplete.is_empty());
    frames
}

fn frame(bytes: &[u8; 8]) -> [f32; 2] {
    [
        f32::from_le_bytes(bytes[..4].try_into().unwrap()),
        f32::from_le_bytes(bytes[4..].try_into().unwrap()),
    ]
}

fn bounce(doc: &Document) -> Vec<u8> {
    doc.bounce_wav_with_depth(None, None, WavDepth::Float32)
        .unwrap()
}

#[test]
fn half_sample_ties_round_up_at_tempo_boundaries() {
    for (rate, split, tempo, expected) in [(44_100, 56, 120.0, 12_863), (48_000, 3, 320.0, 438)] {
        let clock = Clock::new(
            120.0,
            &[
                TempoPoint {
                    tick: 1,
                    bpm: tempo,
                },
                TempoPoint {
                    tick: split,
                    bpm: 90.0,
                },
            ],
        )
        .unwrap();
        assert_eq!(clock.sample(split, rate), expected);
        assert_eq!(clock.tick(expected, rate), split);
        let faster = Clock::new(
            120.0,
            &[
                TempoPoint {
                    tick: 1,
                    bpm: tempo + 0.0001,
                },
                TempoPoint {
                    tick: split,
                    bpm: 90.0,
                },
            ],
        )
        .unwrap();
        assert_eq!(faster.sample(split, rate), expected - 1);
    }
}

#[test]
fn beats_two_step_clock_and_trim_gate_at_both_sample_rates() {
    for rate in [44_100, 48_000] {
        let mut doc = fixture(rate, SamplePlayback::Gate);
        for (tick, frames) in [
            (0, 0),
            (96, rate / 2),
            (192, rate * 3 / 2),
            (288, rate * 11 / 6),
        ] {
            let report = doc.read_beat_clock(Some(tick)).unwrap();
            assert_eq!(report["sample"], frames);
        }
        doc.edit(&[
            json!({"op":"add_note","pattern":"p","id":"orphan","voice":"keys","start":12,"length":60,"pan":-1,"velocity":1}),
            json!({"op":"add_note","pattern":"p","id":"gate","voice":"keys","start":32,"length":80,"pan":1,"velocity":1}),
            json!({"op":"place_pattern","id":"left","pattern":"p","start":80,"offset":32,"length":16}),
            json!({"op":"place_pattern","id":"right","pattern":"p","start":120,"offset":32,"length":96}),
            json!({"op":"place_pattern","id":"last","pattern":"p","start":260,"offset":32,"length":48,"muted":true}),
        ]).unwrap();
        let bytes = bounce(&doc);
        let expected = |tick| {
            doc.read_beat_clock(Some(tick)).unwrap()["sample"]
                .as_u64()
                .unwrap() as usize
        };
        let first = expected(80);
        let last = expected(96);
        let straddle = expected(120);
        let release = expected(200);
        let signal = raw(&bytes);
        assert_eq!(signal.len(), expected(308));
        for (index, sample) in signal.iter().enumerate() {
            let sample = frame(sample);
            if (first..last).contains(&index) || (straddle..release).contains(&index) {
                assert_eq!(sample, [0.0, -0.25], "frame {index}");
            } else {
                assert_eq!(sample, [0.0, 0.0], "frame {index}");
            }
        }
        let excerpt = doc
            .bounce_wav_with_depth(
                Some((last - 1) as u32),
                Some((release + 1) as u32),
                WavDepth::Float32,
            )
            .unwrap();
        assert_eq!(raw(&excerpt), &signal[last - 1..release + 1]);
        for (group, name) in [
            (StemsGroup::Voice, "voice-keys.wav"),
            (StemsGroup::Track, "track-01.wav"),
        ] {
            let options = StemsOptions {
                group,
                depth: WavDepth::Float32,
                ..Default::default()
            };
            let first = doc.export_stems(options).unwrap();
            let second = doc.export_stems(options).unwrap();
            assert_eq!(first, second);
            let mut zip = ZipArchive::new(Cursor::new(first)).unwrap();
            let mut wav = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut wav).unwrap();
            assert_eq!(wav, bytes);
        }
    }
}

#[test]
fn beats_two_gated_synth_and_oneshot_sample_remain_in_trimmed_placement() {
    let mut doc = fixture(48_000, SamplePlayback::OneShot);
    doc.edit(&[
        json!({"op":"set_tempo","swing":1}),
        json!({"op":"set_beat_synth","voice":"bass","synth":{"waveform":"triangle","attack_ms":0,"release_ms":0,"gain":0.4}}),
        json!({"op":"add_note","pattern":"p","id":"short","voice":"keys","start":64,"length":1,"pan":-1,"key":72,"velocity":1}),
        json!({"op":"add_note","pattern":"p","id":"delay-outside","voice":"keys","start":72,"length":32,"pan":1,"velocity":1}),
        json!({"op":"add_note","pattern":"p","id":"long","voice":"bass","start":65,"length":60,"pan":1,"velocity":1}),
        json!({"op":"place_pattern","id":"trimmed","pattern":"p","start":80,"offset":64,"length":16}),
    ]).unwrap();
    let bytes = bounce(&doc);
    let frames = raw(&bytes);
    assert_eq!(frames.len(), 24_000);
    assert_eq!(frame(&frames[19_999]), [0.0, 0.0]);
    assert_eq!(frame(&frames[20_000]), [0.5, 0.0]);
    let second = frame(&frames[20_001])[0];
    assert!((second - (16_384.0_f32 + 1.8375) / 32_768.0).abs() < 1e-7);
    assert_eq!(frame(&frames[20_250])[1], -0.4);
    assert!(frame(&frames[23_999])[0] > 0.49);
    let after = doc
        .bounce_wav_with_depth(Some(24_000), Some(24_100), WavDepth::Float32)
        .unwrap();
    assert!(raw(&after).iter().all(|data| frame(data) == [0.0, 0.0]));
    let file = doc.export_midi(MidiOptions::default()).unwrap();
    let report = MidiImport::new(&file, MidiSplitMode::Single).unwrap();
    assert_eq!(report.summary().notes, 2);
    assert_eq!(report.summary().duration_ticks, 96);
    assert_eq!(report.summary().tempo_points, 0);
    let reloaded: Document = serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
    assert_eq!(bounce(&reloaded), bytes);
    assert_eq!(
        reloaded.read_beat_instruments(),
        doc.read_beat_instruments()
    );
}

#[test]
fn beats_two_invalid_changes_are_atomic_and_default_clock_stays_fixed() {
    let mut doc = fixture(48_000, SamplePlayback::Gate);
    let before = doc.inspect();
    for invalid in [
        json!({"op":"set_tempo_map","points":[{"tick":0,"bpm":80}]}),
        json!({"op":"set_tempo_map","points":[{"tick":4,"bpm":80},{"tick":4,"bpm":90}]}),
        json!({"op":"set_tempo_map","points":[{"tick":2000000,"bpm":80}]}),
        json!({"op":"set_tempo_map","points":[{"tick":5,"bpm":0}]}),
        json!({"op":"set_tempo_map","points":(1..=257).map(|tick|json!({"tick":tick,"bpm":90})).collect::<Vec<Value>>()}),
        json!({"op":"place_pattern","id":"bad","pattern":"p","start":0,"offset":350,"length":48}),
        json!({"op":"set_beat_synth","voice":"keys","synth":{"waveform":"sine","gain":8,"attack_ms":4,"release_ms":18}}),
        json!({"op":"set_beat_sample_controls","voice":"keys","options":{"name":"","root_key":60,"playback":"gate"}}),
    ] {
        assert!(
            doc.edit(&[json!({"op":"set_tempo","bpm":98}), invalid])
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }
    doc.edit(&[json!({"op":"set_tempo_map","points":[]})])
        .unwrap();
    assert_eq!(doc.read_beat_clock(Some(192)).unwrap()["sample"], 48_000);
    assert!(doc.inspect()["audio"]["beat_clock"].is_null());
    let unchanged = Document::new(20, 20).unwrap();
    assert_eq!(
        unchanged.read_beat_clock(Some(192)).unwrap()["sample"],
        48_000
    );
}

#[test]
fn beats_two_sample_and_synth_follow_playlist_mixer_tracks() {
    let mut doc = fixture(48_000, SamplePlayback::Gate);
    doc.edit(&[
        json!({"op":"add_note","pattern":"p","id":"sample","voice":"keys","start":96,"length":24,"pan":-1,"velocity":1}),
        json!({"op":"set_beat_synth","voice":"bass","synth":{"waveform":"sine","gain":0.5,"attack_ms":0,"release_ms":8}}),
        json!({"op":"add_note","pattern":"p","id":"synth","voice":"bass","start":96,"length":24,"pan":1,"velocity":1}),
        json!({"op":"place_pattern","id":"mix","pattern":"p","start":0,"track":3}),
        json!({"op":"set_mix_track","track":"beats:4","mix":{"gain_db":-6}})
    ]).unwrap();
    let wet = bounce(&doc);
    let decoded = raw(&wet);
    assert!(
        decoded[..24_000]
            .iter()
            .all(|sample| frame(sample) == [0.0; 2])
    );
    assert!((frame(&decoded[24_000])[0] - 0.5 * 10.0_f32.powf(-6.0 / 20.0)).abs() < 1e-7);
    assert_ne!(frame(&decoded[24_020])[1], 0.0);
    doc.edit(&[json!({"op":"set_mix_track","track":"beats:4","mix":{"mute":true}})])
        .unwrap();
    assert!(
        raw(&bounce(&doc))
            .iter()
            .all(|sample| frame(sample) == [0.0; 2])
    );
}
