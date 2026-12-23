//! Procedural instrument voices. Oscillators and noise are indexed by absolute
//! time within a note so mixing any excerpt yields the same source samples.

use std::f64::consts::{FRAC_PI_4, SQRT_2, TAU};

use super::super::WavePool;
use super::{Instrument, Note, Voice, instrument, layers::LayerVoice};

enum Sound {
    BuiltIn,
    Synth(instrument::Synth),
    Sample(instrument::SampleVoice),
    Layers(Box<LayerVoice>),
}

pub(super) struct Event {
    start: u32,
    end: u32,
    duration: u32,
    voice: Voice,
    pitch: f64,
    pan: [f64; 2],
    sample_period: f64,
    seed: u64,
    sound: Sound,
    color: Option<Color>,
}

/// Makes one note brighter or duller with a high shelf.
struct Color {
    next: u32,
    turns: [f64; 5],
    past: [[f64; 2]; 2],
}

impl Color {
    /// Middle of the slope. The full change is about two octaves above it.
    const HZ: f64 = 2_000.0;
    const RANGE_DB: f64 = 24.0;

    fn new(brightness: f64, rate: u32) -> Self {
        let a = 10.0_f64.powf(brightness * Self::RANGE_DB / 40.0);
        let (sin, cos) = (TAU * Self::HZ / f64::from(rate)).sin_cos();
        let bend = a.sqrt() * sin * SQRT_2;
        let (up, down) = (a + 1.0, a - 1.0);
        let scale = 1.0 / (up - down * cos + bend);
        Self {
            next: 0,
            turns: [
                a * (up + down * cos + bend) * scale,
                -2.0 * a * (down + up * cos) * scale,
                a * (up + down * cos - bend) * scale,
                2.0 * (down - up * cos) * scale,
                (up - down * cos - bend) * scale,
            ],
            past: [[0.0; 2]; 2],
        }
    }

    fn frame(&mut self, input: [f64; 2]) -> [f64; 2] {
        self.next += 1;
        let [b0, b1, b2, a1, a2] = self.turns;
        std::array::from_fn(|side| {
            let past = &mut self.past[side];
            let output = b0 * input[side] + past[0];
            *past = [
                b1 * input[side] - a1 * output + past[1],
                b2 * input[side] - a2 * output,
            ];
            output
        })
    }
}

impl Event {
    pub(super) fn new(
        start: u32,
        end: u32,
        gate_end: u32,
        note: &Note,
        rate: u32,
        sound: Option<&Instrument>,
        pool: &WavePool,
    ) -> Result<Self, String> {
        let (right, left) = match note.pan {
            -1.0 => (0.0, 1.0),
            1.0 => (1.0, 0.0),
            pan => ((1.0 + pan) * FRAC_PI_4).sin_cos(),
        };
        let seed = name_hash(&note.id) ^ note.voice.seed().wrapping_mul(0x9e3779b97f4a7c15);
        let sound = match sound {
            None => Sound::BuiltIn,
            Some(Instrument::Synth { synth }) => Sound::Synth(*synth),
            Some(Instrument::Sample { source, zones }) => {
                let zone = instrument::zone(source, zones, note.key, note.velocity);
                Sound::Sample(instrument::SampleVoice::new(
                    zone,
                    pool,
                    note.pitch(),
                    gate_end - start,
                    rate,
                )?)
            }
            Some(Instrument::Layers { layers }) => Sound::Layers(Box::new(LayerVoice::new(
                layers,
                note.pitch(),
                note.velocity,
                gate_end - start,
                seed,
                rate,
            ))),
        };
        Ok(Self {
            start,
            end,
            duration: if matches!(sound, Sound::BuiltIn) {
                gate_end - start
            } else {
                end - start
            },
            voice: note.voice,
            pitch: 440.0 * 2.0_f64.powf((note.pitch() - 69.0) / 12.0),
            pan: [left * note.velocity, right * note.velocity],
            sample_period: f64::from(rate).recip(),
            seed,
            sound,
            color: (note.brightness != 0.0).then(|| Color::new(note.brightness, rate)),
        })
    }

    fn sample(&mut self, index: u32) -> [f64; 2] {
        let Some(mut color) = self.color.take() else {
            return self.plain(index);
        };
        while color.next < index {
            let early = self.plain(color.next);
            color.frame(early);
        }
        let value = self.plain(index);
        let value = color.frame(value);
        self.color = Some(color);
        value
    }

