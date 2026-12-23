use serde_json::{Value, json};

use crate::{Document, NoteTest, TestedNote, WavDepth};

fn test(instrument: &Value, test: NoteTest) -> Value {
    TestedNote::of_instrument(&instrument.to_string(), test)
        .unwrap()
        .report()
}

fn near(value: &Value, expected: f64, tolerance: f64) {
    let found = value.as_f64().unwrap_or(f64::NAN);
    assert!(
        (found - expected).abs() <= tolerance,
        "{found} is not {expected}"
    );
}

const A4: NoteTest = NoteTest {
    key: 69,
    velocity: 1.0,
    seconds: 0.5,
    cents: 0.0,
    brightness: 0.0,
};

#[test]
fn a_ringing_bell_has_its_written_partials_and_falls() {
    let bell = json!({"layers":[
        {"wave":"sine","t60":3},
        {"wave":"sine","ratio":2.7,"db":-9,"t60":0.9},
        {"wave":"sine","ratio":1.2,"db":-4,"cents":30,"t60":2}
    ],"amp":{"attack_ms":0,"ring":true},"gain_db":-12});
    let report = test(&bell, A4);
    let partials = report["partials"].as_array().unwrap();
    assert_eq!(partials.len(), 3, "{report}");
    for (partial, hz, db, seconds) in [
        (&partials[0], 440.0, 0.0, 3.0),
        (&partials[1], 537.23, -4.0, 2.0),
        (&partials[2], 1188.0, -9.0, 0.9),
    ] {
        near(&partial["hz"], hz, 0.4);
        near(&partial["fall_seconds"], seconds, 0.03 * seconds);
        // The measured window covers the fall, so a short partial reads lower.
        assert!(partial["db"].as_f64().unwrap() <= db + 1.5, "{report}");
    }
    assert_eq!(report["held_seconds"], 0.5);
    near(&report["sounds_seconds"], 4.5, 0.001);
    near(&report["falls_60_db_seconds"], 2.9, 0.15);
    assert_eq!(report["warnings"], json!([]));
}

#[test]
fn a_held_wave_has_its_level_and_releases_without_a_click() {
    let organ = json!({"layers":[{"wave":"sine"}],"amp":{"attack_ms":5,"release_ms":200}});
    let report = test(&organ, A4);
    // A note in the middle gives half of its power to each side.
    near(&report["peak_db"], -3.0, 0.05);
    near(&report["loudest_db"], -6.0, 0.1);
    near(&report["sounds_seconds"], 0.7, 0.001);
    assert_eq!(report["warnings"], json!([]));
    assert_eq!(
        report["partials"][0]["fall_seconds"],
        Value::Null,
        "{report}"
    );
}

#[test]
fn a_noise_band_has_the_level_of_a_sine_inside_its_edges() {
    let wind = json!({"layers":[{"wave":"noise","band_hz":[400,1600]}],"amp":{"attack_ms":0,"release_ms":0}});
    let report = test(&wind, NoteTest { seconds: 4.0, ..A4 });
    // The loudest 10 ms of a noise are above its mean.
    near(&report["loudest_db"], -3.5, 1.5);
    near(&report["center_hz"], 1_100.0, 120.0);
}

#[test]
fn a_filter_and_a_soft_key_make_the_note_dull() {
    let pluck = json!({"layers":[{"wave":"saw"}],
        "filter":{"type":"lowpass","hz":300,"semitones":36,"decay_ms":400,"soft_semitones":24}});
    let bright = test(&pluck, A4);
    let dull = test(
        &pluck,
        NoteTest {
            velocity: 0.2,
            ..A4
        },
    );
    let center = |report: &Value| report["center_hz"].as_f64().unwrap();
    let high = |report: &Value| report["octaves"]["4k"].as_f64().unwrap();
    assert!(high(&bright) > high(&dull) + 8.0, "{bright} {dull}");
    let plain = test(&json!({"layers":[{"wave":"saw"}]}), A4);
    assert!(center(&plain) > center(&bright));
}

