use std::{
    fs::{self, File},
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::Command,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    MAX_SAFE_TIME, MAX_SEGMENTS, MAX_TRANSCRIPT_BYTES, MAX_TRANSCRIPT_INPUT, MAX_WORDS, Segment,
    Transcript, whisper_output,
};
use crate::{
    CodecTools, ProjectError,
    codecs::process::Scratch,
    recordings::{RecordingRoot, RecordingSource},
};

mod alignment;
pub use alignment::{
    ALIGNMENT_MAX_WINDOW_US, ALIGNMENT_PRESETS, LocalAlignmentPreview, preview_alignment,
};

const CHUNK_US: u64 = 30_000_000;
const MAX_CHUNKS: u64 = 720;
// Whisper may timestamp the decoded padding at the end of a short audio window.
const MAX_EDGE_OVERHANG_US: u64 = 2_000_000;

/// Host-selected paths to a local whisper.cpp executable and its model.
pub struct LocalTranscription {
    pub executable: PathBuf,
    pub model: PathBuf,
    pub cache: PathBuf,
    pub start_us: u64,
    pub end_us: Option<u64>,
}

#[derive(Serialize)]
struct Identity<'a> {
    version: u8,
    source: &'a str,
    bytes: u64,
    duration_us: u64,
    stream: u32,
    clock: crate::recordings::RecordingRational,
    executable: String,
    model: String,
    start_us: u64,
    end_us: u64,
    chunk_us: u64,
}

fn io_error(error: std::io::Error) -> String {
    format!("Local transcription I/O error: {error}")
}

/// Changes made to keep fresh speech timestamps inside their decoded audio windows.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TranscriptionAdjustments {
    /// Segments whose ending time was shortened.
    pub clipped_segments: usize,
    /// Segments omitted because they had no retained timed content.
    pub dropped_segments: usize,
    /// Retained words whose ending time was shortened.
    pub clipped_words: usize,
    /// Words omitted from the result.
    pub dropped_words: usize,
}

