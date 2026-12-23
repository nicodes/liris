//! One note of an instrument, played alone and measured.
use std::f64::consts::TAU;

use serde_json::{Value, json};

use super::super::{
    Document,
    wav::{Format, WavDepth, header},
};
use super::{
    Listener, events,
    report::{decibels, milli, number, pitch_name, tenth},
    spectrum::{self, Pitch},
};

const RATE: u32 = 48_000;
const PARTIALS: usize = 12;

#[derive(Clone, Copy, Debug)]
pub struct NoteTest {
    pub key: u8,
    pub velocity: f64,
    /// How long the key is held.
    pub seconds: f64,
    pub cents: f64,
    pub brightness: f64,
}

impl Default for NoteTest {
    fn default() -> Self {
        Self {
            key: 60,
            velocity: 0.78,
            seconds: 0.5,
            cents: 0.0,
            brightness: 0.0,
        }
    }
}

pub struct TestedNote {
    test: NoteTest,
    rate: u32,
    frames: Vec<[f32; 2]>,
}

impl Document {
    /// Plays one note of a voice in this project.
    pub fn test_note(&self, voice: &str, test: NoteTest) -> Result<TestedNote, String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let sequence = audio
            .sequence
            .as_ref()
            .ok_or("project has no notes or instruments")?;
        let mut mixer = sequence.one_note(&self.audio_assets, audio.sample_rate, voice, test)?;
        TestedNote::play(&mut mixer, test, audio.sample_rate)
    }
}

impl TestedNote {
    /// Plays one note of an instrument that is not in a project yet.
    pub fn of_instrument(instrument: &str, test: NoteTest) -> Result<Self, String> {
        let mut mixer = super::super::sequence::one_note_of(instrument, RATE, test)?;
        Self::play(&mut mixer, test, RATE)
    }

    fn play(
        mixer: &mut super::super::sequence::PatternMixer,
        test: NoteTest,
        rate: u32,
    ) -> Result<Self, String> {
        let mut frames = vec![[0.0_f64; 2]; mixer.last_frame() as usize];
        for (index, block) in frames.chunks_mut(4096).enumerate() {
            mixer.mix(index as u32 * 4096, block);
        }
        Ok(Self {
            test,
            rate,
            frames: frames
                .into_iter()
                .map(|frame| frame.map(|sample| sample as f32))
                .collect(),
        })
    }

    pub fn wav(&self) -> Result<Vec<u8>, String> {
        let mut output = header(Format {
            sample_rate: self.rate,
            channels: 2,
            frames: self.frames.len() as u32,
            depth: WavDepth::Float32,
        });
        for sample in self.frames.iter().flatten() {
            WavDepth::Float32.encode(f64::from(*sample), &mut output, "WAV")?;
        }
        Ok(output)
    }

    pub fn report(&self) -> Value {
        let rate = f64::from(self.rate);
        let mut listener = Listener::new(self.rate, true);
        for frame in &self.frames {
            listener.push(frame.map(f64::from));
        }
        listener.finish();
        let blocks = events::power_blocks(&self.frames, self.rate);
        let loudest = blocks.iter().copied().fold(0.0, f64::max);
        let peak = self
            .frames
            .iter()
            .flatten()
            .fold(0.0_f64, |peak, sample| peak.max(f64::from(sample.abs())));
        let thirds = listener.bands.mean(0, self.frames.len());
        let total = thirds.iter().sum::<f64>().max(1e-30);
        let center = thirds
            .iter()
            .enumerate()
            .map(|(index, power)| power * spectrum::third_hz(index).ln())
            .sum::<f64>()
            / total;
        let strongest = spectrum::octaves(&thirds)
            .iter()
            .copied()
            .fold(1e-30, f64::max);
        // The octaves are relative to the strongest one, because a level that is
        // a mean over the note would depend on its length.
        let octaves: serde_json::Map<String, Value> = spectrum::OCTAVE_NAMES
            .iter()
            .zip(spectrum::octaves(&thirds))
            .filter(|(_, power)| *power > strongest * 1e-6)
            .map(|(name, power)| {
                (
                    (*name).to_owned(),
                    json!((10.0 * (power / strongest).log10()).round() as i64),
                )
            })
            .collect();
        let mut partials = spectrum::tones(&self.frames, self.rate, 16_000.0);
        partials.sort_by(|a, b| b.db.total_cmp(&a.db));
        partials.truncate(PARTIALS);
        let top = partials.first().map_or(0.0, |partial| partial.db);
        partials.sort_by(|a, b| a.hz.total_cmp(&b.hz));
        let note = 440.0 * 2.0_f64.powf((f64::from(self.test.key) - 69.0) / 12.0);
        let rows: Vec<Value> = partials
            .iter()
            .map(|&partial| {
                json!({
                    "pitch":pitch_name(partial), "hz":number(partial.hz, 10.0),
                    "ratio":milli(partial.hz / note), "db":tenth(partial.db - top),
                    "fall_seconds":self.fall(partial).map(|seconds| number(seconds, 100.0)),
                })
            })
            .collect();
        let mut warnings = Vec::new();
        if loudest < 1e-8 {
            warnings.push("The note is silent.".to_owned());
        } else if peak > 1.0 {
            warnings.push(format!(
                "One note alone peaks at {:+.1} dB. Lower gain_db.",
                20.0 * peak.log10()
            ));
        }
        for click in listener.clicks.found.iter().take(3) {
            warnings.push(format!(
                "Click at {:.3} s. Use a longer attack or release.",
                *click as f64 / rate
            ));
        }
        json!({
            "key":spectrum::note_name(i32::from(self.test.key)),
            "hz":number(note, 100.0),
            "velocity":self.test.velocity,
            "held_seconds":self.test.seconds,
            "sounds_seconds":milli(self.frames.len() as f64 / rate),
            "warnings":warnings,
            "peak_db":tenth(20.0 * peak.max(1e-5).log10()),
            "loudest_db":tenth(decibels(loudest)),
            "rise_ms":number(self.rise() * 1000.0, 10.0),
            "falls_60_db_seconds":blocks
                .iter()
                .rposition(|power| *power > loudest * 1e-6)
                .filter(|last| last + 1 < blocks.len())
                .map(|last| number((last + 1) as f64 / 100.0, 100.0)),
            "center_hz":center.exp().round(),
            "octaves":octaves,
            "partials":rows,
        })
    }

