//! Recording-local search and editorial speaker names.
use std::collections::{BTreeMap, HashSet};

use serde::Serialize;

use super::{RecordingSource, transcript::SegmentId};

pub const MAX_SPEAKER_ALIASES: usize = 256;
pub const MAX_TRANSCRIPT_SEARCH_QUERY_BYTES: usize = 256;
pub const MAX_TRANSCRIPT_SEARCH_PAGE: usize = 50;

#[derive(Debug, Serialize)]
pub struct Speaker {
    pub speaker: String,
    pub display_name: String,
    pub segments: usize,
    pub words: usize,
}

#[derive(Debug, Serialize)]
pub struct SpeakerReview {
    pub speaker: String,
    pub before: String,
    pub after: String,
    pub segments: usize,
    pub words: usize,
}

#[derive(Serialize)]
struct Match<'a> {
    segment: SegmentId,
    start_us: u64,
    end_us: u64,
    first_word: Option<super::transcript::WordId>,
    last_word: Option<super::transcript::WordId>,
    text: &'a str,
    matched_text: String,
    speaker: Option<&'a str>,
    display_name: Option<&'a str>,
}

#[derive(Serialize)]
pub struct Search<'a> {
    matches: Vec<Match<'a>>,
    total: usize,
    offset: usize,
    next_offset: Option<usize>,
}

fn valid_alias(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.len() <= 96
        && !name.chars().any(char::is_control)
}

impl RecordingSource {
    pub(super) fn validate_speaker_aliases(&self) -> Result<(), String> {
        if self.speaker_aliases.is_empty() {
            return Ok(());
        }
        let labels: HashSet<_> = self
            .transcript
            .as_ref()
            .ok_or("Speaker names require a saved transcript")?
            .segments()
            .iter()
            .filter_map(|segment| segment.speaker.as_deref())
            .collect();
        if self.speaker_aliases.len() > MAX_SPEAKER_ALIASES
            || self.speaker_aliases.iter().any(|(label, name)| {
                !labels.contains(label.as_str()) || label == name || !valid_alias(name)
            })
        {
            return Err("Invalid saved transcript speaker aliases".into());
        }
        Ok(())
    }

    fn display_speaker<'a>(&'a self, speaker: &'a str) -> &'a str {
        self.speaker_aliases
            .get(speaker)
            .map_or(speaker, String::as_str)
    }

    /// Lists labeled groups without inferring identity for unlabeled speech.
    pub fn transcript_speakers(&self) -> Result<Vec<Speaker>, String> {
        let mut speakers = BTreeMap::<&str, (usize, usize)>::new();
        let saved = self
            .transcript
            .as_ref()
            .ok_or("This recording has no transcript")?;
        for segment in saved.segments() {
            if let Some(label) = &segment.speaker {
                let (segments, words) = speakers.entry(label).or_default();
                *segments += 1;
                *words += segment.words.len();
            }
        }
        Ok(speakers
            .into_iter()
            .map(|(label, (segments, words))| Speaker {
                speaker: label.to_owned(),
                display_name: self.display_speaker(label).to_owned(),
                segments,
                words,
            })
            .collect())
    }

    /// Reviews a display-name edit, with None restoring the original label.
    pub fn preview_speaker_name(
        &self,
        speaker: &str,
        name: Option<&str>,
    ) -> Result<SpeakerReview, String> {
        if name.is_some_and(|name| !valid_alias(name)) {
            return Err("Enter a display name of 1–96 UTF-8 bytes with no controls or surrounding whitespace".into());
        }
        let before = self.display_speaker(speaker);
        let after = name.unwrap_or(speaker);
        let saved = self
            .transcript
            .as_ref()
            .ok_or("This recording has no transcript")?;
        let (mut segments, mut words) = (0, 0);
        for segment in saved
            .segments()
            .iter()
            .filter(|segment| segment.speaker.as_deref() == Some(speaker))
        {
            segments += 1;
            words += segment.words.len();
        }
        if segments == 0 {
            return Err("Unknown original speaker label in this recording".into());
        }
        if before == after {
            return Err("The speaker already has that display name".into());
        }
        if after != speaker
            && !self.speaker_aliases.contains_key(speaker)
            && self.speaker_aliases.len() >= MAX_SPEAKER_ALIASES
        {
            return Err("This recording already has 256 saved speaker name overrides".into());
        }
        Ok(SpeakerReview {
            speaker: speaker.into(),
            before: before.into(),
            after: after.into(),
            segments,
            words,
        })
    }

