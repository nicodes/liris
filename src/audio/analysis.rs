//! Measures a mix, a mixer channel or a sound file for a listener without ears.
use super::{
    Audio, Document, decode_sound,
    meter::{Meter, lufs},
    mixer::{Render, RenderedChannel},
    sequence::{Clock, SEQUENCE_TICKS_PER_BAR, SEQUENCE_TICKS_PER_QUARTER},
};

mod events;
mod note;
mod picture;
mod report;
mod spectrum;
use events::{ClickFinder, Onset};
pub use note::{NoteTest, TestedNote};
use spectrum::{BandTrack, Pitch, THIRDS, Thirds};

/// Longest measured range. Samples stay in memory for the pitch measurement.
pub const ANALYSIS_MAX_SECONDS: u32 = 1_800;
const BLOCK: usize = 4_096;

/// A place in the program: seconds, or a bar and beat that count from one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimePoint {
    Seconds(f64),
    Bar { bar: u32, beat: f64 },
}

impl TimePoint {
    /// Reads `12.5`, `bar:9` or `bar:9:3`. The last part is the beat.
    pub fn parse(value: &str) -> Result<Self, String> {
        let error = || format!("{value:?} is not a time. Use seconds, bar:N or bar:N:BEAT");
        let Some(place) = value.strip_prefix("bar:") else {
            return value
                .parse()
                .ok()
                .filter(|seconds: &f64| (0.0..=1e6).contains(seconds))
                .map(Self::Seconds)
                .ok_or_else(error);
        };
        let (bar, beat) = place.split_once(':').unwrap_or((place, "1"));
        match (bar.parse(), beat.parse()) {
            (Ok(bar @ 1..=100_000), Ok(beat)) if (1.0..5.0).contains(&beat) => {
                Ok(Self::Bar { bar, beat })
            }
            _ => Err(error()),
        }
    }