#[test]
fn every_wave_starts_near_zero_and_has_no_offset() {
    for wave in ["sine", "triangle", "saw", "square"] {
        let note = TestedNote::of_instrument(
            &json!({"layers":[{"wave":wave}],"amp":{"attack_ms":0,"release_ms":5}}).to_string(),
            NoteTest { seconds: 1.0, ..A4 },
        )
        .unwrap();
        let report = note.report();
        near(&report["partials"][0]["ratio"], 1.0, 0.001);
        near(&report["peak_db"], -3.0, 0.7);
    }
}

fn bell_song() -> Document {
    let mut document = Document::new(32, 24).unwrap();
    document
        .edit(&[
            json!({"op":"set_instrument","voice":"bell","instrument":{
                "layers":[{"wave":"sine","t60":3},{"wave":"noise","db":-10,"t60":0.5,"band_hz":[2000,8000]},
                    {"wave":"saw","db":-20,"t60":2,"pan":-0.5}],
                "filter":{"type":"lowpass","hz":2000,"semitones":24,"decay_ms":500},
                "vibrato":{"hz":5,"cents":10},"amp":{"ring":true},"gain_db":-12}}),
            json!({"op":"add_pattern","id":"p","bars":2}),
            json!({"op":"add_note","pattern":"p","id":"a","voice":"bell","start":0,"length":24,"key":57}),
            json!({"op":"add_note","pattern":"p","id":"b","voice":"bell","start":200,"length":24,"key":64}),
        ])
        .unwrap();
    document
}

#[test]
fn a_part_of_a_song_is_equal_to_the_same_part_of_the_full_song() {
    let document = bell_song();
    let bounce = |from, to| {
        let bytes = document
            .bounce_wav_with_depth(Some(from), Some(to), WavDepth::Float32)
            .unwrap();
        bytes[WavDepth::Float32.header_bytes()..].to_vec()
    };
    let full = bounce(0, 192_000);
    assert!(full.chunks_exact(4).any(|sample| sample != [0; 4]));
    assert_eq!(bounce(60_001, 70_000), full[60_001 * 8..70_000 * 8]);
}

#[test]
fn a_named_voice_needs_its_instrument_and_survives_a_saved_project() {
    let mut document = bell_song();
    let missing = document
        .edit(&[json!({"op":"add_note","pattern":"p","id":"c","voice":"gong","start":0})])
        .unwrap_err()
        .to_string();
    assert!(
        missing.contains("gong") && missing.contains("bell"),
        "{missing}"
    );
    let used = document
        .edit(&[json!({"op":"reset_beat_instrument","voice":"bell"})])
        .unwrap_err()
        .to_string();
    assert!(used.contains("bell"), "{used}");
    let saved = serde_json::to_string(&document).unwrap();
    let loaded: Document = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        loaded.bounce_wav(None, None).unwrap(),
        document.bounce_wav(None, None).unwrap()
    );
    assert_eq!(loaded.read_beat_instruments()["slots"][5]["voice"], "bell");
    assert!(document.test_note("bell", A4).is_ok());
    assert!(document.test_note("gong", A4).is_err());
}

#[test]
fn a_wrong_instrument_names_the_field_and_its_range() {
    for (instrument, words) in [
        (json!({"layers":[]}), "1 to 32 layers"),
        (
            json!({"layers":[{"wave":"sine"},{"wave":"sine","t60":90}]}),
            "layers[1]: t60 is 90",
        ),
        (
            json!({"layers":[{"wave":"sine"}],"amp":{"ring":true}}),
            "needs t60",
        ),
        (
            json!({"layers":[{"wave":"sine","band_hz":[1,2]}]}),
            "noise layer",
        ),
        (json!({"layers":[{"wave":"sine","volume":1}]}), "volume"),
    ] {
        let error = TestedNote::of_instrument(&instrument.to_string(), A4)
            .err()
            .unwrap();
        assert!(error.contains(words), "{error}");
    }
}