impl TranscriptionAdjustments {
    /// Whether any speech engine output was changed at a chunk boundary.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn accumulate(&mut self, chunk: Self) {
        self.clipped_segments += chunk.clipped_segments;
        self.dropped_segments += chunk.dropped_segments;
        self.clipped_words += chunk.clipped_words;
        self.dropped_words += chunk.dropped_words;
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cached {
    key: String,
    start_us: u64,
    end_us: u64,
    language: Option<String>,
    segments: Vec<Segment>,
    #[serde(default, skip_serializing_if = "TranscriptionAdjustments::is_empty")]
    adjustments: TranscriptionAdjustments,
}

fn regular_absolute(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !path.is_file() {
        return Err(
            "The configured speech executable and model must be absolute local file paths".into(),
        );
    }
    fs::canonicalize(path).map_err(io_error)
}

fn hash(path: &Path) -> Result<String, String> {
    let mut input = File::open(path).map_err(io_error)?;
    let metadata = input.metadata().map_err(io_error)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let count = input.read(&mut buffer).map_err(io_error)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    if !crate::recordings::root::same_file(&metadata, &input.metadata().map_err(io_error)?) {
        return Err("Speech tool or model changed while being verified".into());
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn bounded(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    if !metadata.is_file() || metadata.len() > MAX_TRANSCRIPT_INPUT as u64 {
        return Err("Invalid or oversized transcription output or cache file".into());
    }
    let mut raw = Vec::new();
    File::open(path)
        .map_err(io_error)?
        .take(MAX_TRANSCRIPT_INPUT as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(io_error)?;
    if raw.len() > MAX_TRANSCRIPT_INPUT {
        return Err("Transcription cache file exceeds its input limit".into());
    }
    Ok(raw)
}

fn checkpoint(path: &Path, key: &str, start: u64, end: u64) -> Result<Cached, String> {
    let cached: Cached = serde_json::from_slice(&bounded(path)?)
        .map_err(|error| format!("Invalid transcription checkpoint: {error}"))?;
    if cached.key != key || cached.start_us != start || cached.end_us != end {
        return Err("Transcription checkpoint has a mismatched source or audio range".into());
    }
    Ok(cached)
}

/// Generates a portable transcript through a local model. Completed chunks are
/// persisted independently, so interruption does not require decoding them again.
pub fn transcribe(
    root: &RecordingRoot,
    source: &RecordingSource,
    options: &LocalTranscription,
) -> Result<Transcript, String> {
    transcribe_with_report(root, source, options).map(|(transcript, _)| transcript)
}

/// Generates a portable transcript and reports bounded speech-engine edge adjustments.
pub fn transcribe_with_report(
    root: &RecordingRoot,
    source: &RecordingSource,
    options: &LocalTranscription,
) -> Result<(Transcript, TranscriptionAdjustments), String> {
    let end_us = options.end_us.unwrap_or(source.duration_us);
    let stream = source
        .audio
        .as_ref()
        .ok_or("Recording has no audio stream")?
        .stream_index;
    if options.start_us >= end_us
        || end_us > source.duration_us
        || source.duration_us > MAX_SAFE_TIME
        || (end_us - options.start_us).div_ceil(CHUNK_US) > MAX_CHUNKS
    {
        return Err("Choose a recording range up to six hours with an exclusive end".into());
    }
    let executable = regular_absolute(&options.executable)?;
    let model = regular_absolute(&options.model)?;
    if !options.cache.is_absolute() || !options.cache.is_dir() {
        return Err(
            "Choose an existing absolute local directory for transcription resume data".into(),
        );
    }
    let cache = fs::canonicalize(&options.cache).map_err(io_error)?;
    let mut file = root.open_verified(source)?;
    let source_meta = file.metadata().map_err(io_error)?;
    let executable_meta = fs::metadata(&executable).map_err(io_error)?;
    let model_meta = fs::metadata(&model).map_err(io_error)?;
    let identity = Identity {
        version: 2,
        source: &source.sha256,
        bytes: source.byte_length,
        duration_us: source.duration_us,
        stream,
        clock: source.time_base,
        executable: hash(&executable)?,
        model: hash(&model)?,
        start_us: options.start_us,
        end_us,
        chunk_us: CHUNK_US,
    };
    let key = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&identity).map_err(|e| e.to_string())?)
    );
    let mut segments = Vec::new();
    let mut estimated_bytes = 0;
    let mut words = 0;
    let mut language = None;
    let mut mixed_language = false;
    let mut adjustments = TranscriptionAdjustments::default();
    let codecs = CodecTools::discover()?;
    for start in (options.start_us..end_us).step_by(CHUNK_US as usize) {
        let end = end_us.min(start.saturating_add(CHUNK_US));
        let target = cache.join(format!("liris-whisper-{key}-{start}.json"));
        let cached = match fs::symlink_metadata(&target) {
            Ok(_) => checkpoint(&target, &key, start, end)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                file.rewind().map_err(io_error)?;
                let scratch = Scratch::new()?;
                let wav = codecs.transcription_wav(&scratch, &file, stream, start, end - start)?;
                let prefix = scratch.path("speech-result");
                let output = prefix.with_extension("json");
                let mut command = Command::new(&executable);
                command
                    .args(["-t", "1", "-l", "auto", "-ojf", "-m"])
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
                let result = serde_json::from_slice(&bounded(&output)?)
                    .map_err(|error| format!("Invalid speech engine JSON: {error}"))?;
                let (language, mut segments) = whisper_output(&result, true)?;
                let adjustment =
                    normalize_fresh_chunk(source, &language, &mut segments, start, end)?;
                let cached = Cached {
                    key: key.clone(),
                    start_us: start,
                    end_us: end,
                    language,
                    segments,
                    adjustments: adjustment,
                };
                validate_chunk(source, &cached)?;
                verified_inputs(
                    &file,
                    &source_meta,
                    &executable,
                    &executable_meta,
                    &model,
                    &model_meta,
                )?;
                let raw = serde_json::to_vec(&cached).map_err(|error| error.to_string())?;
                match crate::project::store(&target, &raw, false) {
                    Ok(()) => cached,
                    Err(ProjectError::AlreadyExists(_)) => checkpoint(&target, &key, start, end)?,
                    Err(error) => return Err(error.to_string()),
                }
            }
            Err(error) => return Err(io_error(error)),
        };
        estimated_bytes += validate_chunk(source, &cached)?;
        adjustments.accumulate(cached.adjustments);
        words += cached
            .segments
            .iter()
            .map(|segment| segment.words.len())
            .sum::<usize>();
        if let Some(current) = &cached.language {
            mixed_language |= language.as_ref().is_some_and(|prior| prior != current);
            language = Some(current.clone());
        }
        // Each estimated chunk includes its own header. The final result has a single header.
        if segments.len() + cached.segments.len() > MAX_SEGMENTS
            || words > MAX_WORDS
            || estimated_bytes > MAX_TRANSCRIPT_BYTES + MAX_CHUNKS as usize * 256
        {
            return Err(
                "Transcription exceeds the saved transcript limits. Choose a shorter audio range"
                    .into(),
            );
        }
        segments.extend(cached.segments.into_iter().map(|mut segment| {
            if segment.language.is_none() {
                segment.language.clone_from(&cached.language);
            }
            segment.start_us += start;
            segment.end_us += start;
            for word in &mut segment.words {
                word.start_us += start;
                word.end_us += start;
            }
            segment
        }));
    }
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
        return Err("Linked recording changed during transcription".into());
    }
    let transcript =
        Transcript::from_segments(source, language.filter(|_| !mixed_language), segments)?;
    Ok((transcript, adjustments))
}