    fn frame(self, rate: u32, clock: Option<&Clock>) -> Result<u32, String> {
        match self {
            Self::Seconds(seconds) => Ok((seconds * f64::from(rate)).round() as u32),
            Self::Bar { bar, beat } => {
                let clock = clock.ok_or("A bar needs a tempo. Add --bpm N, or use seconds")?;
                let ticks = (beat - 1.0) * f64::from(SEQUENCE_TICKS_PER_QUARTER);
                Ok(clock.sample(
                    (bar - 1) * SEQUENCE_TICKS_PER_BAR + ticks.round() as u32,
                    rate,
                ))
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AnalysisOptions {
    pub from: Option<TimePoint>,
    pub to: Option<TimePoint>,
    /// Measures one mixer channel in place of the mix.
    pub track: Option<String>,
    /// Beat grid for a file, or for a project without a tempo of its own.
    pub bpm: Option<f64>,
}

/// Running measurements of one signal.
struct Listener {
    meter: Meter,
    bands: BandTrack,
    clicks: ClickFinder,
}

impl Listener {
    fn new(rate: u32, from_silence: bool) -> Self {
        Self {
            meter: Meter::new(rate),
            bands: BandTrack::new(rate),
            clicks: ClickFinder::new(from_silence),
        }
    }

    fn push(&mut self, frame: [f64; 2]) {
        self.meter.frame(frame, 0);
        self.bands.push(frame);
        self.clicks.push(frame);
    }

    fn finish(&mut self) {
        self.bands.finish();
        self.clicks.finish();
    }
}

struct Channel {
    id: String,
    /// It is a source that reaches the master or a bus directly.
    source: bool,
    listener: Listener,
}

/// A written note or clip start.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hit {
    pub(super) frame: u32,
    /// Sounding frames, with the release.
    pub(super) length: u32,
    /// Frames until the end of the written note.
    pub(super) held: u32,
    pub(super) key: Option<u8>,
}

/// One row of the tables: some whole bars, or some whole seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Section {
    from: usize,
    to: usize,
    bar: Option<u32>,
}

/// Finished measurements. Sample positions count from the start of the range.
pub struct Analysis {
    rate: u32,
    start: u32,
    frames: Vec<[f32; 2]>,
    /// The range reaches the end of the program.
    whole_end: bool,
    listener: Listener,
    channels: Vec<Channel>,
    clock: Option<Clock>,
    hits: Vec<Hit>,
    onsets: Vec<Onset>,
    blocks: Vec<f64>,
    from_project: bool,
}

impl Document {
    /// Renders the saved mix one time and measures it with all its channels.
    pub fn analyze_audio(&self, options: &AnalysisOptions) -> Result<Analysis, String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let rate = audio.sample_rate;
        let clock = match (&audio.sequence, options.bpm) {
            (_, Some(bpm)) => Some(Clock::new(bpm, &[])?),
            (Some(sequence), None) => Some(sequence.clock(rate)?.clone()),
            (None, None) => None,
        };
        let place = |point: Option<TimePoint>| {
            point
                .map(|point| point.frame(rate, clock.as_ref()))
                .transpose()
        };
        let (_, program_end) = audio.bounce_range(None, None)?;
        let from = place(options.from)?;
        let to = place(options.to)?.unwrap_or(program_end);
        if from.is_some_and(|from| from >= to) {
            return Err(empty_range(program_end, rate, "sound"));
        }
        let (start, end) = audio.bounce_range(from, Some(to))?;
        check_length(end - start, rate)?;

        let mut render = Render::with_channels(self, audio, start, end, None)?;
        let ids = render.channels().to_vec();
        let selected = options
            .track
            .as_ref()
            .map(|track| {
                ids.iter()
                    .position(|channel| channel.id == *track)
                    .ok_or_else(|| unknown_track(track, &ids))
            })
            .transpose()?;
        let mut mix = Listener::new(rate, start == 0);
        let mut channels: Vec<Channel> = ids
            .iter()
            .filter(|_| selected.is_none())
            .map(|channel| Channel {
                id: channel.id.clone(),
                source: channel.connected && !channel.id.starts_with("bus:"),
                listener: Listener::new(rate, start == 0),
            })
            .collect();
        let mut frames = Vec::with_capacity((end - start) as usize);
        let mut buffer = vec![[0.0; 2]; BLOCK];
        let mut solo = vec![[0.0; 2]; BLOCK];
        for at in (render.start..end).step_by(BLOCK) {
            let buffer = &mut buffer[..((end - at) as usize).min(BLOCK)];
            let skip = start.saturating_sub(at) as usize;
            solo.fill([0.0; 2]);
            render.block_tapped(at, buffer, |channel, offset, frame| {
                if selected == Some(channel) {
                    solo[offset] = frame;
                } else if offset >= skip
                    && let Some(channel) = channels.get_mut(channel)
                {
                    channel.listener.push(frame);
                }
            });
            let heard = if selected.is_some() { &solo } else { &*buffer };
            for frame in heard[..buffer.len()].iter().skip(skip) {
                mix.push(*frame);
                frames.push(frame.map(|sample| sample as f32));
            }
        }
        let beats = options
            .track
            .as_ref()
            .and_then(|track| track.strip_prefix("beats:")?.parse::<u32>().ok());
        let hits = audio
            .written_hits(rate, |track| {
                options.track.is_none()
                    || beats.and_then(|beats| beats.checked_sub(1)) == Some(track)
            })?
            .into_iter()
            .filter(|hit| hit.frame < end && hit.frame + hit.length > start)
            .collect();
        for channel in &mut channels {
            channel.listener.finish();
        }
        Ok(Analysis::finish(Analysis {
            rate,
            start,
            whole_end: end >= program_end,
            frames,
            listener: mix,
            channels,
            clock,
            hits,
            onsets: Vec::new(),
            blocks: Vec::new(),
            from_project: true,
        }))
    }
}

impl Audio {
    /// Starts of audible notes, and of clips if every channel is selected.
    fn written_hits(&self, rate: u32, includes: impl Fn(u32) -> bool) -> Result<Vec<Hit>, String> {
        let mut hits = match &self.sequence {
            Some(sequence) => sequence.written_hits(rate, |track| {
                includes(track) && self.mixer.hears_beats(track)
            })?,
            None => Vec::new(),
        };
        if includes(u32::MAX) {
            hits.extend(
                self.clips
                    .iter()
                    .filter(|clip| !clip.muted)
                    .map(|clip| Hit {
                        frame: clip.start,
                        length: clip.length,
                        held: clip.length,
                        key: None,
                    }),
            );
        }
        hits.sort_by_key(|hit| hit.frame);
        Ok(hits)
    }
}

fn unknown_track(track: &str, ids: &[RenderedChannel]) -> String {
    let known: Vec<_> = ids.iter().map(|channel| channel.id.as_str()).collect();
    format!(
        "Track {track:?} has no sound in this range. Tracks with sound: {}",
        known.join(", ")
    )
}

fn empty_range(end: u32, rate: u32, what: &str) -> String {
    format!(
        "The range is empty. The {what} ends at {:.3} seconds, and --from must be before --to",
        f64::from(end) / f64::from(rate)
    )
}

fn check_length(frames: u32, rate: u32) -> Result<(), String> {
    if frames / rate > ANALYSIS_MAX_SECONDS {
        return Err(format!(
            "Analysis covers at most {ANALYSIS_MAX_SECONDS} seconds. Choose a range with --from and --to"
        ));
    }
    Ok(())
}

impl Analysis {
    /// Measures a WAV, AIFF or FLAC file.
    pub fn of_sound(bytes: &[u8], options: &AnalysisOptions) -> Result<Self, String> {
        if options.track.is_some() {
            return Err("--track needs a Liris project. A sound file has no tracks".into());
        }
        let (format, samples) = decode_sound(bytes)?;
        let rate = format.sample_rate;
        let clock = options.bpm.map(|bpm| Clock::new(bpm, &[])).transpose()?;
        let place = |point: Option<TimePoint>| {
            point
                .map(|point| point.frame(rate, clock.as_ref()))
                .transpose()
        };
        let start = place(options.from)?.unwrap_or(0);
        let end = place(options.to)?
            .unwrap_or(format.frames)
            .min(format.frames);
        if start >= end {
            return Err(empty_range(format.frames, rate, "file"));
        }
        check_length(end - start, rate)?;
        let mut listener = Listener::new(rate, start == 0);
        let size = format.depth.sample_bytes();
        let decode = format.depth.decoder();
        let stride = format.stride();
        let frames = samples[start as usize * stride..end as usize * stride]
            .chunks_exact(stride)
            .map(|frame| {
                let left = decode(frame);
                let right = if format.channels == 1 {
                    left
                } else {
                    decode(&frame[size..])
                };
                listener.push([left, right]);
                [left as f32, right as f32]
            })
            .collect();
        Ok(Self::finish(Self {
            rate,
            start,
            frames,
            whole_end: end == format.frames,
            listener,
            channels: Vec::new(),
            clock,
            hits: Vec::new(),
            onsets: Vec::new(),
            blocks: Vec::new(),
            from_project: false,
        }))
    }

