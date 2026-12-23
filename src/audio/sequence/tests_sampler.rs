use std::f64::consts::TAU;

use serde_json::{Value, json};

use crate::audio::wav;
use crate::{BeatSample, BeatSampleOptions, Document, NoteTest, SamplePlayback, WavDepth};

/// A sine sample at half of the full level.
fn sine(hz: f64, seconds: f64) -> Vec<u8> {
    let frames = (seconds * 48_000.0) as u32;
    let mut bytes = wav::header(wav::Format {
        sample_rate: 48_000,
        channels: 1,
        frames,
        depth: WavDepth::Pcm16,
    });
    for index in 0..frames {
        let value = 0.5 * (TAU * hz * f64::from(index) / 48_000.0).sin();
        bytes.extend(((value * 32_767.0) as i16).to_le_bytes());
    }
    bytes
}

fn options() -> BeatSampleOptions {
    BeatSampleOptions::new("tone", 69, SamplePlayback::Gate)
}

fn load(document: &mut Document, hz: f64, options: BeatSampleOptions) {
    document
        .apply_beat_sample(BeatSample::new(&sine(hz, 0.5), "horn", options).unwrap())
        .unwrap();
}

fn report(document: &Document, test: NoteTest) -> Value {
    document.test_note("horn", test).unwrap().report()
}

fn hz(report: &Value) -> f64 {
    report["partials"][0]["hz"].as_f64().unwrap()
}

fn a4() -> NoteTest {
    NoteTest {
        key: 69,
        velocity: 1.0,
        ..NoteTest::default()
    }
}

#[test]
fn a_loop_holds_a_tuned_note_and_the_release_ends_it() {
    let mut document = Document::new(8, 8).unwrap();
    // 100 waves of 480 Hz are a loop without a step.
    load(
        &mut document,
        480.0,
        BeatSampleOptions {
            tune_cents: 1200.0 * (440.0_f64 / 480.0).log2(),
            loop_ms: Some([100.0, 308.0 + 1.0 / 3.0]),
            release_ms: 300.0,
            ..options()
        },
    );
    let held = report(
        &document,
        NoteTest {
            seconds: 2.0,
            ..a4()
        },
    );
    assert!((hz(&held) - 440.0).abs() < 0.5, "{held}");
    assert_eq!(held["warnings"], json!([]));
    assert!((held["sounds_seconds"].as_f64().unwrap() - 2.3).abs() < 0.001);
    let sharp = report(
        &document,
        NoteTest {
            seconds: 2.0,
            cents: 100.0,
            ..a4()
        },
    );
    assert!((hz(&sharp) - 466.16).abs() < 0.5, "{sharp}");
}

#[test]
fn a_zone_plays_its_keys_and_the_other_sample_plays_the_rest() {
    let mut document = Document::new(8, 8).unwrap();
    load(&mut document, 440.0, options());
    let zone = |document: &mut Document, hz| {
        load(
            document,
            hz,
            BeatSampleOptions {
                keys: Some([72, 84]),
                velocities: Some([0.5, 1.0]),
                root_key: 72,
                ..options()
            },
        );
    };
    zone(&mut document, 2000.0);
    zone(&mut document, 1000.0);
    let play = |key, velocity| {
        hz(&report(
            &document,
            NoteTest {
                key,
                velocity,
                ..NoteTest::default()
            },
        ))
    };
    assert!((play(69, 1.0) - 440.0).abs() < 1.0);
    assert!((play(72, 1.0) - 1000.0).abs() < 1.0);
    assert!((play(72, 0.4) - 523.25).abs() < 1.0);
    let saved = serde_json::to_string(&document).unwrap();
    let loaded: Document = serde_json::from_str(&saved).unwrap();
    assert_eq!(report(&loaded, a4()), report(&document, a4()),);
}

#[test]
fn brightness_changes_only_the_high_sound() {
    let level = |hz: f64, brightness: f64| {
        let mut document = Document::new(8, 8).unwrap();
        load(&mut document, hz, options());
        report(&document, NoteTest { brightness, ..a4() })["loudest_db"]
            .as_f64()
            .unwrap()
    };
    for brightness in [-1.0, 1.0] {
        assert!((level(60.0, brightness) - level(60.0, 0.0)).abs() < 0.3);
        let high = level(8_000.0, brightness) - level(8_000.0, 0.0);
        let expected = if brightness > 0.0 {
            20.0..24.1
        } else {
            -24.1..-20.0
        };
        assert!(expected.contains(&high), "{brightness}: {high}");
    }
}

#[test]
fn wrong_sample_settings_name_the_field_and_its_range() {
    for (settings, words) in [
        (
            BeatSampleOptions {
                tune_cents: 1300.0,
                ..options()
            },
            "tune_cents is 1300",
        ),
        (
            BeatSampleOptions {
                start_ms: 600.0,
                ..options()
            },
            "500 ms",
        ),
        (
            BeatSampleOptions {
                loop_ms: Some([200.0, 900.0]),
                ..options()
            },
            "loop_ms",
        ),
        (
            BeatSampleOptions {
                keys: Some([80, 70]),
                ..options()
            },
            "keys 0 to 127",
        ),
    ] {
        let error = BeatSample::new(&sine(440.0, 0.5), "horn", settings)
            .err()
            .unwrap();
        assert!(error.contains(words), "{error}");
    }
}

#[test]
fn a_batch_places_sound_files() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let data = STANDARD.encode(sine(440.0, 0.5));
    let mut document = Document::new(8, 8).unwrap();
    document
        .edit(&[
            json!({"op":"place_clip","id":"a","audio_data":data,"start":10,"gain_db":-6}),
            json!({"op":"set_beat_sample","voice":"horn","audio_data":data}),
        ])
        .unwrap();
    let clip = document.inspect()["audio"]["clips"][0].clone();
    assert_eq!(
        (&clip["start"], &clip["gain_db"]),
        (&json!(10), &json!(-6.0))
    );
    assert!(document.test_note("horn", a4()).is_ok());
}