    fn plain(&mut self, index: u32) -> [f64; 2] {
        match &mut self.sound {
            Sound::BuiltIn => [self.built_in(index); 2],
            Sound::Synth(config) => {
                let elapsed = f64::from(index) * self.sample_period;
                let remaining = f64::from(self.duration - index - 1) * self.sample_period;
                [config.sample(
                    elapsed * self.pitch,
                    self.pitch * self.sample_period,
                    elapsed,
                    remaining,
                ); 2]
            }
            Sound::Sample(voice) => voice.sample(index),
            Sound::Layers(voice) => voice.sample(index),
        }
    }

    fn built_in(&self, index: u32) -> f64 {
        let t = f64::from(index) * self.sample_period;
        let remaining = f64::from(self.duration - index - 1) * self.sample_period;
        let wave = |cycles: f64| (cycles * TAU).sin();
        let attack = |seconds: f64| (t / seconds).min(1.0);
        let release = |seconds: f64| (remaining / seconds).min(1.0);
        let noise = || white_noise(self.seed, index);
        let phase = t * self.pitch;
        match self.voice {
            Voice::Kick => {
                let pitch_sweep = 3.6 * -(-44.0 * t).exp_m1();
                0.82 * wave(48.0 * t + pitch_sweep)
                    * (-15.0 * t).exp()
                    * attack(0.001)
                    * release(0.012)
            }
            Voice::Snare => {
                let body = 0.24 * wave(172.0 * t) * (-32.0 * t).exp();
                let wire = 0.52 * noise() * (-20.0 * t).exp();
                (body + wire) * attack(0.001) * release(0.009)
            }
            Voice::Hat => {
                let bright = 0.5 * (noise() - white_noise(self.seed, index.wrapping_sub(1)));
                0.37 * bright * (-52.0 * t).exp() * attack(0.0008) * release(0.008)
            }
            Voice::Bass => {
                let overtone = if self.pitch * 2.0 * self.sample_period < 0.45 {
                    0.27 * wave(phase * 2.0)
                } else {
                    0.0
                };
                0.53 * (wave(phase) + overtone) * attack(0.004) * release(0.016)
            }
            Voice::Keys => {
                let overtone = if self.pitch * 3.0 * self.sample_period < 0.45 {
                    0.16 * wave(phase * 3.0) * (-4.0 * t).exp()
                } else {
                    0.0
                };
                (0.46 * wave(phase) + overtone) * (-1.7 * t).exp() * attack(0.006) * release(0.022)
            }
            // A project cannot name a voice without an instrument.
            Voice::Named(_) => 0.0,
        }
    }
}

pub(super) fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

pub(super) fn white_noise(seed: u64, index: u32) -> f64 {
    let mut value = seed.wrapping_add(u64::from(index).wrapping_mul(0x9e3779b97f4a7c15));
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    f64::from(((value ^ (value >> 31)) >> 32) as u32) * (2.0 / f64::from(u32::MAX)) - 1.0
}

pub(in crate::audio) struct PatternMixer {
    events: Vec<Event>,
    cursor: usize,
    active: Vec<usize>,
}

impl PatternMixer {
    pub(in crate::audio) fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub(in crate::audio) fn last_frame(&self) -> u32 {
        self.events.iter().map(|event| event.end).max().unwrap_or(0)
    }

    pub(super) fn new(mut events: Vec<Event>) -> Self {
        events.sort_by_key(|event| event.start);
        Self {
            events,
            cursor: 0,
            active: Vec::new(),
        }
    }

    pub(in crate::audio) fn mix(&mut self, block: u32, frames: &mut [[f64; 2]]) {
        let end = block + frames.len() as u32;
        self.active.retain(|&index| self.events[index].end > block);
        while let Some(event) = self.events.get(self.cursor) {
            if event.start >= end {
                break;
            }
            if event.end > block {
                self.active.push(self.cursor);
            }
            self.cursor += 1;
        }
        for index in &self.active {
            let event = &mut self.events[*index];
            let start = block.max(event.start);
            let end = end.min(event.end);
            let destination = &mut frames[(start - block) as usize..(end - block) as usize];
            for (index, output) in destination.iter_mut().enumerate() {
                let value = event.sample(start - event.start + index as u32);
                output[0] += value[0] * event.pan[0];
                output[1] += value[1] * event.pan[1];
            }
        }
    }
}