fn normalize_fresh_chunk(
    source: &RecordingSource,
    language: &Option<String>,
    segments: &mut Vec<Segment>,
    start: u64,
    end: u64,
) -> Result<TranscriptionAdjustments, String> {
    let length = end - start;
    let mut adjustments = TranscriptionAdjustments::default();
    let needs_adjustment = |segment: &Segment| {
        segment.end_us > length
            || segment
                .words
                .last()
                .is_some_and(|word| word.start_us >= length)
    };
    if !segments.iter().any(needs_adjustment) {
        return Ok(adjustments);
    }
    let limit = length + MAX_EDGE_OVERHANG_US;
    if segments.iter().any(|segment| segment.end_us > limit) {
        return Err(format!(
            "Speech engine timestamps exceed the allowed 2-second overhang for audio chunk [{start}, {end}) microseconds. Check the local speech tool and model, or transcribe a different recording range."
        ));
    }
    // Validate the data that will be discarded as well as the data to be saved.
    {
        let mut raw = Transcript::segment_data(source, language.clone(), segments.clone())?;
        raw.duration_us = limit;
        Transcript::validated_json(&raw)?;
    }
    segments.retain_mut(|segment| {
        if !needs_adjustment(segment) {
            return true;
        }
        let retained = if segment.start_us >= length {
            0
        } else {
            segment.words.partition_point(|word| word.start_us < length)
        };
        adjustments.dropped_words += segment.words.len() - retained;
        // Without word times, preserve text only when most of its span is backed by audio.
        let anchored_untimed = segment.words.is_empty()
            && segment.start_us < length
            && length - segment.start_us >= segment.end_us.saturating_sub(length);
        if retained == 0 && !anchored_untimed {
            adjustments.dropped_segments += 1;
            return false;
        }
        if retained < segment.words.len() {
            segment.words.truncate(retained);
            segment.text = retained_text(segment);
        }
        for word in &mut segment.words {
            if word.end_us > length {
                word.end_us = length;
                adjustments.clipped_words += 1;
            }
        }
        if segment.end_us > length {
            segment.end_us = length;
            adjustments.clipped_segments += 1;
        }
        true
    });
    Ok(adjustments)
}

