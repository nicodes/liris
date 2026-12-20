//! Explicit, read-only local Whisper timing review.
use std::time::Duration;

use serde_json::{Value, json};

use super::{
    MAX_EDGE_OVERHANG_US, MAX_SAFE_TIME, MAX_TRANSCRIPT_INPUT, bounded, hash, io_error,
    regular_absolute, verified_inputs,
};
use crate::{
    CodecTools,
    audio::speech_wav_frames,
    codecs::process::Scratch,
    recordings::{
        RecordingRoot, RecordingSource,
        transcript::{Transcript, cpp_words_with_onsets, whisper_output},
    },
};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, process::Command};

/// Maximum verified audio duration for one read-only alignment request.
pub const ALIGNMENT_MAX_WINDOW_US: u64 = 30_000_000;
/// Whisper DTW presets whose reported model family and language mode can be checked.
pub const ALIGNMENT_PRESETS: &[&str] = &[
    "tiny",
    "tiny.en",
    "base",
    "base.en",
    "small",
    "small.en",
    "medium",
    "medium.en",
];
const SAMPLE_RATE: u64 = 16_000;
const TICK_US: u64 = 10_000;
const MAX_REVIEW_BYTES: usize = 8 * 1024 * 1024;
const TOOL_TIMEOUT: Duration = Duration::from_secs(120);

/// Options for one local preview. No transcript or checkpoint is written.
pub struct LocalAlignmentPreview {
    pub executable: PathBuf,
    pub model: PathBuf,
    pub dtw_preset: String,
    pub start_us: u64,
    pub end_us: u64,
}

/// Returns recognizer-provided ranges and independently marked DTW start estimates.
pub fn preview_alignment(
    root: &RecordingRoot,
    source: &RecordingSource,
    options: &LocalAlignmentPreview,
) -> Result<Value, String> {
    let length = options
        .end_us
        .checked_sub(options.start_us)
        .filter(|length| (1..=ALIGNMENT_MAX_WINDOW_US).contains(length))
        .filter(|_| options.end_us <= source.duration_us && source.duration_us <= MAX_SAFE_TIME)
        .ok_or("Choose an explicit audio range up to 30 seconds with an exclusive end")?;
    if !ALIGNMENT_PRESETS.contains(&options.dtw_preset.as_str()) {
        return Err("Choose a supported Whisper DTW preset that matches the supplied model".into());
    }
    let stream = source
        .audio
        .as_ref()
        .ok_or("Recording has no audio stream")?
        .stream_index;
    let executable = regular_absolute(&options.executable)?;
    let model = regular_absolute(&options.model)?;
    let executable_meta = fs::metadata(&executable).map_err(io_error)?;
    let model_meta = fs::metadata(&model).map_err(io_error)?;
    if executable_meta.len() > 256 * 1024 * 1024 || model_meta.len() > 4 * 1024 * 1024 * 1024 {
        return Err("Speech executable or model exceeds the alignment preview size limit".into());
    }
    let executable_sha256 = hash(&executable)?;
    let model_sha256 = hash(&model)?;
    let file = root.open_verified(source)?;
    let source_meta = file.metadata().map_err(io_error)?;
    let scratch = Scratch::with_timeout(TOOL_TIMEOUT)?;
    let wav = CodecTools::discover()?.transcription_wav(
        &scratch,
        &file,
        stream,
        options.start_us,
        length,
    )?;
    let bytes = fs::read(&wav).map_err(io_error)?;
    let frames = u64::from(speech_wav_frames(&bytes)?);
    if frames > length.saturating_mul(SAMPLE_RATE).div_ceil(1_000_000) {
        return Err("Decoded speech audio does not match the bounded preview range".into());
    }
    let audio_duration = (frames * 1_000_000 / SAMPLE_RATE).min(length);
    let wav_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let prefix = scratch.path("alignment");
    let output = prefix.with_extension("json");
    let mut command = Command::new(&executable);
    command
        .args(["-t", "1", "-l", "auto", "-ojf", "-dtw"])
        .arg(&options.dtw_preset)
        .args(["-nfa", "-ng", "-m"])
        .arg(&model)
        .arg("-f")
        .arg(wav)
        .arg("-of")
        .arg(prefix);
    scratch.run(
        &mut command,
        None,
        Some((&output, MAX_TRANSCRIPT_INPUT as u64)),
        &mut || false,
    )?;
    let raw = serde_json::from_slice(&bounded(&output)?)
        .map_err(|error| format!("Invalid speech engine JSON: {error}"))?;
    let mut report = timing_report(
        &raw,
        source,
        &options.dtw_preset,
        options.start_us,
        audio_duration,
    )?;
    verified_inputs(
        &file,
        &source_meta,
        &executable,
        &executable_meta,
        &model,
        &model_meta,
    )?;
    let current = root.open_movie(&source.path).map_err(io_error)?;
    if !crate::recordings::root::same_file(&source_meta, &current.metadata().map_err(io_error)?) {
        return Err("Linked recording changed during alignment preview".into());
    }
    report["source"] = json!({
        "recording":source.id, "sha256":source.sha256, "audio_stream":stream, "time_base":source.time_base,
    });
    report["audio_window"] = json!({
        "start_us":options.start_us, "requested_end_us":options.end_us,
        "decoded_end_us":options.start_us+audio_duration, "sample_rate":SAMPLE_RATE,
        "sample_frames":frames, "wav_sha256":wav_sha256,
    });
    report["engine"] = json!({
        "mode":"whisper_cpp_dtw", "preset":options.dtw_preset, "execution":"cpu",
        "flash_attention":false, "executable_sha256":executable_sha256, "model_sha256":model_sha256,
    });
    if serde_json::to_vec(&report)
        .map_err(|error| error.to_string())?
        .len()
        > MAX_REVIEW_BYTES
    {
        return Err(
            "Alignment review exceeds its output limit. Choose a shorter audio window.".into(),
        );
    }
    Ok(report)
}

