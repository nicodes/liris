//! Portable transcripts for one verified recording identity.
use std::{collections::HashSet, path::Path, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;

use super::RecordingSource;

mod local;
mod storage;
pub use local::{
    ALIGNMENT_MAX_WINDOW_US, ALIGNMENT_PRESETS, LocalAlignmentPreview, LocalTranscription,
    RETRY_EXTRA_SECONDS, RETRY_MAX_DEPTH, RETRY_MAX_SPLITS, RETRY_MIN_WINDOW_US,
    RETRY_RAW_TIMESTAMP_LIMIT_US, TranscriptionAdjustments, TranscriptionRecovery,
    preview_alignment, transcribe, transcribe_retry_overhang, transcribe_with_report,
};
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

mod correction;
pub use correction::{SegmentCorrection, WordCorrection};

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
        segments: Vec<Segment>,
    ) -> Result<Self, String> {
        Self::new(Self::segment_data(source, language, segments)?)
    }

    fn segment_data(
        source: &RecordingSource,
        language: Option<String>,
        mut segments: Vec<Segment>,
    ) -> Result<Data, String> {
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
        Ok(Data {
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
    whisper_output(value, false)
}

fn whisper_output(value: &Value, fresh: bool) -> Result<(Option<String>, Vec<Segment>), String> {
    let cpp = value.get("transcription").is_some();
    let vocabulary = value["model"]["vocab"].as_u64();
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
            let start = offsets(item, "from")?;
            let end = offsets(item, "to")?;
            (
                start,
                end,
                cpp_words(item, text, vocabulary, fresh.then_some((start, end)))?,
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

fn cpp_control(token: &Value, text: &str, segment_text: &str, vocabulary: Option<u64>) -> bool {
    let id = token["id"].as_u64();
    let bases = [50_363, 50_364, 50_365]
        .into_iter()
        .filter(|base| vocabulary.is_none_or(|size| size == base + 1501));
    let timestamp_index = text
        .strip_prefix("[_TT_")
        .and_then(|suffix| suffix.strip_suffix(']'));
    if let Some(raw) = timestamp_index {
        if raw.is_empty() || raw.starts_with('0') || !raw.bytes().all(|byte| byte.is_ascii_digit())
        {
            return false;
        }
        let Some(index) = raw
            .parse::<u64>()
            .ok()
            .filter(|index| (1..=1500).contains(index))
        else {
            return false;
        };
        return bases.into_iter().any(|base| id == Some(base + index)) && cpp_control_point(token);
    }
    if text == "[_BEG_]" || text == "<|startoftranscript|>" {
        // Older tool output can omit token IDs. Only accept a bare start marker
        // if the tool describes a point and the segment does not contain it as text.
        let start = if text == "[_BEG_]" {
            bases.into_iter().any(|base| id == Some(base))
        } else {
            bases.into_iter().any(|base| id == Some(base - 106))
        };
        return (start || token.get("id").is_none() && !segment_text.contains(text))
            && cpp_control_point(token);
    }
    // Older full JSON can contain other named controls. A control-shaped token
    // with a normal vocabulary ID remains real dialogue.
    let named = text.starts_with("[_") && text.ends_with("_]")
        || text.starts_with("<|") && text.ends_with("|>");
    named
        && cpp_control_point(token)
        && bases
            .into_iter()
            .any(|base| id.is_some_and(|id| (base - 107..base).contains(&id)))
}

fn cpp_control_point(token: &Value) -> bool {
    matches!((offsets(token, "from"), offsets(token, "to")), (Ok(start), Ok(end)) if start == end)
}

fn cpp_words(
    segment: &Value,
    segment_text: &str,
    vocabulary: Option<u64>,
    segment_bounds: Option<(u64, u64)>,
) -> Result<Vec<Word>, String> {
    cpp_words_with_onsets(segment, segment_text, vocabulary, segment_bounds, |_| {})
}

fn cpp_words_with_onsets(
    segment: &Value,
    segment_text: &str,
    vocabulary: Option<u64>,
    segment_bounds: Option<(u64, u64)>,
    mut onset: impl FnMut(Option<&Value>),
) -> Result<Vec<Word>, String> {
    let Some(tokens) = segment.get("tokens").filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let tokens = tokens
        .as_array()
        .filter(|items| items.len() <= MAX_WORDS)
        .ok_or("whisper.cpp tokens must be a bounded array")?;
    let mut words: Vec<Word> = Vec::new();
    let mut previous = None;
    for token in tokens {
        let text = token["text"]
            .as_str()
            .ok_or("Missing whisper.cpp token text")?;
        let trimmed = text.trim();
        if trimmed.is_empty() || cpp_control(token, trimmed, segment_text, vocabulary) {
            continue;
        }
        let (start_us, end_us) = (offsets(token, "from")?, offsets(token, "to")?);
        if let Some((start, end)) = segment_bounds {
            if start_us < previous.unwrap_or(start) || start_us > end_us || end_us > end {
                return Err("Invalid fresh whisper.cpp token timing".into());
            }
            previous = Some(start_us);
        }
        let confidence = confidence(token, "p")?;
        if let Some(word) = words
            .last_mut()
            .filter(|_| !text.starts_with(char::is_whitespace))
        {
            word.text.push_str(trimmed);
            word.end_us = word.end_us.max(end_us);
            word.confidence = word.confidence.zip(confidence).map(|(a, b)| a.min(b));
        } else {
            onset(token.get("t_dtw"));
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

#[cfg(test)]
mod cpp_control_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_only_canonical_timestamp_controls_with_consistent_ids() {
        let marker = |id| json!({"id":id,"offsets":{"from":500,"to":500}});
        for (vocab, base) in [(51_864, 50_363), (51_865, 50_364), (51_866, 50_365)] {
            assert!(cpp_control(&marker(base + 17), "[_TT_17]", "", Some(vocab)));
            assert!(cpp_control(
                &marker(base + 1500),
                "[_TT_1500]",
                "",
                Some(vocab)
            ));
            for literal in [
                "[_TT_017]",
                "[_TT_+17]",
                "[_TT_17_]",
                "[_TT_17 ]",
                "[_TT_0]",
            ] {
                assert!(!cpp_control(&marker(base + 17), literal, "", Some(vocab)));
            }
            assert!(!cpp_control(
                &marker(base + 18),
                "[_TT_17]",
                "",
                Some(vocab)
            ));
            assert!(!cpp_control(
                &marker(base + 1501),
                "[_TT_1501]",
                "",
                Some(vocab)
            ));
            assert!(!cpp_control(&marker(123), "[_TT_17]", "", Some(vocab)));
        }
        assert!(!cpp_control(&marker(50380), "[_TT_17]", "", Some(51865)));
        assert!(!cpp_control(
            &json!({"offsets":{"from":500,"to":500}}),
            "[_TT_17]",
            "[_TT_17]",
            None
        ));
        assert!(!cpp_control(
            &json!({"id":50380,"offsets":{"from":500,"to":510}}),
            "[_TT_17]",
            "",
            Some(51864)
        ));
    }

    #[test]
    fn whisper_cpp_retains_literal_dialogue_and_word_confidence() {
        let fixture = json!({"model":{"vocab":51864},"result":{"language":"en"},"transcription":[{
            "text":"Turn left. [_TT_17] [_BEG_]",
            "offsets":{"from":0,"to":500},
            "tokens":[
                {"text":"[_BEG_]","id":50363,"offsets":{"from":0,"to":0},"p":1.0},
                {"text":" Turn","id":122,"offsets":{"from":10,"to":60},"p":0.8},
                {"text":" left","id":123,"offsets":{"from":60,"to":160},"p":0.9},
                {"text":".","id":14,"offsets":{"from":160,"to":160},"p":0.7},
                {"text":" [_TT_17]","id":124,"offsets":{"from":180,"to":250},"p":0.9},
                {"text":" [_BEG_]","id":125,"offsets":{"from":260,"to":370},"p":0.9},
                {"text":"[_TT_25]","id":50388,"offsets":{"from":500,"to":500},"p":0.1}
            ]
        }]});
        let (_, imported) = whisper(&fixture).unwrap();
        let (_, fresh) = whisper_output(&fixture, true).unwrap();
        assert_eq!(fresh, imported);
        let segment = &fresh[0];
        assert_eq!(segment.text, "Turn left. [_TT_17] [_BEG_]");
        assert_eq!(
            segment
                .words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>(),
            ["Turn", "left.", "[_TT_17]", "[_BEG_]"]
        );
        assert_eq!(segment.words[1].confidence, Some(0.7));
        assert_eq!(segment.words[3].end_us, 370000);
        assert_eq!(segment.words[3].confidence, Some(0.9));
    }
}