fn retained_text(segment: &Segment) -> String {
    let mut cursor = 0;
    for word in &segment.words {
        let Some(offset) = segment.text[cursor..].find(&word.text) else {
            return segment
                .words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
        };
        cursor += offset + word.text.len();
    }
    segment.text[..cursor].trim_end().into()
}

fn validate_chunk(source: &RecordingSource, cached: &Cached) -> Result<usize, String> {
    if cached
        .segments
        .iter()
        .any(|segment| segment.end_us > cached.end_us - cached.start_us)
    {
        return Err("Transcription timestamp exceeds its audio chunk range".into());
    }
    if cached.adjustments.clipped_segments > cached.segments.len().min(MAX_SEGMENTS)
        || cached.adjustments.dropped_segments > MAX_SEGMENTS - cached.adjustments.clipped_segments
        || cached.adjustments.clipped_words > MAX_WORDS
        || cached.adjustments.dropped_words > MAX_WORDS - cached.adjustments.clipped_words
    {
        return Err("Invalid transcription checkpoint edge adjustments".into());
    }
    Transcript::from_segments(source, cached.language.clone(), cached.segments.clone())
        .map(|transcript| transcript.encoded_len())
}

fn verified_inputs(
    source: &File,
    source_meta: &fs::Metadata,
    exe: &Path,
    exe_meta: &fs::Metadata,
    model: &Path,
    model_meta: &fs::Metadata,
) -> Result<(), String> {
    let same = crate::recordings::root::same_file;
    if !same(source_meta, &source.metadata().map_err(io_error)?)
        || !same(exe_meta, &fs::metadata(exe).map_err(io_error)?)
        || !same(model_meta, &fs::metadata(model).map_err(io_error)?)
    {
        return Err("Recording, speech executable or model changed during transcription".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recordings::{RecordingAudio, RecordingRational};
    use serde_json::json;

    pub(super) fn source(duration_us: u64) -> RecordingSource {
        RecordingSource {
            id: "field".into(),
            path: "field.mov".into(),
            sha256: "0".repeat(64),
            byte_length: 4096,
            duration_us,
            width: 80,
            height: 48,
            rotation: 0,
            time_base: RecordingRational {
                numerator: 1,
                denominator: 1000,
            },
            fps: RecordingRational {
                numerator: 24,
                denominator: 1,
            },
            video_stream_index: 0,
            audio: Some(RecordingAudio {
                stream_index: 1,
                sample_rate: 48_000,
                channels: 1,
            }),
            transcript: None,
        }
    }

    #[test]
    fn normalizes_fresh_edges_at_full_and_short_chunk_boundaries() {
        let input = json!({"result":{"language":"en"},"transcription":[
            {"offsets":{"from":800,"to":1300},"text":" Look there. Later",
                "tokens":[
                    {"offsets":{"from":810,"to":870},"text":" Look","p":0.95},
                    {"offsets":{"from":870,"to":980},"text":" there","p":0.9},
                    {"offsets":{"from":980,"to":1040},"text":".","p":0.9},
                    {"offsets":{"from":1100,"to":1300},"text":" Later","p":0.8}
                ]},
            {"offsets":{"from":1300,"to":1500},"text":" Next"}
        ]});
        let source = source(31_000_000);
        let (language, raw) = whisper_output(&input, true).unwrap();
        let mut segments = raw.clone();
        let adjustments =
            normalize_fresh_chunk(&source, &language, &mut segments, 30_000_000, 31_000_000)
                .unwrap();
        assert_eq!(
            adjustments,
            TranscriptionAdjustments {
                clipped_segments: 1,
                dropped_segments: 1,
                clipped_words: 1,
                dropped_words: 1,
            }
        );
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "Look there.");
        assert_eq!(segments[0].end_us, 1_000_000);
        assert_eq!(segments[0].words[1].end_us, 1_000_000);
        assert_eq!(segments[0].words[1].text, "there.");
        let mut full = raw;
        assert!(
            normalize_fresh_chunk(&source, &language, &mut full, 0, 30_000_000)
                .unwrap()
                .is_empty()
        );
        assert_eq!(full[0].text, "Look there. Later");
        let resumed = Cached {
            key: "synthetic".into(),
            start_us: 30_000_000,
            end_us: 31_000_000,
            language,
            segments,
            adjustments,
        };
        let serialized = serde_json::to_vec(&resumed).unwrap();
        let mut reopened: Cached = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(reopened.adjustments, adjustments);
        assert!(validate_chunk(&source, &reopened).is_ok());
        reopened.segments[0].end_us += 1;
        assert!(validate_chunk(&source, &reopened).is_err());
    }

    #[test]
    fn rejects_fresh_excess_and_malformed_data_and_preserves_strict_import() {
        let source = source(1_000_000);
        let mut input = json!({"segments":[{"start":0.7,"end":1.3,"text":"Ahead",
            "words":[{"start":0.8,"end":0.9,"word":"Ahead"}]}]});
        assert!(Transcript::import(&source, &serde_json::to_vec(&input).unwrap()).is_err());

        input["segments"][0]["end"] = json!(3.01);
        let (language, mut segments) = whisper_output(&input, true).unwrap();
        let err =
            normalize_fresh_chunk(&source, &language, &mut segments, 0, 1_000_000).unwrap_err();
        assert!(err.contains("[0, 1000000)"));

        input["segments"][0]["end"] = json!(1.3);
        input["segments"][0]["words"][0]["start"] = json!(1.2);
        let (language, mut segments) = whisper_output(&input, true).unwrap();
        assert!(normalize_fresh_chunk(&source, &language, &mut segments, 0, 1_000_000).is_err());

        let malformed_token = json!({"transcription":[{"offsets":{"from":700,"to":1100},
        "text":" Ahead","tokens":[
            {"offsets":{"from":800,"to":900},"text":" A"},
            {"offsets":{"from":1100,"to":1000},"text":"head"}
        ]}]});
        assert!(whisper_output(&malformed_token, true).is_err());
        let nonfinite = r#"{"segments":[{"start":0.9,"end":1e999,"text":"Ahead"}]}"#;
        assert!(serde_json::from_str::<serde_json::Value>(nonfinite).is_err());
    }

    #[test]
    fn omits_an_exclusive_boundary_point_and_untimed_overhang() {
        let source = source(1_000_000);
        let input = json!({"segments":[
            {"start":0.55,"end":1.15,"text":"Mostly in the recording"},
            {"start":0.8,"end":1.0,"text":"Ahead extra","words":[
                {"start":0.8,"end":0.95,"word":"Ahead"},
                {"start":1.0,"end":1.0,"word":"extra"}
            ]},
            {"start":0.95,"end":1.1,"text":"Untimed"}
        ]});
        let (language, mut segments) = whisper_output(&input, true).unwrap();
        let report =
            normalize_fresh_chunk(&source, &language, &mut segments, 0, 1_000_000).unwrap();
        assert_eq!(report.dropped_segments, 1);
        assert_eq!(report.dropped_words, 1);
        assert_eq!(report.clipped_segments, 1);
        assert_eq!(segments[0].end_us, 1_000_000);
        assert_eq!(segments[0].text, "Mostly in the recording");
        assert_eq!(segments[1].text, "Ahead");

        let old: Cached = serde_json::from_value(json!({
            "key":"synthetic","start_us":0,"end_us":1000000,"language":null,"segments":[]
        }))
        .unwrap();
        assert!(old.adjustments.is_empty());
        assert!(validate_chunk(&source, &old).is_ok());
    }
}
