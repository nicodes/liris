use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::SourceRange;
use crate::{
    Document,
    recordings::{
        RecordingSource,
        transcript::{Segment, SegmentId, Word, WordId},
    },
};

const MAX_RESULTS: usize = 64;
const SEARCH_JOIN_US: u64 = 2_000_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechSelection {
    pub recording: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_word: Option<WordId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_word: Option<WordId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segment: Option<SegmentId>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpeechEvidence {
    pub source: SourceRange,
    pub source_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_word: Option<WordId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_word: Option<WordId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segment: Option<SegmentId>,
    pub word_count: usize,
    pub text: String,
    pub before: String,
    pub after: String,
    pub speakers: Vec<String>,
    pub minimum_confidence: Option<f32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechSearch {
    pub recording: Option<String>,
    pub phrase: Option<String>,
    pub minimum_pause_us: Option<u64>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    24
}

#[derive(Debug, Serialize)]
pub struct SpeechSearchResults {
    pub matches: Vec<SpeechEvidence>,
    pub pauses: Vec<SpeechPause>,
    pub more_matches: bool,
    pub more_pauses: bool,
}

#[derive(Debug, Serialize)]
pub struct SpeechPause {
    pub source: SourceRange,
    pub source_sha256: String,
    pub before_word: WordId,
    pub after_word: WordId,
    pub before: String,
    pub after: String,
}

type Row<'a> = (&'a Word, &'a Segment);

fn words(source: &RecordingSource) -> Vec<Row<'_>> {
    let mut words: Vec<_> = source
        .transcript
        .iter()
        .flat_map(|transcript| transcript.segments())
        .flat_map(|segment| segment.words.iter().map(move |word| (word, segment)))
        .collect();
    words.sort_by_key(|(word, _)| (word.start_us, word.end_us, word.id.0));
    words
}

fn text(rows: &[Row<'_>], limit: usize) -> String {
    rows.iter()
        .flat_map(|(word, _)| word.text.chars().chain(std::iter::once(' ')))
        .take(limit)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn proof(source: &RecordingSource, rows: &[Row<'_>], first: usize, last: usize) -> SpeechEvidence {
    let choice = &rows[first..=last];
    let start_us = rows[first].0.start_us;
    let end_us = choice
        .iter()
        .map(|(word, _)| word.end_us)
        .max()
        .expect("selected words");
    let speakers = choice
        .iter()
        .filter_map(|(_, segment)| segment.speaker.as_ref())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    SpeechEvidence {
        source: SourceRange {
            recording: source.id.clone(),
            start_us,
            end_us,
        },
        source_sha256: source.sha256.clone(),
        first_word: Some(rows[first].0.id),
        last_word: Some(rows[last].0.id),
        segment: None,
        word_count: choice.len(),
        text: text(choice, 1200),
        before: text(&rows[first.saturating_sub(5)..first], 300),
        after: text(&rows[last + 1..(last + 6).min(rows.len())], 300),
        speakers,
        minimum_confidence: choice
            .iter()
            .filter_map(|(word, _)| word.confidence)
            .reduce(f32::min),
    }
}

fn segment_proof(source: &RecordingSource, segments: &[Segment], index: usize) -> SpeechEvidence {
    let segment = &segments[index];
    let context = |neighbor: Option<&Segment>| {
        neighbor.map_or_else(String::new, |item| item.text.chars().take(300).collect())
    };
    SpeechEvidence {
        source: SourceRange {
            recording: source.id.clone(),
            start_us: segment.start_us,
            end_us: segment.end_us,
        },
        source_sha256: source.sha256.clone(),
        first_word: None,
        last_word: None,
        segment: Some(segment.id),
        word_count: segment.words.len(),
        text: segment.text.chars().take(1200).collect(),
        before: context(index.checked_sub(1).and_then(|index| segments.get(index))),
        after: context(segments.get(index + 1)),
        speakers: segment.speaker.iter().cloned().collect(),
        minimum_confidence: segment.confidence,
    }
}

fn tokens(value: &str) -> Vec<String> {
    let normalized: String = value
        .nfkc()
        .flat_map(char::to_lowercase)
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect();
    normalized.split_whitespace().map(str::to_owned).collect()
}

impl Document {
    pub fn speech_range(&self, selection: &SpeechSelection) -> Result<SpeechEvidence, String> {
        let source = self.recording(&selection.recording)?;
        let (first_word, last_word) =
            match (selection.first_word, selection.last_word, selection.segment) {
                (Some(first), Some(last), None) => (first, last),
                (None, None, Some(id)) => {
                    let segments = source
                        .transcript
                        .as_ref()
                        .ok_or("This recording has no transcript")?
                        .segments();
                    let index = segments
                        .iter()
                        .position(|segment| segment.id == id)
                        .ok_or("Unknown transcript segment ID for this recording")?;
                    return Ok(segment_proof(source, segments, index));
                }
                _ => {
                    return Err("Choose two word IDs or one segment ID for the source range".into());
                }
            };
        let rows = words(source);
        let locate = |id| {
            rows.iter()
                .position(|(word, _)| word.id == id)
                .ok_or("Unknown transcript word ID for this recording")
        };
        let first = locate(first_word)?;
        let last = locate(last_word)?;
        if first > last {
            return Err("Select transcript words in source time order".into());
        }
        Ok(proof(source, &rows, first, last))
    }

    pub fn search_speech(&self, request: &SpeechSearch) -> Result<SpeechSearchResults, String> {
        let phrase = request.phrase.as_deref().map(tokens);
        if !(1..=MAX_RESULTS).contains(&request.limit)
            || request
                .phrase
                .as_ref()
                .is_some_and(|value| value.len() > 256)
            || phrase
                .as_ref()
                .is_some_and(|tokens| tokens.is_empty() || tokens.len() > 24)
            || request.minimum_pause_us == Some(0)
            || phrase.is_none() && request.minimum_pause_us.is_none()
        {
            return Err(
                "Choose a short phrase or positive minimum transcript gap, and up to 64 results"
                    .into(),
            );
        }
        let sources = match &request.recording {
            Some(id) => std::slice::from_ref(self.recording(id)?),
            None => self.recordings(),
        };
        let mut result = SpeechSearchResults {
            matches: Vec::new(),
            pauses: Vec::new(),
            more_matches: false,
            more_pauses: false,
        };
        for source in sources {
            let rows = words(source);
            if let Some(phrase) = &phrase {
                let terms: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .flat_map(|(i, (word, _))| {
                        tokens(&word.text).into_iter().map(move |term| (i, term))
                    })
                    .collect();
                for window in terms.windows(phrase.len()) {
                    if !window.iter().map(|(_, text)| text).eq(phrase) {
                        continue;
                    }
                    let first = window[0].0;
                    let last = window[window.len() - 1].0;
                    if rows[first..=last].windows(2).any(|pair| {
                        pair[1].0.start_us.saturating_sub(pair[0].0.end_us) > SEARCH_JOIN_US
                    }) {
                        continue;
                    }
                    if result.matches.len() == request.limit {
                        result.more_matches = true;
                        break;
                    }
                    result.matches.push(proof(source, &rows, first, last));
                }
                if let Some(transcript) = &source.transcript {
                    let segments = transcript.segments();
                    for (index, segment) in segments
                        .iter()
                        .enumerate()
                        .filter(|(_, segment)| segment.words.is_empty())
                    {
                        if tokens(&segment.text)
                            .windows(phrase.len())
                            .any(|window| window == phrase.as_slice())
                        {
                            if result.matches.len() == request.limit {
                                result.more_matches = true;
                                break;
                            }
                            result.matches.push(segment_proof(source, segments, index));
                        }
                    }
                }
            }
            if let Some(minimum) = request.minimum_pause_us {
                let mut rightmost = 0;
                for (index, (word, _)) in rows.iter().enumerate().skip(1) {
                    let before = rows[rightmost].0;
                    if word.start_us.saturating_sub(before.end_us) >= minimum {
                        if result.pauses.len() == request.limit {
                            result.more_pauses = true;
                            break;
                        }
                        result.pauses.push(SpeechPause {
                            source: SourceRange {
                                recording: source.id.clone(),
                                start_us: before.end_us,
                                end_us: word.start_us,
                            },
                            source_sha256: source.sha256.clone(),
                            before_word: before.id,
                            after_word: word.id,
                            before: text(&rows[rightmost.saturating_sub(4)..=rightmost], 300),
                            after: text(&rows[index..(index + 5).min(rows.len())], 300),
                        });
                    }
                    if word.end_us > before.end_us {
                        rightmost = index;
                    }
                }
            }
        }
        Ok(result)
    }
}
