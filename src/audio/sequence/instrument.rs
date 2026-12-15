use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::super::{Audio, WavPlacement, WavePool, pool::digest, wav::Wave};
use super::{Document, Sequence, Voice};

pub const BEAT_SAMPLE_MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_SECONDS: u32 = 10;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SamplePlayback {
    #[default]
    Gate,
    OneShot,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeatSampleOptions {
    pub name: String,
    pub root_key: u8,
    #[serde(default)]
    pub playback: SamplePlayback,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::audio) struct SampleSource {
    pub(in crate::audio) asset: String,
    pub(in crate::audio) sample_rate: u32,
    pub(in crate::audio) frames: u32,
    name: String,
    root_key: u8,
    playback: SamplePlayback,
}

impl SampleSource {
    pub(super) fn set_controls(&mut self, settings: BeatSampleOptions) {
        self.name = settings.name;
        self.root_key = settings.root_key;
        self.playback = settings.playback;
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !matches!(self.sample_rate, 44_100 | 48_000)
            || self.frames == 0
            || self.frames > self.sample_rate * MAX_SECONDS
            || self.root_key > 127
            || !super::super::pool::valid_digest(&self.asset)
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
        {
            return Err("beat sample requires a name of 1–128 UTF-8 bytes, a root key from 0 to 127 and up to 10 seconds of audio".into());
        }
        Ok(())
    }

    pub(super) fn step(&self, key: u8, rate: u32) -> f64 {
        f64::from(self.sample_rate) / f64::from(rate)
            * 2.0_f64.powf((f64::from(key) - f64::from(self.root_key)) / 12.0)
    }

    pub(super) fn end(&self, start: u32, gate: u32, clip: u32, key: u8, rate: u32) -> u32 {
        let duration = (f64::from(self.frames) / self.step(key, rate)).ceil() as u32;
        let limit = match self.playback {
            SamplePlayback::Gate => gate.min(clip),
            SamplePlayback::OneShot => clip,
        };
        start.saturating_add(duration).min(limit)
    }

    pub(in crate::audio) fn validate_asset(&self, wave: &Wave) -> Result<(), String> {
        if self.frames != wave.format.frames
            || self.sample_rate != wave.format.sample_rate
            || wave.bytes.len() > BEAT_SAMPLE_MAX_BYTES
        {
            return Err("beat sample does not match its WAV asset metadata or byte limit".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Oscillator {
    Sine,
    Triangle,
    Saw,
    Square,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Synth {
    pub(crate) waveform: Oscillator,
    pub(crate) attack_ms: f64,
    pub(crate) release_ms: f64,
    pub(crate) gain: f64,
}

impl Synth {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(0.0..=500.0).contains(&self.attack_ms)
            || !(0.0..=500.0).contains(&self.release_ms)
            || !(0.0..=1.0).contains(&self.gain)
        {
            return Err(
                "beat synth attack and release must be from 0 to 500 ms and gain from 0 to 1"
                    .into(),
            );
        }
        Ok(())
    }

    pub(super) fn sample(self, phase: f64, delta: f64, elapsed: f64, remaining: f64) -> f64 {
        let phase = phase.fract();
        let shape = if delta >= 0.45 {
            0.0
        } else {
            match self.waveform {
                Oscillator::Sine => (phase * TAU).sin(),
                Oscillator::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
                Oscillator::Saw => 2.0 * phase - 1.0 - poly_blep(phase, delta),
                Oscillator::Square => {
                    let base = if phase < 0.5 { 1.0 } else { -1.0 };
                    base + poly_blep(phase, delta) - poly_blep((phase + 0.5).fract(), delta)
                }
            }
        };
        let ramp = |seconds: f64, ms: f64| {
            if ms == 0.0 {
                1.0
            } else {
                (seconds * 1000.0 / ms).min(1.0)
            }
        };
        shape * self.gain * ramp(elapsed, self.attack_ms) * ramp(remaining, self.release_ms)
    }
}

// Correct the two samples around a sharp oscillator transition.
fn poly_blep(phase: f64, delta: f64) -> f64 {
    if phase < delta {
        let t = phase / delta;
        2.0 * t - t * t - 1.0
    } else if phase > 1.0 - delta {
        let t = (phase - 1.0) / delta;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Instrument {
    Sample { source: SampleSource },
    Synth { synth: Synth },
}

impl Instrument {
    pub(super) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Sample { source } => source.validate(),
            Self::Synth { synth } => synth.validate(),
        }
    }

    pub(super) fn sound(&self, pool: &WavePool, key: u8, rate: u32) -> Result<Sound, String> {
        Ok(match self {
            Self::Synth { synth } => Sound::Synth(*synth),
            Self::Sample { source } => Sound::Sample {
                wave: pool
                    .0
                    .get(&source.asset)
                    .ok_or("missing embedded beat sample")?
                    .clone(),
                step: source.step(key, rate),
            },
        })
    }
}

pub(super) enum Sound {
    BuiltIn,
    Synth(Synth),
    Sample { wave: Wave, step: f64 },
}

pub(super) fn sample(wave: &Wave, position: f64) -> [f64; 2] {
    let first = (position.floor() as u32).min(wave.format.frames - 1);
    let a = frame(wave, first);
    let b = if first + 1 == wave.format.frames {
        [0.0; 2]
    } else {
        frame(wave, first + 1)
    };
    let mix = position.fract();
    [a[0] + (b[0] - a[0]) * mix, a[1] + (b[1] - a[1]) * mix]
}

fn frame(wave: &Wave, index: u32) -> [f64; 2] {
    let raw = wave.samples(index, 1);
    let decode = wave.format.depth.decoder();
    let left = decode(raw);
    let right = if wave.format.channels == 1 {
        left
    } else {
        decode(&raw[wave.format.depth.sample_bytes()..])
    };
    [left, right]
}

/// A bounded local sampler input normalized and embedded with the project.
pub struct BeatSample {
    voice: Voice,
    source: SampleSource,
    wave: Wave,
}

impl BeatSample {
    pub(crate) fn new(
        bytes: &[u8],
        voice: &str,
        options: BeatSampleOptions,
    ) -> Result<Self, String> {
        if bytes.len() > BEAT_SAMPLE_MAX_BYTES {
            return Err("beat sample input exceeds 4 MiB".into());
        }
        let voice = Voice::parse(voice)?;
        let WavPlacement { wave, .. } = WavPlacement::detect(bytes, "beat-sample", 0)?;
        let source = SampleSource {
            asset: digest(&wave.bytes),
            frames: wave.format.frames,
            sample_rate: wave.format.sample_rate,
            name: options.name,
            root_key: options.root_key,
            playback: options.playback,
        };
        source.validate()?;
        source.validate_asset(&wave)?;
        Ok(Self {
            voice,
            source,
            wave,
        })
    }
}

impl Document {
    pub(crate) fn apply_beat_sample(&mut self, sample: BeatSample) -> Result<(), String> {
        let BeatSample {
            voice,
            source,
            wave,
        } = sample;
        let rate = self
            .audio
            .as_ref()
            .map_or(48_000, |audio| audio.sample_rate);
        let mut sequence = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.clone())
            .unwrap_or_default();
        sequence.end.take();
        let asset = source.asset.clone();
        sequence
            .instruments
            .insert(voice, Instrument::Sample { source });
        sequence.end(rate)?;
        self.audio_assets.0.entry(asset).or_insert(wave);
        self.audio.get_or_insert_with(|| Audio::new(rate)).sequence = Some(sequence);
        self.audio_assets = self.audio_assets.referenced_by(self.audio.as_ref())?;
        Ok(())
    }
}

impl Sequence {
    pub(in crate::audio) fn sample_sources(&self) -> impl Iterator<Item = &SampleSource> {
        self.instruments
            .values()
            .filter_map(|instrument| match instrument {
                Instrument::Sample { source } => Some(source),
                _ => None,
            })
    }
}
