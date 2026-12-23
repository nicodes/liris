use serde::Serialize;

use super::super::{
    EPISODE_SAMPLE_RATE, EpisodeResolution, ResolvedEpisodeClip, SourceRange, graphics,
    timing::audio_output_us as movie_time,
};
use crate::{
    Document,
    recordings::{
        RecordingRational,
        transcript::{Segment, Word},
    },
};

pub(super) const MAX_CUES: usize = 4_000;
const LINE: usize = 42;
const MAX_CUE_US: u64 = 5_000_000;
const GAP_US: u64 = 1_000_000;

#[derive(Clone, Debug, Serialize)]
pub struct EpisodeCue {
    pub id: String,
    pub clip: String,
    pub source: SourceRange,
    pub start_us: u64,
    pub end_us: u64,
    pub text: String,
    pub speaker: Option<String>,
    pub estimated: bool,
}

pub(super) fn frame_us(frame: u32, clock: RecordingRational) -> u64 {
    (u128::from(frame) * u128::from(clock.denominator) * 1_000_000 / u128::from(clock.numerator))
        as u64
}

pub(super) fn sample_us(sample: u64) -> u64 {
    (u128::from(sample) * 1_000_000 / u128::from(EPISODE_SAMPLE_RATE)) as u64
}

pub(crate) fn frame_at_or_after(us: u64, clock: RecordingRational) -> u32 {
    (u128::from(us) * u128::from(clock.numerator))
        .div_ceil(1_000_000 * u128::from(clock.denominator)) as u32
}

fn layout(text: &str) -> String {
    let tokens = text.split_whitespace();
    let mut lines = vec![String::new()];
    for token in tokens {
        let line = lines.last_mut().expect("caption has a line");
        if !line.is_empty() && line.chars().count() + 1 + token.chars().count() <= LINE {
            line.push(' ');
            line.push_str(token);
        } else if line.is_empty() && token.chars().count() <= LINE {
            line.push_str(token);
        } else {
            let characters: Vec<_> = token.chars().collect();
            for part in characters.chunks(LINE) {
                lines.push(part.iter().collect());
            }
        }
    }
    lines
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn validate_text(text: &str) -> Result<(), String> {
    if text.is_empty()
        || text.len() > 400
        || text.lines().count() > 2
        || text
            .lines()
            .any(|line| line.trim().is_empty() || line.chars().count() > LINE)
        || text
            .chars()
            .any(|character| character != '\n' && character.is_control())
    {
        return Err("Enter one or two nonempty caption lines of up to 42 characters".into());
    }
    Ok(())
}

struct Captions<'a> {
    clip: &'a ResolvedEpisodeClip,
    clock: RecordingRational,
    cues: &'a mut Vec<EpisodeCue>,
}

impl Captions<'_> {
    fn add(
        &mut self,
        segment: &Segment,
        token: String,
        bounds: [u64; 2],
        text: String,
        estimated: bool,
    ) -> Result<(), String> {
        let [start, end] = bounds;
        let start_us =
            movie_time(self.clip, start).max(frame_us(self.clip.start_frame, self.clock));
        let end_us = movie_time(self.clip, end)
            .min(frame_us(self.clip.end_frame, self.clock))
            .min(sample_us(self.clip.end_sample));
        if start_us / 1000 >= end_us / 1000 || text.is_empty() {
            return Ok(());
        }
        validate_text(&text)?;
        if self.cues.len() == MAX_CUES {
            return Err("Approved episode exceeds 4,000 caption cues".into());
        }
        let id = format!("{}:{}:{token}", self.clip.clip.id, segment.id.0);
        self.cues.push(EpisodeCue {
            id,
            clip: self.clip.clip.id.clone(),
            source: SourceRange {
                recording: self.clip.clip.source.recording.clone(),
                start_us: start,
                end_us: end,
            },
            start_us,
            end_us,
            text,
            speaker: segment.speaker.clone(),
            estimated,
        });
        Ok(())
    }

    fn segment(&mut self, segment: &Segment) -> Result<(), String> {
        let (source_start, source_end) =
            (self.clip.clip.source.start_us, self.clip.clip.source.end_us);
        if segment.words.is_empty() {
            if segment.start_us >= source_start && segment.end_us <= source_end {
                let lines = layout(&segment.text);
                let lines: Vec<_> = lines.lines().collect();
                let parts = lines.len().div_ceil(2);
                for (index, lines) in lines.chunks(2).enumerate() {
                    let boundary = |n| {
                        segment.start_us
                            + ((u128::from(segment.end_us - segment.start_us) * n as u128)
                                / parts as u128) as u64
                    };
                    self.add(
                        segment,
                        format!("s{index}"),
                        [boundary(index), boundary(index + 1)],
                        lines.join("\n"),
                        parts > 1,
                    )?;
                }
            }
            return Ok(());
        }
        let mut group: Vec<&Word> = Vec::new();
        for word in segment.words.iter().filter(|word| {
            word.start_us >= source_start && word.start_us < source_end && word.end_us <= source_end
        }) {
            if let (Some(first), Some(last)) = (group.first(), group.last()) {
                let joined = group
                    .iter()
                    .map(|word| word.text.as_str())
                    .chain([word.text.as_str()])
                    .collect::<Vec<_>>()
                    .join(" ");
                if layout(&joined).lines().count() > 2
                    || movie_time(self.clip, word.end_us)
                        .saturating_sub(movie_time(self.clip, first.start_us))
                        > MAX_CUE_US
                    || movie_time(self.clip, word.start_us)
                        .saturating_sub(movie_time(self.clip, last.end_us))
                        > GAP_US
                {
                    self.words(segment, &group)?;
                    group.clear();
                }
            }
            group.push(word);
        }
        self.words(segment, &group)
    }

    fn words(&mut self, segment: &Segment, words: &[&Word]) -> Result<(), String> {
        let Some(first) = words.first() else {
            return Ok(());
        };
        let joined = words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let text = layout(&joined);
        let lines: Vec<_> = text.lines().collect();
        let parts = lines.len().div_ceil(2);
        let end_us = words
            .iter()
            .map(|word| word.end_us)
            .max()
            .unwrap_or(first.start_us);
        if first.start_us == end_us {
            return Ok(());
        }
        for (index, lines) in lines.chunks(2).enumerate() {
            let boundary = |n| {
                first.start_us
                    + ((u128::from(end_us - first.start_us) * n as u128) / parts as u128) as u64
            };
            let token = format!("w{}-{index}", first.id.0);
            self.add(
                segment,
                token,
                [boundary(index), boundary(index + 1)],
                lines.join("\n"),
                parts > 1,
            )?;
        }
        Ok(())
    }
}

