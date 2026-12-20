use serde::{Deserialize, Serialize};

use super::{ResolvedEpisodeClip, timing::audio_output_us};
use crate::{
    Document,
    recordings::{
        RecordingRational,
        transcript::{Segment, SegmentId, Word, WordId},
    },
};

const MAX_PAGE: usize = 50;
const DEFAULT_PAGE: usize = 20;
const DEFAULT_OVERLAP_US: u64 = 40_000;
const MAX_OVERLAP_US: u64 = 5_000_000;
const CONTEXT_WORDS: usize = 2;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimingKind {
    #[default]
    Zero,
    Overlap,
    All,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WordTimingQuery {
    pub recording: String,
    #[serde(default)]
    pub kind: TimingKind,
    #[serde(default)]
    pub approved_only: bool,
    pub clip: Option<String>,
    pub from_us: Option<u64>,
    pub to_us: Option<u64>,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
    pub min_overlap_us: Option<u64>,
}

#[derive(Clone, Copy, Serialize)]
struct Range {
    start_us: u64,
    end_us: u64,
}

impl Range {
    fn intersect(self, window: Self) -> Option<Self> {
        let start_us = self.start_us.max(window.start_us);
        let end_us = self.end_us.min(window.end_us);
        if self.start_us == self.end_us {
            (window.start_us <= self.start_us && self.start_us < window.end_us).then_some(self)
        } else {
            (start_us < end_us).then_some(Self { start_us, end_us })
        }
    }
}

#[derive(Clone, Copy)]
struct Entry<'a> {
    segment: &'a Segment,
    word: &'a Word,
}

#[derive(Serialize)]
struct ContextWord<'a> {
    id: WordId,
    segment: SegmentId,
    text: &'a str,
}

impl<'a> From<Entry<'a>> for ContextWord<'a> {
    fn from(entry: Entry<'a>) -> Self {
        Self {
            id: entry.word.id,
            segment: entry.segment.id,
            text: &entry.word.text,
        }
    }
}

#[derive(Serialize)]
struct Occurrence {
    clip: String,
    source_range: Range,
    clip_source_offset: Range,
    episode_range: Range,
    speed: RecordingRational,
}

#[derive(Serialize)]
struct Diagnostic<'a> {
    kind: TimingKind,
    word: &'a Word,
    segment: SegmentId,
    segment_range: Range,
    segment_excerpt: String,
    affected: Range,
    #[serde(skip_serializing_if = "Option::is_none")]
    earlier: Option<ContextWord<'a>>,
    before: Vec<ContextWord<'a>>,
    after: Vec<ContextWord<'a>>,
    approved: Vec<Occurrence>,
}

#[derive(Debug, Default, Serialize)]
struct Counts {
    zero: usize,
    overlap: usize,
    in_approved: usize,
    approved_occurrences: usize,
}

#[derive(Serialize)]
pub struct WordTimingReport<'a> {
    recording: &'a str,
    kind: TimingKind,
    duration_us: u64,
    total_words: usize,
    approved_program: bool,
    approved_only: bool,
    clip: Option<String>,
    source_range: Option<Range>,
    offset: usize,
    limit: usize,
    min_overlap_us: u64,
    matched: usize,
    next_offset: Option<usize>,
    counts: Counts,
    rows: Vec<Diagnostic<'a>>,
}

