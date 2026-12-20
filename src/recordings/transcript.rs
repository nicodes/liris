//! Portable transcripts for one verified recording identity.
use std::{collections::HashSet, path::Path, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;

use super::RecordingSource;

mod local;
mod storage;
pub use local::{LocalTranscription, transcribe};
pub(crate) use storage::{MAX_POOL_INFLATED, MAX_POOL_RECORDS, StoredTranscript};

pub const MAX_TRANSCRIPT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TRANSCRIPT_INPUT: usize = 4 * MAX_TRANSCRIPT_BYTES;
const MAX_SEGMENTS: usize = 8_192;
const MAX_WORDS: usize = 65_536;
const MAX_SAFE_TIME: u64 = (1 << 53) - 1;

#[derive(Clone, Debug)]
pub struct Transcript {
    data: Arc<Data>,
    record: Arc<StoredTranscript>,
}

impl PartialEq for Transcript {
    fn eq(&self, other: &Self) -> bool {
        self.record.digest == other.record.digest
    }
}

impl Eq for Transcript {}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Data {
    format: u8,
    source_sha256: String,
    duration_us: u64,
    audio_stream: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    segments: Vec<Segment>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub id: SegmentId,
    pub start_us: u64,
    pub end_us: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    pub id: WordId,
    pub start_us: u64,
    pub end_us: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SegmentId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct WordId(pub u32);

impl Serialize for Transcript {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.data.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Transcript {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(Data::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

impl Transcript {
    fn new(data: Data) -> Result<Self, String> {
        let raw = Self::validated_json(&data)?;
        Ok(Self {
            data: Arc::new(data),
            record: Arc::new(StoredTranscript::encode(&raw)?),
        })
    }

    fn validated_json(data: &Data) -> Result<Vec<u8>, String> {
        if data.format != 1
            || data.duration_us == 0
            || data.duration_us > MAX_SAFE_TIME
            || data.segments.len() > MAX_SEGMENTS
            || !valid_language(data.language.as_deref())
        {
            return Err("Invalid transcript format, duration, language or segment count".into());
        }
        let mut segment_ids = HashSet::new();
        let mut word_ids = HashSet::new();
        let mut prior_segment = 0;
        for segment in &data.segments {
            if segment.id.0 == 0
                || !segment_ids.insert(segment.id)
                || segment.start_us < prior_segment
                || segment.start_us >= segment.end_us
                || segment.end_us > data.duration_us
                || !valid_text(&segment.text, 8192)
                || !valid_confidence(segment.confidence)
                || !valid_language(segment.language.as_deref())
                || segment.speaker.as_deref().is_some_and(|speaker| {
                    !valid_text(speaker, 96) || speaker.chars().any(char::is_control)
                })
            {
                return Err(format!("Invalid transcript segment {}", segment.id.0));
            }
            prior_segment = segment.start_us;
            let mut prior_word = segment.start_us;
            for word in &segment.words {
                if word.id.0 == 0
                    || !word_ids.insert(word.id)
                    || word_ids.len() > MAX_WORDS
                    || word.start_us < prior_word
                    || word.start_us > word.end_us
                    || word.end_us > segment.end_us
                    || !valid_text(&word.text, 512)
                    || !valid_confidence(word.confidence)
                {
                    return Err(format!(
                        "Invalid transcript word {} in segment {}",
                        word.id.0, segment.id.0
                    ));
                }
                prior_word = word.start_us;
            }
        }
        let raw = serde_json::to_vec(data).map_err(|error| error.to_string())?;
        if raw.len() > MAX_TRANSCRIPT_BYTES {
            return Err("A recording transcript can use up to 4 MiB of native JSON".into());
        }
        Ok(raw)
    }

    pub(super) fn encoded_len(&self) -> usize {
        self.record.plain_bytes
    }

    pub(crate) fn record(&self) -> &StoredTranscript {
        &self.record
    }

    pub(crate) fn from_record(record: StoredTranscript) -> Result<Self, String> {
        let raw = record.decode()?;
        let data = serde_json::from_slice(&raw).map_err(|error| error.to_string())?;
        if Self::validated_json(&data)? != raw {
            return Err("Pooled transcript JSON must be canonical".into());
        }
        Ok(Self {
            data: Arc::new(data),
            record: Arc::new(record),
        })
    }

    pub(super) fn require_source(&self, source: &RecordingSource) -> Result<(), String> {
        if self.data.source_sha256 != source.sha256
            || self.data.duration_us != source.duration_us
            || source
                .audio
                .as_ref()
                .is_none_or(|audio| audio.stream_index != self.data.audio_stream)
        {
            return Err(
                "Transcript recording digest, duration or audio stream does not match".into(),
            );
        }
        Ok(())
    }

    pub fn language(&self) -> Option<&str> {
        self.data.language.as_deref()
    }

    pub fn segments(&self) -> &[Segment] {
        &self.data.segments
    }

    /// Changes the selected word's text without altering source time or any IDs.
    pub fn correct_word(
        &self,
        id: WordId,
        text: String,
        segment_text: Option<String>,
    ) -> Result<Self, String> {
        let mut data = (*self.data).clone();
        let (segment, index) = data
            .segments
            .iter_mut()
            .find_map(|segment| {
                let index = segment.words.iter().position(|word| word.id == id)?;
                Some((segment, index))
            })
            .ok_or("Unknown transcript word ID for this recording")?;
        let changed_word = segment.words[index].text != text;
        let changed_segment = segment_text
            .as_ref()
            .is_some_and(|text| text != &segment.text);
        if let Some(segment_text) = segment_text {
            segment.text = segment_text;
        } else {
            let mut cursor = 0;
            for word in &segment.words[..=index] {
                let offset = segment.text[cursor..].find(&word.text).ok_or(
                    "The segment text differs from its words. Supply corrected segment text too.",
                )?;
                cursor += offset + word.text.len();
            }
            let start = cursor - segment.words[index].text.len();
            segment.text.replace_range(start..cursor, &text);
        }
        segment.words[index].text = text;
        if changed_word {
            segment.words[index].confidence = None;
        }
        if changed_word || changed_segment {
            segment.confidence = None;
        }
        Self::new(data)
    }

    /// Writes a new portable transcript file without replacing an existing file.
    pub fn write(&self, path: &Path) -> Result<usize, crate::ProjectError> {
        let bytes = serde_json::to_vec(self)
            .map_err(|error| crate::ProjectError::InvalidDocument(error.to_string()))?;
        crate::project::store(path, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Imports portable native JSON or Whisper JSON using integer source microseconds.
    pub fn import(source: &RecordingSource, bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_TRANSCRIPT_INPUT {
            return Err("Transcript input exceeds 16 MiB".into());
        }
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid transcript JSON: {error}"))?;
        let transcript = if value.get("format").is_some() {
            serde_json::from_value::<Self>(value).map_err(|error| error.to_string())?
        } else {
            let (language, segments) = whisper(&value)?;
            Self::from_segments(source, language, segments)?
        };
        transcript.require_source(source)?;
        Ok(transcript)
    }

    fn from_segments(
        source: &RecordingSource,
        language: Option<String>,
        mut segments: Vec<Segment>,
    ) -> Result<Self, String> {
        let audio = source
            .audio
            .as_ref()
            .ok_or("Recording has no audio stream")?;
        for (index, segment) in segments.iter_mut().enumerate() {
            segment.id = SegmentId(index as u32 + 1);
        }
        for (index, word) in segments
            .iter_mut()
            .flat_map(|segment| &mut segment.words)
            .enumerate()
        {
            word.id = WordId(index as u32 + 1);
        }
        Self::new(Data {
            format: 1,
            source_sha256: source.sha256.clone(),
            duration_us: source.duration_us,
            audio_stream: audio.stream_index,
            language,
            segments,
        })
    }
}

fn valid_text(text: &str, limit: usize) -> bool {
    text.len() <= limit
        && !text.trim().is_empty()
        && text
            .chars()
            .all(|character| !character.is_control() || matches!(character, '\n' | '\r' | '\t'))
}

fn valid_confidence(confidence: Option<f32>) -> bool {
    confidence.is_none_or(|value| (0.0..=1.0).contains(&value))
}

fn valid_language(language: Option<&str>) -> bool {
    language.is_none_or(|language| {
        !language.is_empty()
            && language.len() <= 32
            && language
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn label(value: &Value, field: &str) -> Result<Option<String>, String> {
    value
        .get(field)
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("Invalid transcript {field}"))
        })
        .transpose()
}

fn confidence(value: &Value, key: &str) -> Result<Option<f32>, String> {
    let Some(raw) = value.get(key).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let probability = raw
        .as_f64()
        .filter(|p| (0.0..=1.0).contains(p))
        .ok_or("Transcript confidence must be between 0 and 1")?;
    Ok(Some(probability as f32))
}

fn timestamp(value: &Value, key: &str) -> Result<u64, String> {
    let micros = value
        .get(key)
        .and_then(Value::as_f64)
        .map(|seconds| (seconds * 1_000_000.0).round())
        .filter(|micros| (0.0..=MAX_SAFE_TIME as f64).contains(micros))
        .ok_or("Invalid Whisper timestamp in seconds")?;
    Ok(micros as u64)
}

fn offsets(value: &Value, key: &str) -> Result<u64, String> {
    value["offsets"][key]
        .as_u64()
        .and_then(|millis| millis.checked_mul(1000))
        .filter(|micros| *micros <= MAX_SAFE_TIME)
        .ok_or_else(|| "Invalid whisper.cpp timestamp in milliseconds".into())
}

fn whisper(value: &Value) -> Result<(Option<String>, Vec<Segment>), String> {
    let cpp = value.get("transcription").is_some();
    let (items, language) = if cpp {
        (
            &value["transcription"],
            label(&value["result"], "language")?,
        )
    } else {
        (&value["segments"], label(value, "language")?)
    };
    let items = items
        .as_array()
        .filter(|items| items.len() <= MAX_SEGMENTS)
        .ok_or("Whisper JSON needs a bounded segments or transcription array")?;
    let mut segments = Vec::with_capacity(items.len());
    for item in items {
        let text = item["text"]
            .as_str()
            .ok_or("Missing transcript segment text")?;
        if text.trim().is_empty() {
            continue;
        }
        let (start_us, end_us, words) = if cpp {
            (
                offsets(item, "from")?,
                offsets(item, "to")?,
                cpp_words(item)?,
            )
        } else {
            (
                timestamp(item, "start")?,
                timestamp(item, "end")?,
                python_words(item)?,
            )
        };
        segments.push(Segment {
            id: SegmentId(0),
            start_us,
            end_us,
            text: text.trim().into(),
            confidence: confidence(item, "confidence")?,
            speaker: label(item, "speaker")?,
            language: label(item, "language")?,
            words,
        });
    }
    Ok((language, segments))
}

fn python_words(segment: &Value) -> Result<Vec<Word>, String> {
    let Some(words) = segment.get("words").filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let words = words
        .as_array()
        .filter(|items| items.len() <= MAX_WORDS)
        .ok_or("Whisper words must be a bounded array")?;
    words
        .iter()
        .map(|word| {
            Ok(Word {
                id: WordId(0),
                start_us: timestamp(word, "start")?,
                end_us: timestamp(word, "end")?,
                text: word["word"]
                    .as_str()
                    .ok_or("Missing Whisper word text")?
                    .trim()
                    .into(),
                confidence: confidence(word, "probability")?,
            })
        })
        .collect()
}

fn cpp_words(segment: &Value) -> Result<Vec<Word>, String> {
    let Some(tokens) = segment.get("tokens").filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let tokens = tokens
        .as_array()
        .filter(|items| items.len() <= MAX_WORDS)
        .ok_or("whisper.cpp tokens must be a bounded array")?;
    let mut words: Vec<Word> = Vec::new();
    for token in tokens {
        let text = token["text"]
            .as_str()
            .ok_or("Missing whisper.cpp token text")?;
        let trimmed = text.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("[_") && trimmed.ends_with("_]")
            || trimmed.starts_with("<|") && trimmed.ends_with("|>")
        {
            continue;
        }
        let (start_us, end_us) = (offsets(token, "from")?, offsets(token, "to")?);
        let confidence = confidence(token, "p")?;
        if let Some(word) = words
            .last_mut()
            .filter(|_| !text.starts_with(char::is_whitespace))
        {
            word.text.push_str(trimmed);
            word.end_us = word.end_us.max(end_us);
            word.confidence = word.confidence.zip(confidence).map(|(a, b)| a.min(b));
        } else {
            words.push(Word {
                id: WordId(0),
                start_us,
                end_us,
                text: trimmed.into(),
                confidence,
            });
        }
    }
    Ok(words)
}
