//! `audio place` names the track of a clip, and the track does not depend on earlier edits.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use serde_json::{Value, json};

#[allow(dead_code, unused_imports)]
mod support;

const LENGTH: u64 = support::PULSE_FRAMES as u64;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("liris-audio-place-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.wav"), support::pulse_wav(2, 48_000)).unwrap();
        Self(root)
    }

    fn liris(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .arg("audio")
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let output = self.liris(args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        serde_json::from_slice(&output.stdout).unwrap_or_default()
    }

    fn fails(&self, args: &[&str]) -> String {
        let output = self.liris(args);
        assert!(!output.status.success(), "{args:?}");
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        error["error"].as_str().unwrap().to_owned()
    }

    fn track(&self, args: &[&str]) -> String {
        self.ok(args)["track"].as_str().unwrap().to_owned()
    }

    fn sound(&self, project: &str) -> Vec<u8> {
        self.ok(&["bounce", project, "mix.wav", "--bit-depth", "32f"]);
        let sound = fs::read(self.0.join("mix.wav")).unwrap();
        fs::remove_file(self.0.join("mix.wav")).unwrap();
        sound
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_new_clip_gets_the_same_track_before_and_after_a_mixer_edit() {
    let folder = Folder::new();
    let mut tracks = Vec::new();
    for (project, mixed) in [("plain.json", false), ("mixed.json", true)] {
        folder.ok(&["import", project, "a.wav", "--id", "one"]);
        if mixed {
            let before = folder.sound(project);
            folder.ok(&["set-mix-track", project, "audio:audio-1", "--pan", "0"]);
            assert_eq!(folder.sound(project), before);
        }
        tracks.push([
            folder.track(&["place", project, "two", "a.wav", "--start", "20000"]),
            folder.track(&["place", project, "three", "a.wav", "--start", "40000"]),
        ]);
    }
    assert_eq!(tracks[0], ["audio-2", "audio-3"]);
    assert_eq!(tracks[0], tracks[1]);
    assert_eq!(folder.sound("plain.json"), folder.sound("mixed.json"));
}

#[test]
fn a_named_track_holds_clips_and_is_created_when_it_is_new() {
    let folder = Folder::new();
    folder.ok(&["new", "song.json"]);
    let place = |id: &str, start: &str, more: &[&str]| {
        let args = [&["place", "song.json", id, "a.wav", "--start", start], more].concat();
        folder.ok(&args)
    };
    assert_eq!(
        place("low", "0", &["--track", "drums"]),
        json!({"revision":1,"action":"place","clip":"low","track":"drums","start":0,"length":LENGTH})
    );
    let part = [
        "--track",
        "drums",
        "--from",
        "100",
        "--to",
        "600",
        "--gain-db",
        "-6",
        "--fade-in",
        "20",
        "--fade-out",
        "30",
        "--muted",
        "true",
    ];
    let placed = place("high", "20000", &part);
    assert_eq!(placed["track"], "drums");
    assert_eq!(placed["length"], 500);
    let clip = folder.ok(&["inspect", "song.json", "high"]);
    for (field, value) in [
        ("offset", json!(100)),
        ("length", json!(500)),
        ("gain_db", json!(-6.0)),
        ("muted", json!(true)),
    ] {
        assert_eq!(clip[field], value, "{field}: {clip}");
    }
    assert_eq!(clip["fade_in"]["length"], 20);
    assert_eq!(clip["fade_out"]["length"], 30);
    // A clip without a track never joins the clips of a track that has a name.
    assert_eq!(place("free", "40000", &[])["track"], "audio-1");

    let fails = |more: &[&str]| {
        let args = [
            &["place", "song.json", "next", "a.wav", "--start", "100"],
            more,
        ]
        .concat();
        folder.fails(&args)
    };
    let error = fails(&["--track", "audio:drums"]);
    assert!(
        error.contains(&format!("\"low\" from 0 to {LENGTH}")),
        "{error}"
    );
    let error = fails(&["--to", "12001"]);
    assert!(
        error.contains(&format!(
            "to: 12001 is past the end of the file, which has {LENGTH}"
        )),
        "{error}"
    );
    let error = fails(&["--from", "50", "--to", "50"]);
    assert!(error.contains("from: 50 is not before"), "{error}");
    let error = fails(&["--to", "50", "--fade-in", "51"]);
    assert!(
        error.contains("fade_in: 51 sample frames is longer"),
        "{error}"
    );
    let error = fails(&["--lane", "1"]);
    assert!(
        error.contains("Unknown option --lane. Use ID SOURCE"),
        "{error}"
    );
    folder.ok(&["set-track", "song.json", "drums", "--locked", "true"]);
    let error = fails(&["--track", "drums"]);
    assert!(error.contains("track: \"drums\" is locked"), "{error}");
    assert_eq!(folder.ok(&["inspect", "song.json"])["revision"], 4);
}

#[test]
fn a_batch_places_clips_on_named_tracks_and_answers_where_they_are() {
    let folder = Folder::new();
    folder.ok(&["new", "song.json"]);
    let batch = json!([
        {"op":"place_clip","id":"a","path":"a.wav","start":0,"track":"drums"},
        {"op":"place_clip","id":"b","path":"a.wav","start":20000,"track":"drums","to":480,"fade_out":48},
        {"op":"place_clip","id":"c","path":"a.wav","start":40000},
        {"op":"set_mix_track","track":"audio:drums","mix":{"gain_db":-3}}
    ]);
    let answer = folder.ok(&["apply", "song.json", &batch.to_string()]);
    assert_eq!(
        answer["clips"],
        json!([
            {"clip":"a","track":"drums","start":0,"length":LENGTH},
            {"clip":"b","track":"drums","start":20000,"length":480},
            {"clip":"c","track":"audio-1","start":40000,"length":LENGTH}
        ])
    );
    let place = folder.ok(&["describe", "place"]);
    assert_eq!(place["batch_example"][0]["op"], "place_clip");
    assert!(place["batch"].is_null(), "{place}");
    let fields = &folder.ok(&["describe", "place_clip"])["fields"];
    for name in ["track", "from", "to", "fade_in", "fade_out", "gain_db"] {
        assert!(!fields[name].is_null(), "{name}: {fields}");
    }
}