#[derive(Default)]
struct Diagnostics {
    estimated: usize,
    missing: usize,
    invalid: usize,
    outside: usize,
    collapsed: usize,
    decreasing: usize,
    outside_reported_segment: usize,
    reported_outside_audio: usize,
    previous_accepted: Option<u64>,
    previous_word: Option<u64>,
}

impl Diagnostics {
    fn estimate(&mut self, input: Option<&Value>, duration: u64) -> (Option<u64>, &'static str) {
        let point = match input.filter(|value| !value.is_null()).map(Value::as_i64) {
            None | Some(Some(-1)) => {
                self.missing += 1;
                (None, "missing")
            }
            Some(Some(tick)) if tick >= 0 => {
                let us = (tick as u64).checked_mul(TICK_US);
                match us.filter(|&us| us < duration) {
                    None => {
                        self.outside += 1;
                        (None, "outside_audio")
                    }
                    Some(us) if self.previous_accepted.is_some_and(|old| us < old) => {
                        self.decreasing += 1;
                        (None, "nonmonotonic")
                    }
                    Some(us) => {
                        self.previous_accepted = Some(us);
                        self.estimated += 1;
                        if self.previous_word == Some(us) {
                            self.collapsed += 1;
                            (Some(us), "collapsed")
                        } else {
                            (Some(us), "estimated")
                        }
                    }
                }
            }
            Some(_) => {
                self.invalid += 1;
                (None, "invalid")
            }
        };
        self.previous_word = point.0;
        point
    }
}