    pub(super) fn set_speaker_name(
        &mut self,
        speaker: String,
        name: Option<String>,
    ) -> Result<(), String> {
        let review = self.preview_speaker_name(&speaker, name.as_deref())?;
        if review.after == speaker {
            self.speaker_aliases.remove(&speaker);
        } else {
            self.speaker_aliases.insert(speaker, review.after);
        }
        Ok(())
    }

    /// Searches one saved transcript in recording time using Unicode lowercase
    /// mapping and literal substrings. Native word hits carry word time.
    pub fn search_transcript(
        &self,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Search<'_>, String> {
        let query = query.trim();
        if query.is_empty()
            || query.len() > MAX_TRANSCRIPT_SEARCH_QUERY_BYTES
            || query.chars().any(char::is_control)
            || !(1..=MAX_TRANSCRIPT_SEARCH_PAGE).contains(&limit)
        {
            return Err(
                "Enter a literal query of 1–256 UTF-8 bytes and request 1–50 results".into(),
            );
        }
        let query = query.to_lowercase();
        let saved = self
            .transcript
            .as_ref()
            .ok_or("This recording has no transcript")?;
        let mut matches = Vec::new();
        let mut total = 0_usize;
        for segment in saved.segments() {
            let mut count = 0_usize;
            let mut add = |range: Option<(usize, usize)>| {
                if total >= offset && matches.len() < limit {
                    let first = range.map(|(i, _)| &segment.words[i]);
                    let last = range.map(|(_, i)| &segment.words[i]);
                    let matched_words = range.map(|(i, j)| &segment.words[i..=j]);
                    let matched_text = matched_words.map_or_else(
                        || query.clone(),
                        |words| {
                            words
                                .iter()
                                .map(|word| word.text.trim())
                                .filter(|word| !word.is_empty())
                                .collect::<Vec<_>>()
                                .join(" ")
                        },
                    );
                    let end_us = matched_words.map_or(segment.end_us, |words| {
                        words
                            .iter()
                            .map(|word| word.end_us)
                            .max()
                            .unwrap_or(segment.end_us)
                    });
                    let speaker = segment.speaker.as_deref();
                    matches.push(Match {
                        segment: segment.id,
                        start_us: first.map_or(segment.start_us, |word| word.start_us),
                        end_us,
                        first_word: first.map(|word| word.id),
                        last_word: last.map(|word| word.id),
                        text: &segment.text,
                        matched_text,
                        speaker,
                        display_name: speaker.map(|speaker| self.display_speaker(speaker)),
                    });
                }
                total += 1;
            };
            let mut word_text = String::new();
            let mut words = Vec::with_capacity(segment.words.len());
            for (index, word) in segment.words.iter().enumerate() {
                let word = word.text.trim();
                if word.is_empty() {
                    continue;
                }
                if !word_text.is_empty() {
                    word_text.push(' ');
                }
                let start = word_text.len();
                word_text.push_str(&word.to_lowercase());
                words.push((start, word_text.len(), index));
            }
            for (start, matched) in word_text.match_indices(&query) {
                let stop = start + matched.len();
                let first = words.partition_point(|&(_, end, _)| end <= start);
                let last = words.partition_point(|&(begin, _, _)| begin < stop) - 1;
                count += 1;
                add(Some((words[first].2, words[last].2)));
            }
            let shown = segment.text.to_lowercase().matches(&query).count();
            // Text corrections may introduce an extra displayed hit without a
            // corresponding timed word. Return it at segment precision.
            let extra = shown.saturating_sub(count);
            for _ in 0..extra {
                add(None);
            }
        }
        let next_offset = offset.saturating_add(matches.len());
        Ok(Search {
            matches,
            total,
            offset,
            next_offset: (next_offset < total).then_some(next_offset),
        })
    }
}
