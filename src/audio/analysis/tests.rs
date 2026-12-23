use serde_json::{Value, json};

use super::*;
use crate::WavDepth;

fn song(edits: &[Value]) -> Document {
    let mut document = Document::new(32, 24).unwrap();
    document
        .edit(&[json!({"op":"add_pattern","id":"p","bars":4})])
        .unwrap();
    document.edit(edits).unwrap();
    document
}

fn note(id: &str, voice: &str, start: u32, length: u32, key: u8, velocity: f64) -> Value {
    json!({"op":"add_note","pattern":"p","id":id,"voice":voice,"start":start,
        "length":length,"key":key,"velocity":velocity})
}

fn place(track: u32) -> Value {
    json!({"op":"place_pattern","id":format!("place-{track}"),"pattern":"p","start":0,"track":track})
}

fn report(document: &Document) -> Value {
    document
        .analyze_audio(&AnalysisOptions::default())
        .unwrap()
        .report(false)
}

fn words(report: &Value) -> String {
    report["warnings"].to_string()
}

#[test]
fn a_melody_is_read_back_as_its_written_notes_and_starts() {
    let mut edits = vec![json!({"op":"set_beat_synth","voice":"keys","synth":
        {"waveform":"triangle","attack_ms":4,"release_ms":30,"gain":0.5}})];
    for (index, key) in [48, 55, 60, 64].into_iter().enumerate() {
        edits.push(note(
            &format!("n{index}"),
            "keys",
            index as u32 * 384,
            360,
            key,
            0.8,
        ));
    }
    edits.push(place(0));
    let report = report(&song(&edits));
    let rows = report["levels"]["rows"].as_array().unwrap();
    let pitches: Vec<_> = rows.iter().map(|row| row[6].as_str().unwrap()).collect();
    assert_eq!(pitches, ["C3", "G3", "C4", "E4"]);
    assert_eq!(rows[2][1], 3, "bar number");
    assert_eq!(report["hits"]["heard"], 4);
    assert_eq!(report["hits"]["written_without_a_start"], 0);
    assert!(report["hits"]["error_ms"]["p90"].as_f64().unwrap() < 5.0);
    assert!(!words(&report).contains("written"), "{report}");
    assert!(!words(&report).contains("click"), "{report}");
    assert!(report.to_string().len() < 1_500, "{report}");
}

#[test]
fn a_loud_track_hides_a_quiet_one_and_its_note_is_missing() {
    let mut document = song(&[
        json!({"op":"add_pattern","id":"q","bars":4}),
        json!({"op":"set_beat_synth","voice":"bass","synth":
            {"waveform":"saw","attack_ms":4,"release_ms":30,"gain":0.8}}),
        note("loud", "bass", 0, 1536, 45, 1.0),
        json!({"op":"add_note","pattern":"q","id":"soft","voice":"keys","start":0,
            "length":1536,"key":57,"velocity":0.05}),
        json!({"op":"place_pattern","id":"loud","pattern":"p","start":0,"track":0}),
        json!({"op":"place_pattern","id":"soft","pattern":"q","start":0,"track":1}),
    ]);
    let hidden = words(&report(&document));
    assert!(hidden.contains("beats:1 hides beats:2"), "{hidden}");
    document
        .edit(&[json!({"op":"set_mix_track","track":"beats:1","mix":{"gain_db":-60}})])
        .unwrap();
    let clear = words(&report(&document));
    assert!(!clear.contains("beats:1 hides beats:2"), "{clear}");
}

#[test]
fn a_track_is_measured_alone_and_an_unknown_one_lists_the_others() {
    let document = song(&[note("a", "keys", 0, 384, 69, 0.8), place(4)]);
    let options = AnalysisOptions {
        track: Some("beats:5".into()),
        ..Default::default()
    };
    let alone = document.analyze_audio(&options).unwrap();
    let mix = document.analyze_audio(&AnalysisOptions::default()).unwrap();
    assert_eq!(alone.frames, mix.frames);
    assert!(alone.channels.is_empty());
    let options = AnalysisOptions {
        track: Some("beats:1".into()),
        ..Default::default()
    };
    let error = document.analyze_audio(&options).err().unwrap();
    assert!(error.contains("beats:5"), "{error}");
}

#[test]
fn a_file_and_a_project_give_the_same_loudness_in_a_bar_range() {
    let document = song(&[
        note("a", "bass", 0, 700, 40, 0.8),
        note("b", "snare", 768, 24, 60, 0.8),
        place(0),
    ]);
    let wav = document
        .bounce_wav_with_depth(None, None, WavDepth::Float32)
        .unwrap();
    let options = AnalysisOptions {
        from: Some(TimePoint::parse("bar:2").unwrap()),
        to: Some(TimePoint::parse("bar:3:3").unwrap()),
        bpm: Some(120.0),
        ..Default::default()
    };
    let late = AnalysisOptions {
        from: Some(TimePoint::parse("bar:99").unwrap()),
        to: None,
        ..options.clone()
    };
    for error in [
        document.analyze_audio(&late).err().unwrap(),
        Analysis::of_sound(&wav, &late).err().unwrap(),
    ] {
        assert!(error.contains("range is empty"), "{error}");
        assert!(error.contains("ends at"), "{error}");
    }
    let project = document.analyze_audio(&options).unwrap();
    let file = Analysis::of_sound(&wav, &options).unwrap();
    assert_eq!((project.start, project.frames.len()), (96_000, 144_000));
    assert_eq!(project.frames, file.frames);
    let (project, file) = (project.report(true), file.report(true));
    assert_eq!(project["loudness"], file["loudness"]);
    assert_eq!(project["bands"], file["bands"]);
    let picture = Analysis::of_sound(&wav, &options)
        .unwrap()
        .picture("x")
        .unwrap();
    assert!(picture.starts_with(b"\x89PNG"));
}

#[test]
fn changes_name_the_place_the_loudness_and_the_new_hits() {
    let before = song(&[note("a", "keys", 0, 1536, 57, 0.5), place(0)]);
    let after = song(&[
        note("a", "keys", 0, 1536, 57, 0.5),
        note("b", "snare", 768, 24, 60, 1.0),
        place(0),
    ]);
    let read = |document: &Document| document.analyze_audio(&AnalysisOptions::default()).unwrap();
    assert_eq!(
        read(&before).changes_since(&read(&before))["same_sound"],
        true
    );
    let changes = read(&after).changes_since(&read(&before));
    let words = changes["words"].to_string();
    assert!(
        words.contains("differs from 4.00 s (bar 3:1.00)"),
        "{words}"
    );
    assert!(words.contains("New starts of hits: 1 (4.00 s"), "{words}");
    let rows = changes["levels"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{changes}");
    assert_eq!(rows[0][1], 3);
    assert!(rows[0][5].as_f64().unwrap() > 6.0, "{changes}");
}

#[test]
fn times_accept_seconds_and_bars_and_refuse_other_words() {
    assert_eq!(TimePoint::parse("2.5"), Ok(TimePoint::Seconds(2.5)));
    assert_eq!(
        TimePoint::parse("bar:9:2.5"),
        Ok(TimePoint::Bar { bar: 9, beat: 2.5 })
    );
    for wrong in ["", "-1", "bar:0", "bar:2:5", "bar:x", "nan", "2s"] {
        assert!(TimePoint::parse(wrong).is_err(), "{wrong}");
    }
}