    fn finish(mut self) -> Self {
        self.listener.finish();
        self.onsets = events::onsets(&self.frames, self.rate);
        self.blocks = events::power_blocks(&self.frames, self.rate);
        self
    }

    fn seconds(&self, frame: usize) -> f64 {
        (f64::from(self.start) + frame as f64) / f64::from(self.rate)
    }

    /// Bar and beat of a sample position. Both count from one.
    fn bar_beat(&self, frame: usize) -> Option<(u32, f64)> {
        let clock = self.clock.as_ref()?;
        let tick = clock.tick(self.start + frame as u32, self.rate);
        Some((
            tick / SEQUENCE_TICKS_PER_BAR + 1,
            f64::from(tick % SEQUENCE_TICKS_PER_BAR) / f64::from(SEQUENCE_TICKS_PER_QUARTER) + 1.0,
        ))
    }

    /// Divides the range into at most `rows` parts with whole bars or seconds.
    fn sections(&self, rows: usize) -> Vec<Section> {
        let mut size = 1;
        loop {
            let sections = self.sections_of(size, rows);
            if sections.len() <= rows {
                return sections;
            }
            size *= 2;
        }
    }

    fn sections_of(&self, size: u32, rows: usize) -> Vec<Section> {
        let length = self.frames.len();
        let mut sections = Vec::new();
        let mut from = 0;
        let mut index = self.bar_beat(0).map_or(0, |(bar, _)| (bar - 1) / size);
        while from < length && sections.len() <= rows {
            let boundary = match &self.clock {
                Some(clock) => {
                    (clock.sample((index + 1) * size * SEQUENCE_TICKS_PER_BAR, self.rate)
                        - self.start) as usize
                }
                None => ((index + 1) * size * self.rate) as usize,
            };
            // A remainder below a tenth of a second belongs to the last row.
            let to = if length.saturating_sub(boundary) < self.rate as usize / 10 {
                length
            } else {
                boundary
            };
            sections.push(Section {
                from,
                to,
                bar: self.clock.is_some().then_some(index * size + 1),
            });
            from = to;
            index += 1;
        }
        sections
    }

    fn section_lufs(&self, listener: &Listener, section: Section) -> Option<f64> {
        let step = self.rate as usize / super::meter::STEPS_PER_SECOND as usize;
        let from = (section.from + step / 2) / step;
        let count = ((section.to + step / 2) / step).saturating_sub(from).max(1);
        let powers: Vec<f64> = listener
            .meter
            .step_powers()
            .skip(from)
            .take(count)
            .collect();
        lufs(powers.iter().sum::<f64>() / powers.len().max(1) as f64).filter(|level| *level > -90.0)
    }