/// Cues from the words of titles, lower thirds and callouts. Speech wins: a graphic
/// that is on the screen during a spoken cue gets no cue.
fn from_graphics(
    doc: &Document,
    resolution: &EpisodeResolution,
    spoken: &[EpisodeCue],
) -> Vec<EpisodeCue> {
    let mut shown = Vec::new();
    for item in doc.episode_graphics() {
        let Some(range) = graphics::inspect(doc, resolution, item, &[]).range else {
            continue;
        };
        let bounds = [range.start_frame, range.end_frame]
            .map(|frame| frame_us(frame.min(resolution.frame_count), resolution.clock));
        let free = spoken
            .iter()
            .all(|cue| cue.end_us <= bounds[0] || bounds[1] <= cue.start_us);
        let lines: Vec<_> = item
            .spec
            .content
            .words()
            .iter()
            .flat_map(|text| layout(text).lines().map(str::to_owned).collect::<Vec<_>>())
            .collect();
        if let Some(clip) = resolution.clip_at_frame(range.start_frame)
            && free
            && !lines.is_empty()
        {
            shown.push((bounds, clip, item.spec.id.as_str(), lines));
        }
    }
    shown.sort_by_key(|(bounds, ..)| *bounds);
    let mut cues = Vec::new();
    // Graphics that start together share the time until the next one starts.
    let starts: Vec<_> = shown.iter().map(|(bounds, ..)| bounds[0]).collect();
    for group in shown.chunk_by(|left, right| left.0[0] == right.0[0]) {
        let start = group[0].0[0];
        let next = starts[starts.partition_point(|other| *other <= start)..]
            .first()
            .copied()
            .unwrap_or(u64::MAX);
        let end = group.iter().map(|(bounds, ..)| bounds[1]).max();
        let end = end.unwrap_or(start).min(next);
        let parts: Vec<_> = group
            .iter()
            .flat_map(|(_, clip, id, lines)| {
                lines
                    .chunks(2)
                    .enumerate()
                    .map(move |(part, lines)| (*clip, *id, part, lines.join("\n")))
            })
            .collect();
        let boundary =
            |index: usize| start + (end - start) * index as u64 / parts.len().max(1) as u64;
        for (index, (clip, id, part, text)) in parts.iter().enumerate() {
            cues.push(EpisodeCue {
                id: format!("graphic:{id}:{part}"),
                clip: clip.clip.id.clone(),
                source: clip.clip.source.clone(),
                start_us: boundary(index),
                end_us: boundary(index + 1),
                text: text.clone(),
                speaker: None,
                estimated: parts.len() > 1,
            });
        }
    }
    cues
}

pub(super) fn generate(
    doc: &Document,
    resolution: &EpisodeResolution,
) -> Result<Vec<EpisodeCue>, String> {
    let mut cues = Vec::new();
    for clip in &resolution.clips {
        if let Some(transcript) = &doc.recording(&clip.clip.source.recording)?.transcript {
            let mut writer = Captions {
                clip,
                clock: resolution.clock,
                cues: &mut cues,
            };
            for segment in transcript
                .segments()
                .iter()
                .take_while(|segment| segment.start_us < clip.clip.source.end_us)
                .filter(|segment| segment.end_us > clip.clip.source.start_us)
            {
                writer.segment(segment)?;
            }
        }
    }
    if doc
        .episode
        .as_ref()
        .and_then(|episode| episode.publication.as_ref())
        .is_some_and(|state| state.captions_from_graphics)
    {
        let shown = from_graphics(doc, resolution, &cues);
        cues.extend(shown);
        if cues.len() > MAX_CUES {
            return Err("Approved episode exceeds 4,000 caption cues".into());
        }
    }
    cues.sort_by_key(|cue| (cue.start_us, cue.end_us));
    for index in 1..cues.len() {
        cues[index - 1].end_us = cues[index - 1].end_us.min(cues[index].start_us);
    }
    cues.retain(|cue| cue.start_us / 1000 < cue.end_us / 1000);
    Ok(cues)
}
