use serde_json::json;

use crate::{AnimationOptions, Document, Mp4Options, WavDepth, audio::recording_pcm16_wav};

use super::CodecTools;

#[test]
fn compressed_exports_keep_fractional_cut_and_audible_sample_boundaries() {
    if crate::test_ffmpeg::ffmpeg().is_none() {
        return;
    }
    let tools = CodecTools::discover().unwrap();
    let mut document = Document::new(96, 64).unwrap();
    document.edit(&[
        json!({"op":"set_timeline","fps":30_000.0/1_001.0,"frames":12}),
        json!({"op":"create","kind":"rectangle","id":"green","x":5,"y":5,"width":12,"height":12,"fill":"#29bd80"}),
        json!({"op":"set_key","id":"green","frame":10,"x":67}),
    ]).unwrap();
    let mut pcm = vec![0u8; 24_000 * 4];
    let impulse = 6000usize;
    pcm[impulse * 4..impulse * 4 + 2].copy_from_slice(&25_000i16.to_le_bytes());
    let wav = recording_pcm16_wav(48_000, 2, 24_000, &pcm).unwrap();
    document
        .apply_wav(crate::audio::WavPlacement::new(&wav, "impulse", 0).unwrap())
        .unwrap();
    let options = AnimationOptions {
        from: Some(3),
        to: Some(7),
        ..AnimationOptions::default()
    };
    let (mp4, summary) = tools
        .render_mp4(
            &document,
            options,
            Mp4Options {
                quality: 95,
                include_audio: true,
                captions: None,
            },
            || false,
        )
        .unwrap();
    assert_eq!((summary.from, summary.to, summary.frames), (3, 7, 5));
    let reopened = tools.read_movie(&mp4, "take", true).unwrap();
    assert_eq!(
        reopened.report["fps"],
        json!({"numerator":30000,"denominator":1001})
    );
    assert_eq!(reopened.report["color"]["primaries"], "bt709");
    assert_eq!(reopened.report["color"]["transfer"], "bt709");
    let range = document
        .video_audio_range(options.from, options.to)
        .unwrap();
    assert_eq!(range.end - range.start, 8008);
    let state = reopened.document.inspect();
    assert_eq!(state["audio"]["clips"][0]["linked_layer"], "take");
    assert_eq!(state["audio"]["clips"][0]["length"], 8008);
    let decoded = reopened
        .document
        .bounce_wav_with_depth(None, None, WavDepth::Pcm16)
        .unwrap();
    assert!(peak_index(&decoded).abs_diff(impulse - range.start as usize) <= 1);

    let aac = tools
        .render_aac(&document, Some(4107), Some(13018), || false)
        .unwrap();
    let decoded = tools.read_aac(&aac).unwrap();
    assert_eq!(decoded.report["sample_frames"], 8911);
    assert!(peak_index(&decoded.wav).abs_diff(impulse - 4107) <= 1);
}

fn peak_index(wav: &[u8]) -> usize {
    wav[44..]
        .chunks_exact(4)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
        .enumerate()
        .max_by_key(|&(_, peak)| peak)
        .unwrap()
        .0
}
