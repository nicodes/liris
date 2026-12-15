use serde_json::json;

use super::*;
use crate::{Document, ProjectEdit, ProjectError, ProjectFile};

fn samples(depth: WavDepth, frames: usize, channels: usize) -> Vec<i32> {
    let peak = if depth == WavDepth::Pcm16 {
        32768
    } else {
        8388608
    };
    let edges = [0, 1, -1, peak - 1, -peak];
    (0..frames * channels)
        .map(|i| {
            if i < edges.len() {
                edges[i]
            } else {
                ((i as i32).wrapping_mul(20753) % (peak * 2)) - peak
            }
        })
        .collect()
}

fn fixture(rate: u32, channels: u32, depth: WavDepth, count: usize) -> (Vec<u8>, Wave) {
    let bits = if depth == WavDepth::Pcm16 { 16 } else { 24 };
    let pcm = samples(depth, count, channels as usize);
    let mut encoder = Encoder::new(rate, channels, bits).unwrap();
    encoder.push_interleaved(&pcm).unwrap();
    let stream = encoder.finish();
    let data: Vec<_> = pcm
        .into_iter()
        .flat_map(|sample| sample.to_le_bytes()[..depth.sample_bytes()].to_vec())
        .collect();
    let source = Wave::from_samples(
        Format {
            sample_rate: rate,
            channels: channels as u16,
            frames: count as u32,
            depth,
        },
        &data,
        true,
    )
    .unwrap();
    (stream, source)
}

#[test]
fn import_preserves_integer_pcm_in_mono_stereo_and_partial_blocks() {
    for channels in [1, 2] {
        for depth in [WavDepth::Pcm16, WavDepth::Pcm24] {
            for count in [1, 17, 4095, 4096, 4097, 8237] {
                let rate = if count % 2 == 0 { 48000 } else { 44100 };
                let (stream, wave) = fixture(rate, channels, depth, count);
                let normalized = normalize(&stream).unwrap();
                assert_eq!(normalized.bytes, wave.bytes, "{channels} {depth:?} {count}");
                let detected = Document::from_audio(&stream, "source").unwrap();
                assert_eq!(
                    detected.inspect(),
                    Document::from_wav(&wave.bytes, "source").unwrap().inspect()
                );
            }
        }
    }
}

#[test]
fn detects_bad_metadata_crc_declared_length_truncation_and_md5() {
    let (source, wave) = fixture(44100, 2, WavDepth::Pcm24, 4097);
    let check = |change: &dyn Fn(&mut Vec<u8>), expected| {
        let mut corrupted = source.clone();
        change(&mut corrupted);
        let error = normalize(&corrupted).unwrap_err();
        assert!(error.contains(expected), "{error}");
    };
    check(&|bytes| bytes[0] = 0, "native fLaC");
    check(&|bytes| bytes[7] = 35, "34-byte STREAMINFO");
    check(
        &|bytes| bytes[8..10].copy_from_slice(&15_u16.to_be_bytes()),
        "STREAMINFO block",
    );
    check(&|bytes| bytes[26] ^= 1, "MD5");
    check(
        &|bytes| {
            let index = bytes.len() - 1;
            bytes[index] ^= 1;
        },
        "CRC",
    );
    check(
        &|bytes| {
            bytes.pop();
        },
        "truncated",
    );
    check(
        &|bytes| {
            bytes.push(0);
        },
        "before the final frame",
    );
    check(&|bytes| bytes[25] += 1, "frame count");
    check(&|bytes| bytes[21] |= 0x0f, "16 MiB WAV asset");
    let (info, frames) = framing::stream(&source).unwrap();
    let (_, second) = FrameDecoder::new(info)
        .unwrap()
        .decode_frame_interleaved::<i32>(frames, &mut Vec::new())
        .unwrap();
    let index = source.len() - frames.len() + second;
    check(&|bytes| bytes[index + 4] = 0, "out of order");
    check(
        &|bytes| bytes[index + 2] = (bytes[index + 2] & 0xf0) | 10,
        "sample rate",
    );
    check(
        &|bytes| bytes[index + 3] = (bytes[index + 3] & 0xf1) | (4 << 1),
        "bit depth",
    );

    let mut unspecified = source;
    unspecified[21] &= 0xf0;
    unspecified[22..26].fill(0);
    unspecified[26..42].fill(0);
    assert_eq!(normalize(&unspecified).unwrap().bytes, wave.bytes);
    assert!(Document::from_flac(&wave.bytes, "wrong").is_err());
    assert!(
        normalize(&fixture(96000, 1, WavDepth::Pcm16, 17).0)
            .unwrap_err()
            .contains("sample rate")
    );
    assert!(
        normalize(&fixture(44100, 3, WavDepth::Pcm16, 17).0)
            .unwrap_err()
            .contains("mono or stereo")
    );
    let mut encoder = Encoder::new(44100, 1, 32).unwrap();
    encoder.push_interleaved(&[0]).unwrap();
    assert!(
        normalize(&encoder.finish())
            .unwrap_err()
            .contains("16-bit or 24-bit")
    );
}