fn timing_report(
    raw: &Value,
    source: &RecordingSource,
    preset: &str,
    start: u64,
    duration: u64,
) -> Result<Value, String> {
    let (family, multilingual) = preset
        .strip_suffix(".en")
        .map_or((preset, true), |family| (family, false));
    let model_type = raw["model"]["type"]
        .as_str()
        .ok_or("Speech tool did not report the model family")?;
    let model_multilingual = raw["model"]["multilingual"]
        .as_bool()
        .ok_or("Speech tool did not report whether the model is English-only or multilingual")?;
    if (family, multilingual) != (model_type, model_multilingual) {
        return Err(
            "The reported Whisper model family or language mode does not match the DTW preset"
                .into(),
        );
    }
    let rows = raw["transcription"]
        .as_array()
        .ok_or("Alignment preview requires Whisper.cpp full JSON output")?;
    let vocabulary = raw["model"]["vocab"].as_u64();
    let (language, segments) = whisper_output(raw, true)?;
    let mut validation = Transcript::segment_data(source, language.clone(), segments.clone())?;
    validation.duration_us = duration + MAX_EDGE_OVERHANG_US;
    Transcript::validated_json(&validation)?;
    let mut diagnostics = Diagnostics::default();
    let mut observations = Vec::new();
    let decoded_rows = rows.iter().filter(|row| {
        row["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
    });
    for (raw_segment, segment) in decoded_rows.zip(segments) {
        let mut points = Vec::new();
        let words = cpp_words_with_onsets(
            raw_segment,
            &segment.text,
            vocabulary,
            Some((segment.start_us, segment.end_us)),
            |point| points.push(diagnostics.estimate(point, duration)),
        )?;
        let words = words.into_iter().zip(points).map(|(word, (point, status))| {
            let outside = point.is_some_and(|time| time < segment.start_us || time >= segment.end_us);
            diagnostics.outside_reported_segment += usize::from(outside);
            let reported_outside = word.start_us >= duration || word.end_us > duration;
            diagnostics.reported_outside_audio += usize::from(reported_outside);
            json!({
                "text":word.text,"confidence":word.confidence,"reported_start_us":start+word.start_us,
                "reported_end_us":start+word.end_us,"reported_outside_audio":reported_outside,
                "aligned_start_us":point.map(|time| start+time),"alignment_status":status,
                "alignment_outside_reported_segment":outside,
            })
        }).collect::<Vec<_>>();
        observations.push(json!({
            "text":segment.text,"reported_start_us":start+segment.start_us,
            "reported_end_us":start+segment.end_us, "words":words,
        }));
    }
    let status = if diagnostics.estimated > 0 {
        "estimates_present"
    } else if observations.is_empty() {
        "no_reported_speech"
    } else {
        "no_usable_estimates"
    };
    Ok(json!({
        "status":status, "detected_language":language,
        "model":{"family":model_type,"multilingual":model_multilingual,"vocabulary":vocabulary},
        "timing_unit":"microseconds from the verified recording origin",
        "comparison":"Reported ranges and aligned starts come from the same DTW decode. Text may differ from an ordinary decode.",
        "aligned_times":"Start estimates only. Equal adjacent estimates are retained and marked. No aligned durations are inferred.",
        "diagnostics":{
            "estimated_words":diagnostics.estimated,"missing_words":diagnostics.missing,
            "invalid_words":diagnostics.invalid,"outside_audio_words":diagnostics.outside,
            "nonmonotonic_words":diagnostics.decreasing,"collapsed_words":diagnostics.collapsed,
            "aligned_outside_reported_segment_words":diagnostics.outside_reported_segment,
            "reported_outside_audio_words":diagnostics.reported_outside_audio,
        },
        "segments":observations,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recordings::transcript::local::tests::source;

    #[test]
    fn reports_same_decode_offsets_beside_bounded_whisper_points() {
        let result = json!({"model":{"type":"tiny","multilingual":false,"vocab":51864},
            "result":{"language":"en"},"transcription":[{
                "text":"An enamel piece keeps its color.",
                "offsets":{"from":500,"to":1850},
                "tokens":[
                    {"text":" An","offsets":{"from":510,"to":620},"t_dtw":40},
                    {"text":" enam","offsets":{"from":630,"to":660},"t_dtw":40},
                    {"text":"el","offsets":{"from":660,"to":800},"t_dtw":49},
                    {"text":" piece","offsets":{"from":810,"to":920},"t_dtw":-1},
                    {"text":" keeps","offsets":{"from":930,"to":1090},"t_dtw":39},
                    {"text":" its","offsets":{"from":1100,"to":1260},"t_dtw":200},
                    {"text":" color.","offsets":{"from":1270,"to":1710},"t_dtw":"170"},
                    {"text":"[_TT_185]","id":50548,"offsets":{"from":1850,"to":1850},"t_dtw":185}
                ]
            }]
        });
        let report =
            timing_report(&result, &source(6_000_000), "tiny.en", 4_000_000, 2_000_000).unwrap();
        assert_eq!(report["status"], "estimates_present");
        assert_eq!(
            report["diagnostics"],
            json!({"estimated_words":2,"collapsed_words":1,"missing_words":1,"invalid_words":1,
                "outside_audio_words":1,"nonmonotonic_words":1,"aligned_outside_reported_segment_words":2,
                "reported_outside_audio_words":0})
        );
        let words = report["segments"][0]["words"].as_array().unwrap();
        assert_eq!(words.len(), 6);
        assert_eq!(words[0]["reported_start_us"], 4_510_000);
        assert_eq!(words[0]["aligned_start_us"], 4_400_000);
        assert!(words[0].get("aligned_end_us").is_none());
        assert_eq!(words[1]["text"], "enamel");
        assert_eq!(words[1]["alignment_status"], "collapsed");
        assert_eq!(words[1]["aligned_start_us"], 4_400_000);
        assert_eq!(words[3]["alignment_status"], "nonmonotonic");
        assert!(words[4]["aligned_start_us"].is_null());
        assert_eq!(words[5]["text"], "color.");
    }

    #[test]
    fn verifies_model_metadata_and_reports_absent_estimates_without_inventing_timing() {
        let raw = json!({"model":{"type":"base","multilingual":true},
            "transcription":[{"text":"Left edge","offsets":{"from":50,"to":300},
                "tokens":[{"text":" Left","offsets":{"from":80,"to":110}},
                          {"text":" edge","offsets":{"from":120,"to":300},"t_dtw":null}]}]});
        let input = source(1_000_000);
        let result = timing_report(&raw, &input, "base", 0, 1_000_000).unwrap();
        assert_eq!(result["status"], "no_usable_estimates");
        assert_eq!(result["diagnostics"]["missing_words"], 2);
        assert_eq!(result["segments"][0]["words"][1]["reported_end_us"], 300000);
        assert!(timing_report(&raw, &input, "base.en", 0, 1_000_000).is_err());
        assert!(timing_report(&raw, &input, "tiny", 0, 1_000_000).is_err());
        assert!(timing_report(&json!({}), &input, "base", 0, 1_000_000).is_err());
    }

    #[test]
    fn estimates_stop_at_actual_decoded_audio_end() {
        let raw = json!({"model":{"type":"tiny","multilingual":false},
            "transcription":[{"text":"Short tail","offsets":{"from":0,"to":925},
                "tokens":[{"text":" Short","offsets":{"from":0,"to":200},"t_dtw":0},
                          {"text":" tail","offsets":{"from":200,"to":925},"t_dtw":90}]}]});
        let input = source(1_000_000);
        let report = timing_report(&raw, &input, "tiny.en", 0, 900_000).unwrap();
        assert_eq!(report["segments"][0]["words"][0]["aligned_start_us"], 0);
        assert!(report["segments"][0]["words"][1]["aligned_start_us"].is_null());
        assert_eq!(report["diagnostics"]["reported_outside_audio_words"], 1);
        assert_eq!(report["diagnostics"]["outside_audio_words"], 1);
    }

    #[test]
    fn validates_16khz_recognizer_wav_without_extending_project_audio_import() {
        let bytes = crate::audio::recording_pcm16_wav(16000, 1, 160, &[0; 320]).unwrap();
        assert_eq!(speech_wav_frames(&bytes).unwrap(), 160);
        assert!(crate::audio::audition_sample(&bytes).is_err());
        let stereo = crate::audio::recording_pcm16_wav(16000, 2, 80, &[0; 320]).unwrap();
        assert!(speech_wav_frames(&stereo).is_err());
    }
}
