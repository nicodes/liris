//! An instrument from layers of waves and noise, written as one JSON value.
//!
//! Every fall in this file has one meaning: the time in which a level or an
//! offset falls by 60 dB, which is one thousandth of its start.
use std::f64::consts::{FRAC_PI_4, PI, SQRT_2, TAU};

use serde::{Deserialize, Serialize};

use super::{instrument::poly_blep, synth::white_noise};

pub const INSTRUMENT_MAX_LAYERS: usize = 32;
/// Ringing stops when each layer is this much below its start.
const SILENT_DB: f64 = 90.0;
const LONGEST_SECONDS: f64 = 60.0;
const MAX_FADE_MS: f64 = 20_000.0;
/// Fall of 60 dB as a natural exponent.
const FALL: f64 = 6.907_755_278_982_137;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Wave {
    Sine,
    Triangle,
    Saw,
    Square,
    Noise,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn one() -> f64 {
    1.0
}

fn is_one(value: &f64) -> bool {
    *value == 1.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    wave: Wave,
    /// Frequency as a multiple of the note.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    ratio: f64,
    /// Fixed frequency that ignores the note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hz: Option<f64>,
    #[serde(default, skip_serializing_if = "is_default")]
    cents: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    db: f64,
    /// Seconds to fall 60 dB. Without it, the layer holds its level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t60: Option<f64>,
    #[serde(default, skip_serializing_if = "is_default")]
    attack_ms: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pan: f64,
    /// Low and high edge of a noise layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    band_hz: Option<[f64; 2]>,
    /// Extra loss at velocity 0, in proportion for the velocities between.
    #[serde(default, skip_serializing_if = "is_default")]
    soft_db: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Amp {
    attack_ms: f64,
    decay_ms: f64,
    sustain_db: f64,
    release_ms: f64,
    /// Sounds until the layers are silent. The length of the note has no effect.
    #[serde(skip_serializing_if = "is_default")]
    ring: bool,
}

impl Default for Amp {
    fn default() -> Self {
        Self {
            attack_ms: 2.0,
            decay_ms: 0.0,
            sustain_db: 0.0,
            release_ms: 30.0,
            ring: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PitchFall {
    semitones: f64,
    decay_ms: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Vibrato {
    hz: f64,
    cents: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    delay_ms: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum FilterKind {
    Lowpass,
    Highpass,
    Bandpass,
}

fn flat_q() -> f64 {
    SQRT_2 / 2.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FilterSettings {
    #[serde(rename = "type")]
    kind: FilterKind,
    hz: f64,
    #[serde(default = "flat_q")]
    q: f64,
    /// The cutoff starts this much higher, and falls back in `decay_ms`.
    #[serde(default, skip_serializing_if = "is_default")]
    semitones: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    attack_ms: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    decay_ms: f64,
    /// One moves the cutoff with the key. Middle C keeps the written cutoff.
    #[serde(default, skip_serializing_if = "is_default")]
    follow: f64,
    /// The cutoff is this much lower at velocity 0.
    #[serde(default, skip_serializing_if = "is_default")]
    soft_semitones: f64,
}

/// A complete instrument. It has no state and no samples of its own.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayeredInstrument {
    layers: Vec<Layer>,
    #[serde(default, skip_serializing_if = "is_default")]
    gain_db: f64,
    #[serde(default)]
    amp: Amp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pitch: Option<PitchFall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vibrato: Option<Vibrato>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter: Option<FilterSettings>,
}

fn within(name: &str, value: f64, low: f64, high: f64) -> Result<(), String> {
    if (low..=high).contains(&value) {
        Ok(())
    } else {
        Err(format!("{name} is {value}, but must be {low} to {high}"))
    }
}

fn gain(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

/// Level after the end of a note: a fall of 60 dB over `length` frames.
pub(super) fn release(time: f64, length: f64) -> f64 {
    // The straight line ends the last thousandth without a step.
    let share = time / length.max(1.0);
    (-FALL * share).exp() * (1.0 - share).max(0.0)
}

impl LayeredInstrument {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !(1..=INSTRUMENT_MAX_LAYERS).contains(&self.layers.len()) {
            return Err(format!(
                "an instrument needs 1 to {INSTRUMENT_MAX_LAYERS} layers"
            ));
        }
        for (index, layer) in self.layers.iter().enumerate() {
            layer
                .validate()
                .map_err(|error| format!("layers[{index}]: {error}"))?;
        }
        within("gain_db", self.gain_db, -96.0, 36.0)?;
        let amp = &self.amp;
        within("amp.attack_ms", amp.attack_ms, 0.0, MAX_FADE_MS)?;
        within("amp.decay_ms", amp.decay_ms, 0.0, 60_000.0)?;
        within("amp.sustain_db", amp.sustain_db, -144.0, 0.0)?;
        within("amp.release_ms", amp.release_ms, 0.0, MAX_FADE_MS)?;
        if amp.ring && self.layers.iter().any(|layer| layer.t60.is_none()) {
            return Err("amp.ring needs t60 in every layer, or the sound never ends".into());
        }
        if let Some(pitch) = &self.pitch {
            within("pitch.semitones", pitch.semitones, -96.0, 96.0)?;
            within("pitch.decay_ms", pitch.decay_ms, 1.0, 60_000.0)?;
        }
        if let Some(vibrato) = &self.vibrato {
            within("vibrato.hz", vibrato.hz, 0.01, 50.0)?;
            within("vibrato.cents", vibrato.cents, 0.0, 1_200.0)?;
            within("vibrato.delay_ms", vibrato.delay_ms, 0.0, MAX_FADE_MS)?;
        }
        if let Some(filter) = &self.filter {
            within("filter.hz", filter.hz, 10.0, 20_000.0)?;
            within("filter.q", filter.q, 0.1, 30.0)?;
            within("filter.semitones", filter.semitones, -120.0, 120.0)?;
            within("filter.attack_ms", filter.attack_ms, 0.0, MAX_FADE_MS)?;
            within("filter.decay_ms", filter.decay_ms, 0.0, 60_000.0)?;
            within("filter.follow", filter.follow, 0.0, 1.0)?;
            within("filter.soft_semitones", filter.soft_semitones, 0.0, 120.0)?;
            if filter.semitones != 0.0 && filter.decay_ms == 0.0 && filter.attack_ms == 0.0 {
                return Err("filter.semitones needs decay_ms or attack_ms".into());
            }
        }
        Ok(())
    }

    /// A pitch that follows the key and does not slide like a drum.
    pub(super) fn plays_keys(&self) -> bool {
        self.pitch
            .as_ref()
            .is_none_or(|pitch| pitch.semitones.abs() < 5.0)
            && self
                .layers
                .iter()
                .any(|layer| layer.wave != Wave::Noise && layer.hz.is_none())
    }

    /// Frames that a note sounds if its gate is `gate` frames long.
    pub(super) fn sounding_frames(&self, gate: u32, rate: u32) -> u32 {
        let rate = f64::from(rate);
        let ring = self
            .layers
            .iter()
            .map(|layer| {
                layer.t60.map_or(f64::INFINITY, |t60| {
                    layer.attack_ms / 1000.0 + t60 * SILENT_DB / 60.0
                })
            })
            .fold(0.0, f64::max)
            * rate;
        let seconds = if self.amp.ring {
            ring
        } else {
            ring.min(f64::from(gate) + self.amp.release_ms / 1000.0 * rate)
        };
        (seconds.ceil().min(LONGEST_SECONDS * rate) as u32).max(1)
    }
}

impl Layer {
    fn validate(&self) -> Result<(), String> {
        within("db", self.db, -96.0, 24.0)?;
        within("cents", self.cents, -1_200.0, 1_200.0)?;
        within("ratio", self.ratio, 0.01, 100.0)?;
        within("attack_ms", self.attack_ms, 0.0, MAX_FADE_MS)?;
        within("pan", self.pan, -1.0, 1.0)?;
        within("soft_db", self.soft_db, 0.0, 96.0)?;
        if let Some(t60) = self.t60 {
            within("t60", t60, 0.001, 60.0)?;
        }
        if let Some(hz) = self.hz {
            within("hz", hz, 1.0, 20_000.0)?;
            if self.ratio != 1.0 {
                return Err("use ratio or hz, not both".into());
            }
        }
        match (self.wave, self.band_hz) {
            (Wave::Noise, Some([low, high])) => {
                within("band_hz[0]", low, 10.0, 20_000.0)?;
                within("band_hz[1]", high, 10.0, 20_000.0)?;
                if low >= high {
                    return Err("band_hz goes from low to high".into());
                }
            }
            (Wave::Noise, None) => {}
            (_, Some(_)) => return Err("band_hz belongs to a noise layer".into()),
            (_, None) => {}
        }
        if self.wave == Wave::Noise && (self.hz.is_some() || self.ratio != 1.0) {
            return Err("noise has no pitch. Use band_hz".into());
        }
        Ok(())
    }
}

/// Zero-delay state-variable filter. It stays stable while its cutoff moves.
#[derive(Clone, Copy, Default)]
struct Svf {
    state: [f64; 2],
    weights: [f64; 4],
}

impl Svf {
    fn tune(&mut self, hz: f64, q: f64, rate: f64) {
        let g = (PI * (hz / rate).min(0.49)).tan();
        let k = 1.0 / q;
        let a = 1.0 / (1.0 + g * (g + k));
        self.weights = [a, g * a, g * g * a, k];
    }

    fn frame(&mut self, input: f64, kind: FilterKind) -> f64 {
        let [a1, a2, a3, k] = self.weights;
        let v3 = input - self.state[1];
        let band = a1 * self.state[0] + a2 * v3;
        let low = self.state[1] + a2 * self.state[0] + a3 * v3;
        self.state = [2.0 * band - self.state[0], 2.0 * low - self.state[1]];
        match kind {
            FilterKind::Lowpass => low,
            FilterKind::Bandpass => k * band,
            FilterKind::Highpass => input - k * band - low,
        }
    }
}

enum Source {
    /// A steady sine as a rotating point, which is quicker than `sin`.
    Turn {
        point: [f64; 2],
        step: [f64; 2],
    },
    Wave {
        wave: Wave,
        phase: f64,
    },
    Noise {
        seed: u64,
        band: Option<[Svf; 2]>,
    },
}

struct Part {
    source: Source,
    /// Cycles in each frame, before pitch movement.
    pitch: f64,
    level: f64,
    fall: f64,
    attack: f64,
    pan: [f64; 2],
    last: u32,
}

/// One sounding note. Its samples are always computed from its first frame, so
/// a part of a song is equal to the same part of the full song.
pub(super) struct LayerVoice {
    parts: Vec<Part>,
    next: u32,
    gate: u32,
    rate: f64,
    amp: Amp,
    amp_fall: f64,
    decay: f64,
    /// Level after the decay.
    sustain: f64,
    /// Frames of the release.
    release: f64,
    pitch: Option<PitchFall>,
    pitch_fall: f64,
    vibrato: Option<Vibrato>,
    filter: Option<FilterSettings>,
    filters: [Svf; 2],
}

/// Filter cutoffs and pitch movement change in steps of this many frames.
const CONTROL: u32 = 16;

impl LayerVoice {
    pub(super) fn new(
        instrument: &LayeredInstrument,
        key: f64,
        velocity: f64,
        gate: u32,
        seed: u64,
        rate: u32,
    ) -> Self {
        let rate = f64::from(rate);
        let note = 440.0 * 2.0_f64.powf((key - 69.0) / 12.0);
        let fall = |seconds: f64| (-FALL / (seconds * rate).max(1.0)).exp();
        let moving = instrument.pitch.is_some() || instrument.vibrato.is_some();
        let volume = gain(instrument.gain_db);
        let parts = instrument
            .layers
            .iter()
            .enumerate()
            .filter_map(|(index, layer)| {
                let hz =
                    layer.hz.unwrap_or(note * layer.ratio) * 2.0_f64.powf(layer.cents / 1200.0);
                let pitch = hz / rate;
                if layer.wave != Wave::Noise && pitch >= 0.45 {
                    return None;
                }
                let mut level = volume * gain(layer.db - layer.soft_db * (1.0 - velocity));
                let source = match layer.wave {
                    Wave::Noise => {
                        let [low, high] = layer.band_hz.unwrap_or([0.0, rate / 2.0]);
                        // The band keeps its share of the noise. Bring it back to
                        // the level of a sine: white noise here has an RMS of 0.577.
                        let share = ((high.min(rate / 2.0) - low) / (rate / 2.0)).max(1e-4);
                        level *= flat_q() * 3.0_f64.sqrt() / share.sqrt();
                        Source::Noise {
                            seed: seed ^ (index as u64 + 1).wrapping_mul(0xd6e8_feb8_6659_fd93),
                            band: layer.band_hz.map(|band| {
                                band.map(|hz| {
                                    let mut filter = Svf::default();
                                    filter.tune(hz, flat_q(), rate);
                                    filter
                                })
                            }),
                        }
                    }
                    Wave::Sine if !moving => {
                        let (sin, cos) = (TAU * pitch).sin_cos();
                        Source::Turn {
                            point: [1.0, 0.0],
                            step: [cos, sin],
                        }
                    }
                    wave => Source::Wave { wave, phase: 0.0 },
                };
                let angle = (1.0 + layer.pan) * FRAC_PI_4;
                Some(Part {
                    source,
                    pitch,
                    level,
                    fall: layer.t60.map_or(1.0, fall),
                    attack: layer.attack_ms / 1000.0 * rate,
                    pan: [SQRT_2 * angle.cos(), SQRT_2 * angle.sin()],
                    last: layer.t60.map_or(u32::MAX, |t60| {
                        ((layer.attack_ms / 1000.0 + t60 * SILENT_DB / 60.0) * rate).ceil() as u32
                    }),
                })
            })
            .collect();
        let mut filter = instrument.filter.clone();
        if let Some(filter) = &mut filter {
            let semitones = filter.follow * (key - 60.0) - filter.soft_semitones * (1.0 - velocity);
            filter.hz *= 2.0_f64.powf(semitones / 12.0);
        }
        Self {
            parts,
            next: 0,
            gate: if instrument.amp.ring { u32::MAX } else { gate },
            rate,
            amp_fall: fall(instrument.amp.decay_ms / 1000.0),
            decay: 1.0,
            sustain: gain(instrument.amp.sustain_db),
            release: instrument.amp.release_ms / 1000.0 * rate,
            amp: instrument.amp.clone(),
            pitch_fall: instrument
                .pitch
                .as_ref()
                .map_or(1.0, |pitch| -FALL / (pitch.decay_ms / 1000.0 * rate)),
            pitch: instrument.pitch.clone(),
            vibrato: instrument.vibrato.clone(),
            filter,
            filters: [Svf::default(); 2],
        }
    }

    /// Reads the sample at `index`. Earlier samples are played silently first.
    pub(super) fn sample(&mut self, index: u32) -> [f64; 2] {
        debug_assert!(index >= self.next);
        while self.next < index {
            self.frame();
        }
        self.frame()
    }

    fn bend(&self, at: u32) -> f64 {
        let time = f64::from(at);
        let mut semitones = 0.0;
        if let Some(pitch) = &self.pitch {
            semitones += pitch.semitones * (self.pitch_fall * time).exp();
        }
        if let Some(vibrato) = &self.vibrato {
            let seconds = time / self.rate - vibrato.delay_ms / 1000.0;
            if seconds > 0.0 {
                // Fades in over the first two turns.
                let turns = seconds * vibrato.hz;
                semitones += vibrato.cents / 100.0 * (turns / 2.0).min(1.0) * (TAU * turns).sin();
            }
        }
        2.0_f64.powf(semitones / 12.0)
    }

    fn tune_filter(&mut self, at: u32) {
        let Some(filter) = &self.filter else { return };
        let time = f64::from(at) * 1000.0 / self.rate;
        let rise = filter.semitones
            * if time < filter.attack_ms {
                time / filter.attack_ms
            } else if filter.decay_ms > 0.0 {
                (-FALL * (time - filter.attack_ms) / filter.decay_ms).exp()
            } else {
                1.0
            };
        let hz = (filter.hz * 2.0_f64.powf(rise / 12.0)).clamp(10.0, 0.45 * self.rate);
        for side in &mut self.filters {
            side.tune(hz, filter.q, self.rate);
        }
    }

    fn frame(&mut self) -> [f64; 2] {
        let at = self.next;
        self.next += 1;
        if at.is_multiple_of(CONTROL) {
            self.tune_filter(at);
        }
        let moving = self.pitch.is_some() || self.vibrato.is_some();
        // A drum pitch falls in a few milliseconds, so it moves on each frame.
        let bend = if moving { self.bend(at) } else { 1.0 };
        let mut output = [0.0; 2];
        for part in &mut self.parts {
            if at >= part.last {
                continue;
            }
            let value = part.source.next(part.pitch * bend, at);
            let time = f64::from(at);
            let level = if time < part.attack {
                part.level * time / part.attack
            } else {
                let level = part.level;
                part.level *= part.fall;
                level
            };
            output[0] += value * level * part.pan[0];
            output[1] += value * level * part.pan[1];
        }
        if let Some(filter) = &self.filter {
            for (sample, side) in output.iter_mut().zip(&mut self.filters) {
                *sample = side.frame(*sample, filter.kind);
            }
        }
        let envelope = self.envelope(at);
        output.map(|sample| sample * envelope)
    }

    fn envelope(&mut self, at: u32) -> f64 {
        let attack = self.amp.attack_ms / 1000.0 * self.rate;
        let mut level = if f64::from(at) < attack {
            f64::from(at) / attack
        } else if self.amp.decay_ms > 0.0 {
            let level = self.sustain + (1.0 - self.sustain) * self.decay;
            self.decay *= self.amp_fall;
            level
        } else {
            self.sustain
        };
        if at >= self.gate {
            level *= release(f64::from(at - self.gate), self.release);
        }
        level
    }
}

impl Source {
    fn next(&mut self, pitch: f64, at: u32) -> f64 {
        match self {
            Self::Turn { point, step } => {
                let value = point[1];
                let [x, y] = *point;
                *point = [x * step[0] - y * step[1], x * step[1] + y * step[0]];
                if at % 1024 == 1023 {
                    let size = (point[0] * point[0] + point[1] * point[1]).sqrt();
                    *point = point.map(|side| side / size);
                }
                value
            }
            Self::Noise { seed, band } => {
                let mut value = white_noise(*seed, at);
                if let Some([low, high]) = band {
                    value = low.frame(value, FilterKind::Highpass);
                    value = high.frame(value, FilterKind::Lowpass);
                }
                value
            }
            Self::Wave { wave, phase } => {
                let at = *phase;
                *phase = (*phase + pitch).fract();
                if pitch >= 0.45 {
                    return 0.0;
                }
                match wave {
                    Wave::Triangle => 1.0 - 4.0 * ((at + 0.25).fract() - 0.5).abs(),
                    // These start in the middle of a rise, so a note has no click.
                    Wave::Saw => {
                        let at = (at + 0.5).fract();
                        2.0 * at - 1.0 - poly_blep(at, pitch)
                    }
                    Wave::Square => {
                        let base = if at < 0.5 { 1.0 } else { -1.0 };
                        base + poly_blep(at, pitch) - poly_blep((at + 0.5).fract(), pitch)
                    }
                    Wave::Sine | Wave::Noise => (at * TAU).sin(),
                }
            }
        }
    }
}