    fn tones(&self, section: Section) -> Vec<Pitch> {
        spectrum::tones(&self.frames[section.from..section.to], self.rate, 5_000.0)
    }

    /// Written notes without a tone at their pitch or at the next two overtones.
    fn missing_notes(&self, section: Section, tones: &[Pitch]) -> Vec<i32> {
        let from = self.start + section.from as u32;
        let to = self.start + section.to as u32;
        let shortest = self.rate / 10;
        let mut missing: Vec<i32> = self
            .hits
            .iter()
            .filter(|hit| {
                // The release of an earlier note can be too quiet to find.
                let until = if hit.frame >= from {
                    hit.length
                } else {
                    hit.held
                };
                (hit.frame + until).min(to) > hit.frame.max(from) + shortest
            })
            .filter_map(|hit| hit.key.map(i32::from))
            .filter(|&key| {
                !tones.iter().any(|tone| {
                    [0.0, 12.0, 19.02]
                        .iter()
                        .any(|partial| (tone.key() - f64::from(key) - partial).abs() < 0.4)
                })
            })
            .collect();
        missing.sort_unstable();
        missing.dedup();
        missing
    }

    /// Finds passages in which louder tracks cover almost all of a track.
    fn masking(&self, sections: &[Section]) -> Vec<Masked> {
        /// A tone stays audible until its band is about 6 dB below the others.
        const AUDIBLE: f64 = 0.25;
        const HIDDEN_SHARE: f64 = 0.75;
        let weights = spectrum::third_weights(self.rate);
        let sources: Vec<&Channel> = self
            .channels
            .iter()
            .filter(|channel| channel.source)
            .collect();
        let mut found: Vec<Masked> = Vec::new();
        for (row, section) in sections.iter().enumerate() {
            let hops =
                spectrum::hop_range(section.from, section.to, self.listener.bands.hops.len());
            for (index, channel) in sources.iter().enumerate() {
                let level = self.section_lufs(&channel.listener, *section);
                // A tail far below the usual level of its track is not missed.
                let usual = channel.listener.meter.report(0.0, 0.0).integrated_lufs;
                if !level
                    .zip(usual)
                    .is_some_and(|(level, usual)| level > -65.0 && level > usual - 15.0)
                {
                    continue;
                }
                let (mut total, mut hidden, mut deficit) = (0.0, 0.0, 0.0);
                let mut blame = vec![0.0; sources.len()];
                for hop in hops.clone() {
                    let own = &channel.listener.bands.hops[hop];
                    for third in 0..THIRDS {
                        let power = f64::from(own[third]);
                        let weighted = power * weights[third];
                        let others: f64 = sources
                            .iter()
                            .enumerate()
                            .filter(|(other, _)| *other != index)
                            .map(|(_, other)| f64::from(other.listener.bands.hops[hop][third]))
                            .sum();
                        total += weighted;
                        if power > 0.0 && power < others * AUDIBLE {
                            hidden += weighted;
                            deficit += weighted * 10.0 * (others / power).log10();
                            for (other, share) in blame.iter_mut().enumerate() {
                                if other != index {
                                    *share += weighted
                                        * f64::from(sources[other].listener.bands.hops[hop][third])
                                        / others;
                                }
                            }
                        }
                    }
                }
                if hidden < HIDDEN_SHARE * total || total == 0.0 {
                    continue;
                }
                let by = blame
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .map_or(index, |(other, _)| other);
                let db = deficit / hidden;
                if let Some(last) = found.iter_mut().find(|masked| {
                    masked.track == channel.id
                        && masked.by == sources[by].id
                        && masked.rows.end == row
                }) {
                    let count = last.rows.len() as f64;
                    last.db = (last.db * count + db) / (count + 1.0);
                    last.rows.end = row + 1;
                } else {
                    found.push(Masked {
                        track: channel.id.clone(),
                        by: sources[by].id.clone(),
                        rows: row..row + 1,
                        db,
                    });
                }
            }
        }
        found.sort_by_key(|masked| std::cmp::Reverse(masked.rows.len()));
        found
    }

    fn mean_bands(&self, listener: &Listener, section: Section) -> Thirds {
        listener.bands.mean(section.from, section.to)
    }

    fn whole(&self) -> Section {
        Section {
            from: 0,
            to: self.frames.len(),
            bar: None,
        }
    }
}

#[derive(Debug)]
struct Masked {
    track: String,
    by: String,
    rows: std::ops::Range<usize>,
    db: f64,
}

#[cfg(test)]
mod tests;
