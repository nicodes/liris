use crate::{Document, episode::EPISODE_SAMPLE_RATE};

use super::{AUDIO_MAX_END, flac::BLOCK, mixer::Render, stems::StemSource};

/// Whether the project has any sound of its own, next to its recordings.
pub(crate) fn has_sound(document: &Document) -> bool {
    document
        .audio
        .as_ref()
        .is_some_and(|audio| !audio.clips.is_empty() || audio.sequence.is_some())
}

pub(crate) struct EpisodeBed<'a> {
    renderer: Render<'a>,
    rate: u32,
    end: u32,
    start: u32,
    next: u32,
    previous_last: [f64; 2],
    buffer: Vec<[f64; 2]>,
}

impl<'a> EpisodeBed<'a> {
    /// One track, or without a track the full mix of the project.
    pub(crate) fn new(
        document: &'a Document,
        track: Option<&str>,
        first: u64,
        duration: u64,
    ) -> Result<Self, String> {
        let audio = document
            .audio
            .as_ref()
            .ok_or("Add an Audio track for this episode bed")?;
        if let Some(track) = track
            && !document
                .audio_mix_routes()?
                .iter()
                .any(|route| route.id == track)
        {
            return Err(format!("Audio track {track:?} is unavailable"));
        }
        let rate = audio.sample_rate;
        let end = ((u128::from(duration) * u128::from(rate))
            .div_ceil(u128::from(EPISODE_SAMPLE_RATE))
            + 2)
        .min(u128::from(AUDIO_MAX_END)) as u32;
        let start = ((u128::from(first) * u128::from(rate)) / u128::from(EPISODE_SAMPLE_RATE))
            .min(u128::from(end.saturating_sub(1))) as u32;
        let renderer = Render::new(
            document,
            audio,
            start,
            end,
            track.map(StemSource::AudioTrack),
        )?
        .ok_or("Cannot isolate this episode Audio track")?;
        let render_start = renderer.start;
        Ok(Self {
            renderer,
            rate,
            end,
            start: render_start,
            next: render_start,
            previous_last: [0.0; 2],
            buffer: vec![[0.0; 2]; BLOCK as usize],
        })
    }

    pub(crate) fn sample(&mut self, position: u64) -> [f64; 2] {
        let scaled = u128::from(position) * u128::from(self.rate);
        let clock = u128::from(EPISODE_SAMPLE_RATE);
        let index = scaled / clock;
        if index >= u128::from(self.end) {
            return [0.0; 2];
        }
        let index = index as u32;
        let blend = (scaled % clock) as f64 / f64::from(EPISODE_SAMPLE_RATE);
        let left = self.native(index);
        if blend == 0.0 {
            return left;
        }
        let right = self.native(index + 1);
        [
            (right[0] - left[0]).mul_add(blend, left[0]),
            (right[1] - left[1]).mul_add(blend, left[1]),
        ]
    }

    fn native(&mut self, index: u32) -> [f64; 2] {
        if index >= self.end {
            return [0.0; 2];
        }
        if index < self.start {
            return self.previous_last;
        }
        while index >= self.next {
            if self.next > self.start {
                self.previous_last = self.buffer[(self.next - self.start - 1) as usize];
            }
            self.start = self.next;
            self.next = (self.start + BLOCK).min(self.end);
            self.renderer.block(
                self.start,
                &mut self.buffer[..(self.next - self.start) as usize],
            );
        }
        self.buffer[(index - self.start) as usize]
    }
}