impl Document {
    /// Finds zero-duration stamps and optionally positive word timing overlaps without editing.
    pub fn check_word_timing(
        &self,
        query: &WordTimingQuery,
    ) -> Result<WordTimingReport<'_>, String> {
        let recording = self.recording(&query.recording)?;
        let transcript = recording
            .transcript
            .as_ref()
            .ok_or("This recording has no saved transcript")?;
        let limit = query.limit.unwrap_or(DEFAULT_PAGE);
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(format!("Transcript timing page size must be 1–{MAX_PAGE}"));
        }
        let minimum = query.min_overlap_us.unwrap_or(DEFAULT_OVERLAP_US);
        if !(1..=MAX_OVERLAP_US).contains(&minimum) {
            return Err(format!(
                "Meaningful overlap threshold must be 1–{MAX_OVERLAP_US} µs"
            ));
        }
        let range =
            match (query.from_us, query.to_us) {
                (None, None) => None,
                (Some(start_us), Some(end_us))
                    if start_us < end_us && end_us <= recording.duration_us =>
                {
                    Some(Range { start_us, end_us })
                }
                _ => return Err(
                    "Give both source bounds of a positive half-open range within the recording"
                        .into(),
                ),
            };
        let program = self.resolve_episode_program()?;
        let clips: Vec<_> = program
            .iter()
            .flat_map(|program| &program.clips)
            .filter(|clip| {
                clip.clip.source.recording == recording.id
                    && query.clip.as_ref().is_none_or(|id| *id == clip.clip.id)
            })
            .collect();
        if query.clip.is_some() && clips.is_empty() {
            return Err("Choose an approved clip from this recording".into());
        }

        let mut words: Vec<_> = transcript
            .segments()
            .iter()
            .flat_map(|segment| segment.words.iter().map(|word| Entry { segment, word }))
            .collect();
        // Stable ordering keeps the native segment and word order at ties.
        words.sort_by_key(|entry| entry.word.start_us);
        let (mut matched, mut counts, mut rows) = (0, Counts::default(), Vec::new());
        let mut covering: Option<Entry<'_>> = None;
        for (index, entry) in words.iter().enumerate() {
            let word = entry.word;
            let is_zero = word.start_us == word.end_us;
            let overlap = covering.filter(|earlier| {
                !is_zero
                    && word
                        .end_us
                        .min(earlier.word.end_us)
                        .saturating_sub(word.start_us)
                        >= minimum
            });
            if !is_zero && covering.is_none_or(|earlier| word.end_us > earlier.word.end_us) {
                covering = Some(*entry);
            }
            let (kind, affected) = match (query.kind, is_zero, overlap) {
                (TimingKind::Zero | TimingKind::All, true, _) => (
                    TimingKind::Zero,
                    Range {
                        start_us: word.start_us,
                        end_us: word.end_us,
                    },
                ),
                (TimingKind::Overlap | TimingKind::All, false, Some(earlier)) => (
                    TimingKind::Overlap,
                    Range {
                        start_us: word.start_us,
                        end_us: word.end_us.min(earlier.word.end_us),
                    },
                ),
                _ => continue,
            };
            if range.is_some_and(|range| affected.intersect(range).is_none()) {
                continue;
            }
            let matching = || {
                clips.iter().filter_map(|clip| {
                    let range = Range {
                        start_us: clip.clip.source.start_us,
                        end_us: clip.clip.source.end_us,
                    };
                    affected.intersect(range).map(|clipped| (*clip, clipped))
                })
            };
            let occurrences = matching().count();
            if (query.approved_only || query.clip.is_some()) && occurrences == 0 {
                continue;
            }
            if is_zero {
                counts.zero += 1;
            } else {
                counts.overlap += 1;
            }
            counts.in_approved += usize::from(occurrences > 0);
            counts.approved_occurrences += occurrences;
            if matched >= query.offset && rows.len() < limit {
                rows.push(Diagnostic {
                    kind,
                    word,
                    segment: entry.segment.id,
                    segment_range: Range {
                        start_us: entry.segment.start_us,
                        end_us: entry.segment.end_us,
                    },
                    segment_excerpt: entry.segment.text.chars().take(180).collect(),
                    affected,
                    earlier: overlap.map(ContextWord::from),
                    before: words[index.saturating_sub(CONTEXT_WORDS)..index]
                        .iter()
                        .copied()
                        .map(ContextWord::from)
                        .collect(),
                    after: words[index + 1..(index + 1 + CONTEXT_WORDS).min(words.len())]
                        .iter()
                        .copied()
                        .map(ContextWord::from)
                        .collect(),
                    approved: matching()
                        .map(|(clip, source_range)| occurrence(clip, source_range))
                        .collect(),
                });
            }
            matched += 1;
        }
        let next = query.offset.saturating_add(rows.len());
        Ok(WordTimingReport {
            recording: &recording.id,
            kind: query.kind,
            duration_us: recording.duration_us,
            total_words: words.len(),
            approved_program: program.is_some(),
            approved_only: query.approved_only || query.clip.is_some(),
            clip: query.clip.clone(),
            source_range: range,
            offset: query.offset,
            limit,
            min_overlap_us: minimum,
            matched,
            next_offset: (next < matched).then_some(next),
            counts,
            rows,
        })
    }
}

fn occurrence(clip: &ResolvedEpisodeClip, source: Range) -> Occurrence {
    let origin = clip.clip.source.start_us;
    Occurrence {
        clip: clip.clip.id.clone(),
        source_range: source,
        clip_source_offset: Range {
            start_us: source.start_us - origin,
            end_us: source.end_us - origin,
        },
        episode_range: Range {
            start_us: audio_output_us(clip, source.start_us),
            end_us: audio_output_us(clip, source.end_us),
        },
        speed: clip.clip.speed.unwrap_or(RecordingRational {
            numerator: 1,
            denominator: 1,
        }),
    }
}
