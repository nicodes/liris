use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};

use super::super::{Audio, WavPlacement, WavePool, pool::digest, wav::Wave};
use super::{Document, Sequence, Voice, layers::LayeredInstrument};

/// Largest sample file. A project file holds up to 32 MiB with all its audio.
pub const BEAT_SAMPLE_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_SECONDS: u32 = 60;
const SAMPLE_MAX_ZONES: usize = 64;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SamplePlayback {
    #[default]
    Gate,
    OneShot,
}

pub(super) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn default_release() -> f64 {
    5.0
}

/// How a sample answers to a note. All times are milliseconds of the output,
/// except the start and the loop, which are positions in the sample.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BeatSampleOptions {
    pub name: String,
    pub root_key: u8,
    #[serde(default)]
    pub playback: SamplePlayback,
    #[serde(default, skip_serializing_if = "is_default")]
    pub tune_cents: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub gain_db: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub attack_ms: f64,
    /// Fall of 60 dB after the note.
    #[serde(default = "default_release")]
    pub release_ms: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub start_ms: f64,
    /// Repeats this part of the sample while the key is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_ms: Option<[f64; 2]>,
    /// First and last key of this zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<[u8; 2]>,
    /// Lowest and highest velocity of this zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocities: Option<[f64; 2]>,
}

impl BeatSampleOptions {
    /// Plays the complete sample, in tune at `root_key`.
    pub fn new(name: impl Into<String>, root_key: u8, playback: SamplePlayback) -> Self {
        Self {
            name: name.into(),
            root_key,
            playback,
            tune_cents: 0.0,
            gain_db: 0.0,
            attack_ms: 0.0,
            release_ms: default_release(),
            start_ms: 0.0,
            loop_ms: None,
            keys: None,
            velocities: None,
        }
    }

    /// It plays only some keys or velocities.
    fn is_zone(&self) -> bool {
        self.keys.is_some() || self.velocities.is_some()
    }

    /// A one-shot with a loop would never end, so its key ends it too.
    fn is_gated(&self) -> bool {
        self.playback == SamplePlayback::Gate || self.loop_ms.is_some()
    }

    fn plays(&self, key: u8, velocity: f64) -> bool {
        self.keys
            .is_none_or(|[low, high]| (low..=high).contains(&key))
            && self
                .velocities
                .is_none_or(|[low, high]| (low..=high).contains(&velocity))
    }

