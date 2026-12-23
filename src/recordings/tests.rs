use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};

use serde_json::json;

use super::*;
use crate::{Document, ProjectEdit, ProjectError, ProjectFile};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let path = base.join(format!("liris-recordings-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn atom(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    [&(bytes.len() as u32 + 8).to_be_bytes()[..], kind, bytes].concat()
}

fn local_container(local: bool) -> Vec<u8> {
    let url = atom(b"url ", &[0, 0, 0, u8::from(local)]);
    let entry = atom(b"avc1", &[0, 0, 0, 0, 0, 0, 0, 1]);
    let dref = atom(
        b"dref",
        &[&[0, 0, 0, 0, 0, 0, 0, 1], url.as_slice()].concat(),
    );
    let stsd = atom(
        b"stsd",
        &[&[0, 0, 0, 0, 0, 0, 0, 1], entry.as_slice()].concat(),
    );
    let media = atom(
        b"minf",
        &[atom(b"dinf", &dref), atom(b"stbl", &stsd)].concat(),
    );
    let track = atom(b"trak", &atom(b"mdia", &media));
    [
        atom(b"ftyp", b"isom\0\0\0\0"),
        atom(b"moov", &track),
        atom(b"mdat", b"footage"),
    ]
    .concat()
}

fn fixture_source(bytes: &[u8]) -> RecordingSource {
    RecordingSource {
        id: "recording-test".into(),
        path: "take.mp4".into(),
        sha256: format!("{:x}", Sha256::digest(bytes)),
        byte_length: bytes.len() as u64,
        duration_us: 10_839_000_000,
        width: 1920,
        height: 1080,
        rotation: 90,
        time_base: RecordingRational {
            numerator: 1,
            denominator: 24_000,
        },
        fps: RecordingRational {
            numerator: 24_000,
            denominator: 1001,
        },
        transcript: None,
        speaker_aliases: Default::default(),
        slate: Default::default(),
        video_stream_index: 0,
        matrix: None,
        audio: Some(RecordingAudio {
            stream_index: 1,
            sample_rate: 48_000,
            channels: 2,
        }),
    }
}

#[test]
fn recording_metadata_round_trips_without_accessing_media_and_validates_fields() {
    let plain = Document::new(32, 32).unwrap().inspect();
    assert!(plain.get("recordings").is_none());
    let mut state = plain;
    let source = fixture_source(b"media");
    state["recordings"] = json!([source]);
    let document: Document = serde_json::from_value(state.clone()).unwrap();
    assert_eq!(document.recordings(), &[source]);
    assert_eq!(document.inspect()["recordings"], state["recordings"]);
    for (name, value) in [
        ("id", json!("../outside")),
        ("path", json!("../outside.mp4")),
        ("path", json!("https://host/take.mp4")),
        ("path", json!("folder\\take.mp4")),
        ("path", json!("C:/take.mp4")),
        ("path", json!("folder/../take.mp4")),
        ("byte_length", json!(0)),
        ("sha256", json!("not-a-digest")),
        ("duration_us", json!(0)),
        ("rotation", json!(360)),
        ("fps", json!({"numerator":24000,"denominator":0})),
        (
            "audio",
            json!({"stream_index":0,"sample_rate":48000,"channels":2}),
        ),
    ] {
        let mut invalid = state.clone();
        invalid["recordings"][0][name] = value;
        assert!(
            serde_json::from_value::<Document>(invalid).is_err(),
            "{name}"
        );
    }
    let first = state["recordings"][0].clone();
    state["recordings"].as_array_mut().unwrap().push(first);
    assert!(serde_json::from_value::<Document>(state).is_err());
}

#[test]
fn recording_edits_require_guards_and_preserve_exact_history() {
    let scratch = Directory::new();
    let movie = local_container(true);
    fs::write(scratch.0.join("take.mp4"), &movie).unwrap();
    fs::write(scratch.0.join("copy.mp4"), &movie).unwrap();
    let root = RecordingRoot::new(&scratch.0).unwrap();
    let project = ProjectFile::new(scratch.0.join("edit.json"));
    let initial = project.create(Document::new(32, 32).unwrap()).unwrap();
    let source = fixture_source(&movie);
    let attach = || {
        ProjectEdit::Recording(RecordingEdit::Attach(PreparedRecording::known(
            source.clone(),
        )))
    };
    assert!(project.update(None, attach()).is_err());
    let saved = project.update(Some(initial.revision), attach()).unwrap();
    assert!(matches!(
        project.update(Some(initial.revision), attach()),
        Err(ProjectError::Conflict { .. })
    ));
    let mut duplicate = source.clone();
    duplicate.path = "copy.mp4".into();
    assert!(
        project
            .update(
                Some(saved.revision),
                ProjectEdit::Recording(RecordingEdit::Attach(PreparedRecording::known(duplicate))),
            )
            .is_err()
    );
    assert_eq!(project.read().unwrap().revision, saved.revision);
    assert!(
        root.prepare_with_id("does-not-exist.mp4", "../invalid")
            .err()
            .unwrap()
            .contains("Invalid recording ID")
    );
    fs::remove_file(scratch.0.join("take.mp4")).unwrap();
    assert_eq!(root.status(&source), RecordingStatus::Missing);
    assert!(root.preview_relink(&source, "copy.mp4").can_relink);
    assert_eq!(project.read().unwrap().revision, saved.revision);
    let next = root.prepare_relink(&source, "copy.mp4").unwrap();
    let relinked = project
        .update(
            Some(saved.revision),
            ProjectEdit::Recording(RecordingEdit::Relink(next)),
        )
        .unwrap();
    let replacement = relinked.document.recording(&source.id).unwrap();
    assert_eq!(replacement.path, "copy.mp4");
    let mut file = root.open_verified(replacement).unwrap();
    file.seek(SeekFrom::End(-7)).unwrap();
    let mut tail = [0; 7];
    file.read_exact(&mut tail).unwrap();
    assert_eq!(&tail, b"footage");
    drop(file);
    let changed = root.browse("").unwrap();
    assert!(changed.iter().any(|entry| entry.path == "copy.mp4"));
    let removed = project
        .update(
            Some(relinked.revision),
            ProjectEdit::Recording(RecordingEdit::Remove(source.id.clone())),
        )
        .unwrap();
    assert!(removed.document.recordings().is_empty());
    let undo_remove = project
        .update(Some(removed.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(
        undo_remove.document.recording(&source.id).unwrap().path,
        "copy.mp4"
    );
    let undo_relink = project
        .update(Some(undo_remove.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(undo_relink.document.recording(&source.id).unwrap(), &source);
    let redo = project
        .update(Some(undo_relink.revision), ProjectEdit::Redo)
        .unwrap();
    assert_eq!(
        redo.document.recording(&source.id).unwrap().path,
        "copy.mp4"
    );
    assert_eq!(
        project.read().unwrap().document.recordings(),
        redo.document.recordings()
    );
    assert!(fs::metadata(scratch.0.join("edit.json")).unwrap().len() < 10_000);
}

#[test]
fn recording_root_rejects_external_references_and_changed_content() {
    let scratch = Directory::new();
    let bytes = local_container(false);
    fs::write(scratch.0.join("take.mp4"), &bytes).unwrap();
    let root = RecordingRoot::new(&scratch.0).unwrap();
    let source = fixture_source(&bytes);
    assert!(root.probe("take.mp4").unwrap_err().contains("External"));
    assert!(
        root.open_verified(&source)
            .unwrap_err()
            .contains("External")
    );
    let altered = local_container(true);
    assert_eq!(bytes.len(), altered.len());
    fs::write(scratch.0.join("take.mp4"), &altered).unwrap();
    assert_eq!(root.status(&source), RecordingStatus::Changed);
    assert!(!root.preview_relink(&source, "take.mp4").can_relink);
    assert!(root.open_verified(&source).is_err());
    for path in [
        "/take.mp4",
        "folder//take.mp4",
        "../take.mp4",
        "take.mov/.",
        "NUL.mp4",
    ] {
        assert_eq!(
            root.preview_relink(&source, path).status,
            RecordingStatus::Unsafe
        );
    }
}

#[cfg(unix)]
#[test]
fn recording_root_rejects_symlink_components_and_special_files() {
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, fs::symlink},
    };

    let local = Directory::new();
    let external = Directory::new();
    let root = RecordingRoot::new(&local.0).unwrap();
    let bytes = local_container(true);
    fs::write(external.0.join("take.mp4"), &bytes).unwrap();
    symlink(&external.0, local.0.join("escape")).unwrap();
    symlink(external.0.join("take.mp4"), local.0.join("alias.mp4")).unwrap();
    let fifo = CString::new(local.0.join("pipe.mp4").as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let source = fixture_source(&bytes);
    for path in ["escape/take.mp4", "alias.mp4", "pipe.mp4"] {
        assert_eq!(
            root.preview_relink(&source, path).status,
            RecordingStatus::Unsafe
        );
    }
    assert!(RecordingRoot::new(local.0.join("escape")).is_err());
    assert!(root.browse("escape").is_err());
    assert!(root.browse("").unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn recording_directory_pins_allow_child_publication_and_preserve_file_sharing() {
    use std::{io::Write, os::windows::fs::OpenOptionsExt};

    const DELETE_ACCESS: u32 = 0x0001_0000;
    let scratch = Directory::new();
    let ancestor = scratch.0.join("ancestor");
    let selected = ancestor.join("selected");
    fs::create_dir_all(&selected).unwrap();
    let root = RecordingRoot::new(&selected).unwrap();

    let movie = selected.join("source.mp4");
    fs::write(&movie, b"original").unwrap();
    let original = root.open_movie("source.mp4").unwrap();
    let sibling = ancestor.join("sibling.tmp");
    fs::write(&sibling, b"project").unwrap();
    fs::rename(&sibling, ancestor.join("sibling.json")).unwrap();

    let cache = root.open_cache().unwrap();
    let cache_path = selected.join("liris-recording-proxies-v1");
    let manifest = cache_path.join("manifest.json");
    fs::write(&manifest, b"old manifest").unwrap();
    let mut temporary = cache.create("replacement.tmp").unwrap();
    temporary.write_all(b"new manifest").unwrap();
    drop(temporary);
    cache.replace("replacement.tmp", "manifest.json").unwrap();
    assert_eq!(fs::read(&manifest).unwrap(), b"new manifest");

    let open_delete =
        |path: &std::path::Path| fs::OpenOptions::new().access_mode(DELETE_ACCESS).open(path);
    assert!(fs::OpenOptions::new().write(true).open(&movie).is_err());
    assert!(open_delete(&movie).is_err());
    let cached = cache.open("manifest.json").unwrap();
    assert!(fs::OpenOptions::new().write(true).open(&manifest).is_err());
    assert!(open_delete(&manifest).is_ok());

    let renamed_ancestor = scratch.0.join("renamed");
    assert!(fs::rename(&ancestor, &renamed_ancestor).is_err());
    assert!(fs::rename(&selected, ancestor.join("moved")).is_err());
    assert!(fs::rename(&cache_path, selected.join("moved-cache")).is_err());
    drop(cached);
    drop(original);
    assert!(open_delete(&movie).is_ok());
    drop(cache);
    drop(root);
    fs::rename(&ancestor, &renamed_ancestor).unwrap();
}

#[test]
fn native_mov_picture_and_sound_use_exact_empty_local_aliases() {
    let scratch = Directory::new();
    let mut document = Document::new(32, 24).unwrap();
    document.edit(&[
        json!({"op":"set_timeline","fps":24,"frames":4}),
        json!({"op":"create","kind":"rectangle","id":"backdrop","x":0,"y":0,"width":32,"height":24,"fill":"#225588"}),
    ]).unwrap();
    let pcm = vec![0; 8_000 * 4];
    let wave = crate::audio::recording_pcm16_wav(48_000, 2, 8_000, &pcm).unwrap();
    document
        .apply_wav(crate::audio::WavPlacement::new(&wave, "microphone", 0).unwrap())
        .unwrap();
    let (bytes, _) = document
        .mov_export(crate::AnimationOptions::default(), 90, true)
        .unwrap();
    let aliases: Vec<_> = bytes
        .windows(8)
        .enumerate()
        .filter_map(|(index, chunk)| (chunk == b"alis\0\0\0\x01").then_some(index))
        .collect();
    assert_eq!(aliases.len(), 2);
    let root = RecordingRoot::new(&scratch.0).unwrap();
    let mut source = fixture_source(&bytes);
    source.path = "native.mov".into();
    let path = scratch.0.join(&source.path);
    fs::write(&path, &bytes).unwrap();
    assert!(root.open_verified(&source).is_ok());
    for (offset, invalid) in [(7, 0), (0, b'x'), (usize::MAX, 1)] {
        let mut changed = bytes.clone();
        let alias = aliases[0];
        if offset == usize::MAX {
            // The data entry must declare precisely the empty 12-byte form.
            changed[alias - 1] = 13;
        } else {
            changed[alias + offset] = invalid;
        }
        fs::write(&path, changed).unwrap();
        assert!(root.probe("native.mov").unwrap_err().contains("External"));
    }
}

#[test]
fn source_slate_reviews_authorized_fields_and_keeps_independent_episode_ranges() {
    use crate::episode::{EpisodeEdit, EpisodeProposal};
    let scratch = Directory::new();
    let file = ProjectFile::new(scratch.0.join("slate.json"));
    let other = ProjectFile::new(scratch.0.join("other.json"));
    let mut document = Document::new(64, 48).unwrap();
    let mut a = fixture_source(b"synthetic a");
    a.id = "shore".into();
    let mut b = a.clone();
    b.id = "other".into();
    b.path = "other.mov".into();
    b.slate.take = "B4".into();
    document.recordings = vec![a, b.clone()].into();
    document
        .edit(&[json!({"op":"set_timeline","fps":24,"frames":48})])
        .unwrap();
    let proposal: EpisodeProposal = serde_json::from_value(json!({
        "brief":{"audience":"Field crew","target_duration_us":800000},
        "clips":[
            {"id":"entrance","source":{"recording":"shore","start_us":250000,"end_us":650000},"reason":"Show the entrance"},
            {"id":"detail","source":{"recording":"shore","start_us":1250000,"end_us":1650000},"reason":"Read the marker"}
        ]
    })).unwrap();
    document
        .edit_episode(EpisodeEdit::Save { proposal }, 0, 1)
        .unwrap();
    let draft = serde_json::to_value(document.episode_draft()).unwrap();
    file.create(document.clone()).unwrap();
    other.create(document).unwrap();
    let edit: slate::Patch = serde_json::from_value(json!({
        "scene":"Café quay","take":"02B","log_note":"Wide take\nWind at the end"
    }))
    .unwrap();
    let result = file.preview_recording_slate(0, "shore", &edit).unwrap();
    assert_eq!(result["before"], json!({}));
    assert_eq!(result["after"]["take"], "02B");
    assert_eq!(
        result["uses"],
        json!([
            {"scope":"draft_choice","id":"entrance","start_us":250000,"end_us":650000},
            {"scope":"draft_choice","id":"detail","start_us":1250000,"end_us":1650000},
        ])
    );
    let plan = result["plan"].as_str().unwrap().to_owned();
    assert!(
        other
            .edit_recording_slate(0, "shore".into(), edit.clone(), plan.clone())
            .is_err()
    );
    assert!(
        file.edit_recording_slate(0, "other".into(), edit.clone(), plan.clone())
            .is_err()
    );
    let changed = file
        .edit_recording_slate(0, "shore".into(), edit.clone(), plan.clone())
        .unwrap();
    assert_eq!(changed.revision, 1);
    assert_eq!(changed.document.recording("other").unwrap(), &b);
    assert_eq!(
        serde_json::to_value(changed.document.episode_draft()).unwrap(),
        draft
    );
    assert!(
        file.edit_recording_slate(0, "shore".into(), edit, plan)
            .is_err()
    );
    let result = file
        .read_recording_slates(Some(1), None, Some("CAFE\u{301}"))
        .unwrap();
    assert_eq!(result["sources"].as_array().unwrap().len(), 1);
    assert_eq!(result["sources"][0]["id"], "shore");
    assert!(result["sources"][0].get("path").is_none());
    assert!(result["sources"][0].get("sha256").is_none());
    assert_eq!(
        file.read()
            .unwrap()
            .document
            .recording("shore")
            .unwrap()
            .slate
            .scene,
        "Café quay"
    );
    let malformed: slate::Patch = serde_json::from_value(json!({"take":"1\n2"})).unwrap();
    assert!(
        file.preview_recording_slate(1, "shore", &malformed)
            .is_err()
    );
    assert!(serde_json::from_value::<slate::Patch>(json!({"path":"take.mov"})).is_err());
    assert!(serde_json::from_value::<slate::Patch>(json!({"scene":null})).is_err());
    let clear: slate::Patch = serde_json::from_value(json!({"take":""})).unwrap();
    let clearing = file.preview_recording_slate(1, "shore", &clear).unwrap();
    assert!(clearing["after"].get("take").is_none());
    assert_eq!(clearing["after"]["scene"], "Café quay");
    file.edit_recording_slate(
        1,
        "shore".into(),
        clear,
        clearing["plan"].as_str().unwrap().to_owned(),
    )
    .unwrap();
    let undone = file.update(Some(2), ProjectEdit::Undo).unwrap();
    assert_eq!(
        undone.document.recording("shore").unwrap().slate.take,
        "02B"
    );
    file.update(Some(3), ProjectEdit::Undo).unwrap();
    assert!(
        file.read()
            .unwrap()
            .document
            .recording("shore")
            .unwrap()
            .slate
            .is_empty()
    );
    file.update(Some(4), ProjectEdit::Redo).unwrap();
    assert_eq!(
        file.read()
            .unwrap()
            .document
            .recording("shore")
            .unwrap()
            .slate
            .take,
        "02B"
    );
}

#[test]
fn transcript_review_preserves_stable_speaker_identity_timing_and_history() {
    use super::transcript::Transcript;

    let scratch = Directory::new();
    let project = ProjectFile::new(scratch.0.join("review.json"));
    let source = fixture_source(b"original source");
    let original = json!({
        "format":1,"source_sha256":source.sha256,"duration_us":source.duration_us,"audio_stream":1,
        "segments":[
            {"id":2,"start_us":10000,"end_us":42000,"speaker":"Guide","text":"Café light","words":[
                {"id":10,"start_us":10100,"end_us":24011,"text":"Café"},
                {"id":11,"start_us":25001,"end_us":41009,"text":"light"}]},
            {"id":3,"start_us":42100,"end_us":89900,"speaker":"Observer","text":"Café lighting","words":[
                {"id":12,"start_us":42100,"end_us":59111,"text":"Café"},
                {"id":13,"start_us":60500,"end_us":88900,"text":"lighting"}]},
            {"id":4,"start_us":101022,"end_us":150009,"text":"Café log"}
        ]
    });
    let transcript = Transcript::import(&source, &serde_json::to_vec(&original).unwrap()).unwrap();
    let initial = project.create(Document::new(32, 32).unwrap()).unwrap();
    let attached = project
        .update(
            Some(initial.revision),
            ProjectEdit::Recording(RecordingEdit::Attach(PreparedRecording::known(
                source.clone(),
            ))),
        )
        .unwrap();
    let initial = project
        .update(
            Some(attached.revision),
            ProjectEdit::Recording(RecordingEdit::SetTranscript {
                id: source.id.clone(),
                transcript: transcript.clone(),
                replace: false,
            }),
        )
        .unwrap();
    let before = initial.document.recording(&source.id).unwrap();
    let result = serde_json::to_value(before.search_transcript("CAFÉ", 0, 2).unwrap()).unwrap();
    assert_eq!(result["total"], 3);
    assert_eq!(result["next_offset"], 2);
    assert_eq!(result["matches"][0]["start_us"], 10100);
    assert_eq!(result["matches"][0]["end_us"], 24011);
    assert_eq!(result["matches"][1]["first_word"], 12);
    let fallback = serde_json::to_value(before.search_transcript("CAFÉ", 2, 2).unwrap()).unwrap();
    assert_eq!(fallback["matches"][0]["start_us"], 101022);
    assert_eq!(
        fallback["matches"][0]["first_word"],
        serde_json::Value::Null
    );
    let phrase =
        serde_json::to_value(before.search_transcript("café light", 0, 5).unwrap()).unwrap();
    assert_eq!(phrase["total"], 2);
    assert_eq!(phrase["matches"][1]["end_us"], 88900);
    assert_eq!(phrase["matches"][1]["last_word"], 13);
    assert!(before.search_transcript(" ", 0, 1).is_err());
    assert!(before.search_transcript("light", 0, 51).is_err());
    assert!(before.preview_speaker_name("Guide", Some(" bad ")).is_err());
    assert!(
        before
            .preview_speaker_name("Unknown", Some("Editor"))
            .is_err()
    );
    let review = before
        .preview_speaker_name("Guide", Some("Observer"))
        .unwrap();
    assert_eq!((review.segments, review.words), (1, 2));
    let rename = || {
        ProjectEdit::Recording(RecordingEdit::SetTranscriptSpeaker {
            id: source.id.clone(),
            speaker: "Guide".into(),
            name: Some("Observer".into()),
        })
    };
    assert!(project.update(None, rename()).is_err());
    let saved = project.update(Some(initial.revision), rename()).unwrap();
    assert!(matches!(
        project.update(Some(initial.revision), rename()),
        Err(ProjectError::Conflict { .. })
    ));
    let reopened = project.read().unwrap();
    let recording = reopened.document.recording(&source.id).unwrap();
    assert_eq!(recording.transcript.as_ref(), before.transcript.as_ref());
    assert_eq!(recording.sha256, before.sha256);
    assert_eq!(
        serde_json::to_value(recording.transcript.as_ref().unwrap()).unwrap(),
        original
    );
    let people = recording.transcript_speakers().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!(people[0].speaker, "Guide");
    assert_eq!(people[0].display_name, people[1].display_name);
    let undone = project
        .update(Some(saved.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(undone.document.recording(&source.id).unwrap(), before);
    let redone = project
        .update(Some(undone.revision), ProjectEdit::Redo)
        .unwrap();
    assert_eq!(redone.document.recording(&source.id).unwrap(), recording);
    let seeded = project
        .update(
            Some(redone.revision),
            ProjectEdit::Recording(RecordingEdit::SetTranscript {
                id: source.id.clone(),
                transcript,
                replace: true,
            }),
        )
        .unwrap();
    assert_eq!(seeded.document.recording(&source.id).unwrap(), before);
}
