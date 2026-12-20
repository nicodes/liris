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
    Transcript, whisper,
};
use crate::{
    CodecTools, ProjectError,
    codecs::process::Scratch,
    recordings::{RecordingRoot, RecordingSource},
};

const CHUNK_US: u64 = 30_000_000;
const MAX_CHUNKS: u64 = 720;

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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cached {
    key: String,
    start_us: u64,
    end_us: u64,
    language: Option<String>,
    segments: Vec<Segment>,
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
        version: 1,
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
                let (language, segments) = whisper(
                    &serde_json::from_slice(&bounded(&output)?)
                        .map_err(|error| format!("Invalid speech engine JSON: {error}"))?,
                )?;
                let cached = Cached {
                    key: key.clone(),
                    start_us: start,
                    end_us: end,
                    language,
                    segments,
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
    Transcript::from_segments(source, language.filter(|_| !mixed_language), segments)
}

fn validate_chunk(source: &RecordingSource, cached: &Cached) -> Result<usize, String> {
    if cached
        .segments
        .iter()
        .any(|segment| segment.end_us > cached.end_us - cached.start_us)
    {
        return Err("Transcription timestamp exceeds its audio chunk range".into());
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