#[test]
fn streamed_mix_matches_wav_and_honors_bounds_at_both_depths() {
    let (_, wave) = fixture(48000, 2, WavDepth::Pcm24, 8201);
    let mut doc = Document::from_wav(&wave.bytes, "mix").unwrap();
    doc.edit(&[
        json!({"op":"set_clip","id":"mix","gain_db":3}),
        json!({"op":"fade_clip","id":"mix","side":"in","length":2800,"shape":"linear"}),
    ])
    .unwrap();
    for depth in [WavDepth::Pcm16, WavDepth::Pcm24] {
        let (start, end) = (Some(19), Some(9201));
        let output = doc.bounce_flac_with_depth(start, end, depth).unwrap();
        assert_eq!(
            doc.bounce_flac_with_depth(start, end, depth).unwrap(),
            output
        );
        assert_eq!(
            normalize(&output).unwrap().bytes.as_slice(),
            doc.bounce_wav_with_depth(start, end, depth).unwrap()
        );
        let limit = doc
            .bounce_flac_with_depth(None, Some(depth.max_flac_frames() + 1), depth)
            .unwrap_err();
        let expected = if depth == WavDepth::Pcm16 {
            "sample frames"
        } else {
            "frame output limit"
        };
        assert!(limit.contains(expected), "{limit}");
    }
    assert!(
        doc.bounce_flac_with_depth(None, None, WavDepth::Float32)
            .unwrap_err()
            .contains("only PCM16 or PCM24")
    );
}

#[test]
fn flac_place_reuses_wav_pool_and_is_atomic_across_history() {
    let (source, wave) = fixture(44100, 2, WavDepth::Pcm24, 4097);
    let path = std::env::temp_dir().join(format!("liris-test-flac-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let project = ProjectFile::new(path.join("project.json"));
    let original = project
        .create(Document::from_wav(&wave.bytes, "wav").unwrap())
        .unwrap();
    let edited = project
        .update(
            Some(0),
            ProjectEdit::place_flac(&source, "flac", 200).unwrap(),
        )
        .unwrap();
    let state = edited.document.inspect();
    assert_eq!(
        state["audio"]["clips"][0]["asset"],
        state["audio"]["clips"][1]["asset"]
    );
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path.join("project.json")).unwrap()).unwrap();
    assert_eq!(raw["audio_assets"].as_array().unwrap().len(), 1);
    assert_eq!(
        project
            .update(Some(1), ProjectEdit::Undo)
            .unwrap()
            .document
            .inspect(),
        original.document.inspect()
    );
    assert_eq!(
        project
            .update(Some(2), ProjectEdit::Redo)
            .unwrap()
            .document
            .inspect(),
        state
    );
    let export = path.join("mix.flac");
    let bytes = edited
        .write_flac_bounce_with_depth(&export, None, None, WavDepth::Pcm24)
        .unwrap();
    assert_eq!(std::fs::read(&export).unwrap().len(), bytes);
    assert!(matches!(
        edited.write_flac_bounce_with_depth(&export, None, None, WavDepth::Pcm16),
        Err(ProjectError::AlreadyExists(_))
    ));
    assert_eq!(project.read().unwrap().revision, 3);
    std::fs::remove_dir_all(path).unwrap();
}
