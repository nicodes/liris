use serde_json::{Value, json};

use super::*;
use crate::{Document, EditBatch, ProjectEdit, ProjectError, ProjectFile};

fn wave(depth: WavDepth) -> Vec<u8> {
    let mut result = wav::header(Format {
        sample_rate: 48000,
        channels: 2,
        frames: 24,
        depth,
    });
    for index in 0..48 {
        depth
            .encode(f64::from(index) / 128.0 - 0.2, &mut result, "test")
            .unwrap();
    }
    result
}

fn chunk(clock: u64, version: u16, description: &str) -> Vec<u8> {
    let mut body = vec![0; BODY_BYTES];
    body[..description.len()].copy_from_slice(description.as_bytes());
    body[256..263].copy_from_slice(b"Liris  ");
    body[288..296].copy_from_slice(b"source42");
    body[320..330].copy_from_slice(b"2026-08-23");
    body[330..338].copy_from_slice(b"04:05:06");
    body[338..346].copy_from_slice(&clock.to_le_bytes());
    body[346..348].copy_from_slice(&version.to_le_bytes());
    body[348..].fill(0xff);
    body
}

fn attach(wave: &mut Vec<u8>, body: &[u8], after_data: bool) {
    let mut encoded = b"bext".to_vec();
    encoded.extend((body.len() as u32).to_le_bytes());
    encoded.extend(body);
    if !body.len().is_multiple_of(2) {
        encoded.push(0);
    }
    let at = if after_data { wave.len() } else { 12 };
    wave.splice(at..at, encoded);
    let size = (wave.len() - 8) as u32;
    wave[4..8].copy_from_slice(&size.to_le_bytes());
}

fn metadata(wave: &[u8]) -> Value {
    let (_, bwf) = wav::Wave::normalize_with_bwf(wave).unwrap();
    serde_json::to_value(bwf.unwrap()).unwrap()
}

#[test]
fn parses_common_fields_on_all_versions_and_preserves_only_canonical_pcm() {
    let plain = wave(WavDepth::Pcm24);
    for (version, after, description) in [
        (0, false, "  Voice  "),
        (1, false, "  Voix d’été  "),
        (2, true, "  Long tail  "),
    ] {
        let clock = u64::MAX - u64::from(version);
        let mut input = plain.clone();
        let mut bext = chunk(clock, version, description);
        bext.extend_from_slice(b"A=PCM,F=48000\r\n");
        attach(&mut input, &bext, after);
        let doc = Document::from_audio(&input, "voice").unwrap();
        let inspect = doc.inspect();
        assert_eq!(inspect["audio"]["clips"][0]["start"], 0);
        assert_eq!(
            inspect["audio"]["clips"][0]["bwf"],
            json!({
                "description":description.trim_end_matches(' '),
                "originator":"Liris",
                "originator_reference":"source42",
                "origination_date":"2026-08-23",
                "origination_time":"04:05:06",
                "time_reference":clock.to_string(),
            })
        );
        let asset = inspect["audio"]["clips"][0]["asset"].as_str().unwrap();
        assert_eq!(doc.asset_wav(asset).unwrap(), plain);
        assert!(wav::Wave::from_normalized(input).is_err());
    }
    let mut input = plain;
    let body = chunk(1, 2, &"é".repeat(128));
    attach(&mut input, &body, false);
    assert_eq!(metadata(&input)["description"], "é".repeat(128));
}

#[test]
fn rejects_malformed_bext_and_noncanonical_saved_fields() {
    let plain = wave(WavDepth::Pcm16);
    let good = chunk(1, 0, "Good");
    for (body, error) in [
        (good[..601].to_vec(), "at least 602"),
        (chunk(1, 3, "Good"), "version 3"),
        (chunk(1, 1, "carriage\rreturn"), "printable UTF-8"),
        (
            {
                let mut bytes = good.clone();
                bytes[2] = 0xff;
                bytes
            },
            "printable UTF-8",
        ),
    ] {
        let mut input = plain.clone();
        attach(&mut input, &body, false);
        assert!(
            Document::from_wav(&input, "voice")
                .unwrap_err()
                .contains(error)
        );
    }
    let mut input = plain;
    let mut after_null = good.clone();
    after_null[5] = 0xff;
    attach(&mut input, &after_null, false);
    assert_eq!(metadata(&input)["description"], "Good");
    let doc = Document::from_wav(&input, "voice").unwrap();
    attach(&mut input, &good, true);
    assert!(
        Document::from_wav(&input, "voice")
            .unwrap_err()
            .contains("more than one bext")
    );

    let base = serde_json::to_value(&doc).unwrap();
    for (field, bad) in [
        ("time_reference", json!(1)),
        ("time_reference", json!("01")),
        ("time_reference", json!("+1")),
        ("time_reference", json!("18446744073709551616")),
        ("description", json!("trailing ")),
        ("description", json!("control\u{0000}")),
        ("originator", json!("a".repeat(33))),
        ("origination_time", json!(null)),
        ("unknown", json!("anything")),
    ] {
        let mut damaged = base.clone();
        damaged["audio"]["clips"][0]["bwf"][field] = bad;
        assert!(
            serde_json::from_value::<Document>(damaged).is_err(),
            "{field}"
        );
    }
}