    fn validate(&self, seconds: f64) -> Result<(), String> {
        if self.root_key > 127
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
        {
            return Err(
                "beat sample requires a name of 1–128 UTF-8 bytes and a root key from 0 to 127"
                    .into(),
            );
        }
        let range = |name: &str, value: f64, low: f64, high: f64| {
            if (low..=high).contains(&value) {
                Ok(())
            } else {
                Err(format!("{name} is {value}, but must be {low} to {high}"))
            }
        };
        range("tune_cents", self.tune_cents, -1_200.0, 1_200.0)?;
        range("gain_db", self.gain_db, -96.0, 36.0)?;
        range("attack_ms", self.attack_ms, 0.0, 20_000.0)?;
        range("release_ms", self.release_ms, 0.0, 20_000.0)?;
        if !(0.0..seconds * 1000.0).contains(&self.start_ms) {
            return Err(format!(
                "start_ms is {}, but the sample has {:.0} ms",
                self.start_ms,
                seconds * 1000.0
            ));
        }
        if let Some([from, to]) = self.loop_ms
            && !(from >= 0.0 && to - from >= 1.0 && to <= seconds * 1000.0 + 1.0)
        {
            return Err(format!(
                "loop_ms needs a start and a later end within {:.0} ms",
                seconds * 1000.0
            ));
        }
        if self
            .keys
            .is_some_and(|[low, high]| low > high || high > 127)
            || self
                .velocities
                .is_some_and(|[low, high]| !(0.0 <= low && low <= high && high <= 1.0))
        {
            return Err(
                "a sample zone needs keys 0 to 127 and velocities 0 to 1, from low to high".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(in crate::audio) struct SampleSource {
    pub(in crate::audio) asset: String,
    pub(in crate::audio) sample_rate: u32,
    pub(in crate::audio) frames: u32,
    #[serde(flatten)]
    options: BeatSampleOptions,
}

impl SampleSource {
    pub(super) fn set_controls(&mut self, mut settings: BeatSampleOptions) -> Result<(), String> {
        if settings.keys.is_some() && settings.keys != self.options.keys
            || settings.velocities.is_some() && settings.velocities != self.options.velocities
        {
            return Err("Attach the sample file again to change its key or velocity range".into());
        }
        settings.keys = self.options.keys;
        settings.velocities = self.options.velocities;
        self.options = settings;
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !matches!(self.sample_rate, 44_100 | 48_000)
            || self.frames == 0
            || self.frames > self.sample_rate * MAX_SECONDS
            || !super::super::pool::valid_digest(&self.asset)
        {
            return Err(format!(
                "beat sample requires up to {MAX_SECONDS} seconds of audio at 44.1 or 48 kHz"
            ));
        }
        self.options
            .validate(f64::from(self.frames) / f64::from(self.sample_rate))
    }

    fn step(&self, key: f64, rate: u32) -> f64 {
        f64::from(self.sample_rate) / f64::from(rate)
            * 2.0_f64.powf(
                (key - f64::from(self.options.root_key) + self.options.tune_cents / 100.0) / 12.0,
            )
    }

    fn position(&self, ms: f64) -> f64 {
        ms / 1000.0 * f64::from(self.sample_rate)
    }

    /// Exclusive end of a note. A gated note ends with its release.
    fn end(&self, start: u32, gate: u32, clip: u32, key: f64, rate: u32) -> u32 {
        let duration = if self.options.loop_ms.is_some() {
            u32::MAX
        } else {
            let left = f64::from(self.frames) - self.position(self.options.start_ms);
            (left / self.step(key, rate)).ceil() as u32
        };
        let limit = if self.options.is_gated() {
            gate.saturating_add((self.options.release_ms / 1000.0 * f64::from(rate)) as u32)
        } else {
            clip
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
pub(super) fn poly_blep(phase: f64, delta: f64) -> f64 {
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
    Sample {
        /// Plays every note that no zone plays.
        source: SampleSource,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        zones: Vec<SampleSource>,
    },
    Synth {
        synth: Synth,
    },
    Layers {
        layers: LayeredInstrument,
    },
}

impl Instrument {
    pub(super) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Sample { source, zones } => {
                if zones.len() > SAMPLE_MAX_ZONES {
                    return Err(format!("a voice supports at most {SAMPLE_MAX_ZONES} zones"));
                }
                zones
                    .iter()
                    .chain([source])
                    .try_for_each(SampleSource::validate)
            }
            Self::Synth { synth } => synth.validate(),
            Self::Layers { layers } => layers.validate(),
        }
    }
}

/// The sample that plays a note.
pub(super) fn zone<'a>(
    source: &'a SampleSource,
    zones: &'a [SampleSource],
    key: u8,
    velocity: f64,
) -> &'a SampleSource {
    zones
        .iter()
        .find(|zone| zone.options.plays(key, velocity))
        .unwrap_or(source)
}

impl Instrument {
    /// Exclusive end of a note that starts at `start` and is held until `gate`.
    pub(super) fn end(
        &self,
        start: u32,
        gate: u32,
        clip: u32,
        note: &super::Note,
        rate: u32,
    ) -> u32 {
        match self {
            Self::Sample { source, zones } => zone(source, zones, note.key, note.velocity).end(
                start,
                gate,
                clip,
                note.pitch(),
                rate,
            ),
            Self::Synth { .. } => gate.min(clip),
            Self::Layers { layers } => {
                start.saturating_add(layers.sounding_frames(gate - start, rate))
            }
        }
    }
}

/// One sounding note of a sample. Each output frame depends only on its index.
pub(super) struct SampleVoice {
    wave: Wave,
    step: f64,
    start: f64,
    loop_at: Option<[f64; 2]>,
    gain: f64,
    attack: f64,
    /// First frame of the release, and its length.
    release: Option<[f64; 2]>,
}

impl SampleVoice {
    pub(super) fn new(
        source: &SampleSource,
        pool: &WavePool,
        key: f64,
        gate: u32,
        rate: u32,
    ) -> Result<Self, String> {
        let options = &source.options;
        let frames = |ms: f64| ms / 1000.0 * f64::from(rate);
        Ok(Self {
            wave: pool
                .0
                .get(&source.asset)
                .ok_or("missing embedded beat sample")?
                .clone(),
            step: source.step(key, rate),
            start: source.position(options.start_ms),
            loop_at: options
                .loop_ms
                .map(|ends| ends.map(|ms| source.position(ms).min(f64::from(source.frames)))),
            gain: 10.0_f64.powf(options.gain_db / 20.0),
            attack: frames(options.attack_ms),
            release: options
                .is_gated()
                .then(|| [f64::from(gate), frames(options.release_ms)]),
        })
    }

    pub(super) fn sample(&self, index: u32) -> [f64; 2] {
        let time = f64::from(index);
        let mut position = self.start + time * self.step;
        let mut value = None;
        if let Some([from, to]) = self.loop_at
            && position >= to
        {
            position = from + (position - from) % (to - from);
            // The frame before the end continues at the start of the loop.
            if position > to - 1.0 {
                let mix = position - (to - 1.0);
                let last = read(&self.wave, to - 1.0);
                let first = read(&self.wave, from);
                value = Some(std::array::from_fn(|side| {
                    last[side] + (first[side] - last[side]) * mix
                }));
            }
        }
        let mut level = self.gain;
        if time < self.attack {
            level *= time / self.attack;
        }
        if let Some([gate, length]) = self.release
            && time >= gate
        {
            level *= super::layers::release(time - gate, length);
        }
        value
            .unwrap_or_else(|| read(&self.wave, position))
            .map(|sample: f64| sample * level)
    }
}

fn read(wave: &Wave, position: f64) -> [f64; 2] {
    if position >= f64::from(wave.format.frames) {
        return [0.0; 2];
    }
    let first = position.floor() as u32;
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
            return Err("beat sample input exceeds 16 MiB".into());
        }
        let voice = Voice::parse(voice)?;
        let WavPlacement { wave, .. } = WavPlacement::detect(bytes, "beat-sample", 0)?;
        let source = SampleSource {
            asset: digest(&wave.bytes),
            frames: wave.format.frames,
            sample_rate: wave.format.sample_rate,
            options,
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
        match sequence.instruments.get_mut(&voice) {
            Some(Instrument::Sample {
                source: everything,
                zones,
            }) => {
                if !source.options.is_zone() {
                    *everything = source;
                } else if let Some(same) = zones.iter_mut().find(|zone| {
                    zone.options.keys == source.options.keys
                        && zone.options.velocities == source.options.velocities
                }) {
                    *same = source;
                } else {
                    zones.push(source);
                }
            }
            _ => {
                sequence.instruments.insert(
                    voice,
                    Instrument::Sample {
                        source,
                        zones: Vec::new(),
                    },
                );
            }
        }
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
            .flat_map(|instrument| match instrument {
                Instrument::Sample { source, zones } => {
                    zones.iter().chain([source]).collect::<Vec<_>>()
                }
                _ => Vec::new(),
            })
    }
}