    /// Seconds until a window of two milliseconds has half of the peak level.
    fn rise(&self) -> f64 {
        let size = self.rate as usize / 500;
        let levels: Vec<f64> = self
            .frames
            .chunks(size)
            .map(|block| {
                block
                    .iter()
                    .flatten()
                    .fold(0.0, |peak, x| f64::max(peak, f64::from(x.abs())))
            })
            .collect();
        let peak = levels.iter().copied().fold(0.0, f64::max);
        levels
            .iter()
            .position(|level| *level >= peak / 2.0)
            .unwrap_or(0) as f64
            * size as f64
            / f64::from(self.rate)
    }

    /// Seconds in which one tone falls by 60 dB, from a line through its level.
    fn fall(&self, tone: Pitch) -> Option<f64> {
        const WINDOW: usize = 4096;
        const HOP: usize = 1024;
        let turn = TAU * tone.hz / f64::from(self.rate);
        // The release of a held note says nothing about how the tone itself falls.
        let held = (self.test.seconds * f64::from(self.rate)) as usize;
        let hops = |frames: usize| frames.saturating_sub(WINDOW) / HOP;
        let hops = if hops(held) >= 8 {
            hops(held.min(self.frames.len()))
        } else {
            hops(self.frames.len())
        };
        let levels: Vec<f64> = (0..hops)
            .map(|hop| {
                let mut sums = [[0.0; 2]; 2];
                for (index, frame) in self.frames[hop * HOP..][..WINDOW].iter().enumerate() {
                    let window = 0.5 - 0.5 * (TAU * index as f64 / WINDOW as f64).cos();
                    let (sin, cos) = (turn * index as f64).sin_cos();
                    for (sum, sample) in sums.iter_mut().zip(frame) {
                        let value = f64::from(*sample) * window;
                        *sum = [sum[0] + value * cos, sum[1] + value * sin];
                    }
                }
                let power = sums.iter().flatten().map(|sum| sum * sum).sum::<f64>();
                10.0 * power.max(1e-30).log10()
            })
            .collect();
        let start = (0..levels.len()).max_by(|a, b| levels[*a].total_cmp(&levels[*b]))?;
        let falling: Vec<f64> = levels[start..]
            .iter()
            .copied()
            .take_while(|level| *level > levels[start] - 50.0)
            .collect();
        if falling.len() < 5 {
            return None;
        }
        let middle = (falling.len() - 1) as f64 / 2.0;
        let mean = falling.iter().sum::<f64>() / falling.len() as f64;
        let (mut across, mut along) = (0.0, 0.0);
        for (index, level) in falling.iter().enumerate() {
            let x = index as f64 - middle;
            across += x * (level - mean);
            along += x * x;
        }
        let slope = across / along * f64::from(self.rate) / HOP as f64;
        // A line that falls by less than 1 dB in a second is a held tone.
        (slope < -1.0).then(|| -60.0 / slope)
    }
}