#[test]
fn bounce_uses_identical_pcm_and_explicit_rebased_metadata() {
    let mut input = wave(WavDepth::Float32);
    let clock = 9007199254740999_u64;
    attach(&mut input, &chunk(clock, 2, "  Field session  "), true);
    let mut doc = Document::from_wav(&input, "voice").unwrap();
    doc.edit(&[
        json!({"op":"trim_clip","id":"voice","start":3,"end":23}),
        json!({"op":"move_clip","id":"voice","start":40}),
        json!({"op":"split_clip","id":"voice","new_id":"tail","at":47}),
        json!({"op":"set_clip","id":"tail","gain_db":-2}),
    ])
    .unwrap();
    for clip in doc.inspect()["audio"]["clips"].as_array().unwrap() {
        assert_eq!(clip["bwf"]["time_reference"], clock.to_string());
    }
    for depth in [WavDepth::Pcm16, WavDepth::Pcm24, WavDepth::Float32] {
        let (start, end) = (Some(51), Some(65));
        let plain = doc.bounce_wav_with_depth(start, end, depth).unwrap();
        let bwf = doc
            .bounce_bwf_with_depth(start, end, depth, Some("tail"))
            .unwrap();
        assert_eq!(bwf.len(), plain.len() + CHUNK_BYTES);
        assert_eq!(wav::Wave::normalize(&bwf).unwrap().bytes.as_ref(), &plain);
        assert_eq!(metadata(&bwf)["time_reference"], (clock + 14).to_string());
        assert_eq!(metadata(&bwf)["description"], "  Field session");
        let offset = depth.header_bytes() - 8;
        assert_eq!(&bwf[offset..offset + 4], b"bext");
        let body = &bwf[offset + 8..offset + 8 + BODY_BYTES];
        assert!(body[346..].iter().all(|&byte| byte == 0));
        assert!(wav::Wave::normalize_with_bwf(&plain).unwrap().1.is_none());

        let bare = doc.bounce_bwf_with_depth(start, end, depth, None).unwrap();
        assert_eq!(
            metadata(&bare),
            json!({
                "description":"","originator":"","originator_reference":"",
                "origination_date":"","origination_time":"","time_reference":"51"
            })
        );
        let ceiling = depth.max_bwf_frames();
        assert!(
            depth.header_bytes() + CHUNK_BYTES + ceiling as usize * 2 * depth.sample_bytes()
                <= crate::AUDIO_EXPORT_MAX_BYTES as usize
        );
        assert!(
            doc.bounce_bwf_with_depth(None, Some(crate::AUDIO_MAX_END + 1), depth, None)
                .unwrap_err()
                .contains("sample frames")
        );
    }
    assert!(
        doc.bounce_bwf_with_depth(None, None, WavDepth::Pcm16, Some("missing"))
            .unwrap_err()
            .contains("unknown")
    );
    assert!(
        Document::from_wav(&wave(WavDepth::Pcm16), "unmarked")
            .unwrap()
            .bounce_bwf_with_depth(None, None, WavDepth::Pcm16, Some("unmarked"))
            .unwrap_err()
            .contains("no Broadcast Wave")
    );
}

#[test]
fn rebasing_rejects_both_unsigned_clock_overflow_directions() {
    for (time_reference, place, bounce) in [(0, 10, 0), (u64::MAX, 0, 1)] {
        let mut bytes = wave(WavDepth::Pcm16);
        attach(&mut bytes, &chunk(time_reference, 0, "Clock"), false);
        let mut doc = Document::from_wav(&bytes, "clip").unwrap();
        doc.edit(&[json!({"op":"move_clip","id":"clip","start":place})])
            .unwrap();
        let error = doc
            .bounce_bwf_with_depth(Some(bounce), None, WavDepth::Pcm16, Some("clip"))
            .unwrap_err();
        assert!(error.contains("unsigned 64-bit range"), "{error}");
    }
}

#[test]
fn clip_specific_metadata_survives_file_history_without_duplicating_assets() {
    let mut first = wave(WavDepth::Pcm16);
    let mut second = first.clone();
    attach(&mut first, &chunk(10, 0, "First"), false);
    attach(&mut second, &chunk(11, 1, "Second"), true);
    let path = std::env::temp_dir().join(format!("liris-test-bwf-history-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let file = ProjectFile::new(path.join("project.json"));
    let old = file
        .create(Document::from_wav(&first, "first").unwrap())
        .unwrap();
    let newer = file
        .update(
            Some(0),
            ProjectEdit::place_wav(&second, "second", 16).unwrap(),
        )
        .unwrap();
    let state = newer.document.inspect();
    assert_eq!(
        state["audio"]["clips"][0]["asset"],
        state["audio"]["clips"][1]["asset"]
    );
    assert_eq!(state["audio"]["clips"][1]["bwf"]["description"], "Second");
    let saved: Value =
        serde_json::from_slice(&std::fs::read(path.join("project.json")).unwrap()).unwrap();
    assert_eq!(saved["audio_assets"].as_array().unwrap().len(), 1);
    let edit = ProjectEdit::Batch(
        EditBatch::try_from(vec![json!({"op":"move_clip","id":"second","start":17})]).unwrap(),
    );
    assert!(matches!(
        file.update(Some(0), edit),
        Err(ProjectError::Conflict { .. })
    ));
    assert_eq!(
        file.update(Some(1), ProjectEdit::Undo)
            .unwrap()
            .document
            .inspect(),
        old.document.inspect()
    );
    let saved = file.update(Some(2), ProjectEdit::Redo).unwrap();
    assert_eq!(saved.document.inspect(), state);
    let output = path.join("bounce.bwf");
    assert!(
        saved
            .write_bwf_bounce_with_depth(&output, None, None, WavDepth::Pcm16, None)
            .is_ok()
    );
    assert!(matches!(
        saved.write_bwf_bounce_with_depth(&output, None, None, WavDepth::Pcm16, None),
        Err(ProjectError::AlreadyExists(_))
    ));
    assert_eq!(file.read().unwrap().revision, 3);
    std::fs::remove_dir_all(path).unwrap();
}
