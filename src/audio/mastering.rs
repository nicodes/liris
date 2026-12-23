//! Brings a finished stereo program to a loudness below a true-peak ceiling.
use serde_json::{Value, json};

use super::{Document, meter::Meter, mixer::Render};

const RELEASE_SECONDS: f64 = 0.080;
const BLOCKS_PER_SECOND: u32 = 200;
const MAX_GAIN_DB: f64 = 40.0;
const CLOSE_LU: f64 = 0.05;
const MAX_PASSES: usize = 8;
/// Room for rounding to 16 bits, and for meters with a finer curve than ours.
const GUARD_DB: f64 = 0.12;
/// More reduction than this can be heard as pumping or a dull attack.
const HEAVY_REDUCTION_DB: f64 = 6.0;

/// The gain of a look-ahead limiter. It works in blocks of 5 ms: the gain falls
/// during the block before a peak, and returns in about 80 ms.
pub(crate) struct Limiter {
    cap: f64,
    destination: f64,
    attack: f64,
    release: f64,
    envelope: f64,
}

impl Limiter {
    pub(crate) const fn block_frames(rate: u32) -> usize {
        (rate / BLOCKS_PER_SECOND) as usize
    }

    /// `cap` is the largest gain that keeps the first block below the ceiling.
    pub(crate) fn new(rate: u32, cap: f64) -> Self {
        Self {
            cap,
            destination: cap,
            attack: 0.0,
            release: 1.0 - (-1.0 / (RELEASE_SECONDS * f64::from(rate))).exp(),
            envelope: cap,
        }
    }

    /// Starts a block of `frames` whose following block has the cap `next`.
    pub(crate) fn begin(&mut self, next: f64, frames: usize) {
        self.destination = self.cap.min(next);
        self.attack = (self.destination - self.envelope).min(0.0) / frames as f64;
    }

    pub(crate) fn gain(&mut self) -> f64 {
        self.envelope = if self.attack < 0.0 {
            (self.envelope + self.attack).max(self.destination)
        } else {
            self.envelope + (self.destination - self.envelope) * self.release
        };
        self.envelope = self.envelope.min(self.cap);
        self.envelope
    }

    pub(crate) fn end(&mut self, next: f64) {
        self.cap = next;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoudnessTarget {
    /// Integrated loudness of the result. Without it, the level stays.
    pub lufs: Option<f64>,
    pub true_peak_db: Option<f64>,
}

impl LoudnessTarget {
    pub const DEFAULT_TRUE_PEAK_DB: f64 = -1.0;

    pub fn is_none(self) -> bool {
        self == Self::default()
    }

    fn validate(self) -> Result<(), String> {
        if self
            .lufs
            .is_some_and(|lufs| !(-50.0..=-5.0).contains(&lufs))
        {
            return Err("loudness target must be -50 to -5 LUFS".into());
        }
        if self
            .true_peak_db
            .is_some_and(|peak| !(-20.0..=0.0).contains(&peak))
        {
            return Err("true-peak ceiling must be -20 to 0 dB".into());
        }
        Ok(())
    }
}

/// One gain for each frame of a program. Every stem of a mix can use it, so
/// that the sum of the stems stays equal to the mastered mix.
#[derive(Debug)]
pub struct Master {
    pub(super) gains: Vec<f32>,
    report: Value,
}

struct Pass {
    gains: Vec<f32>,
    lufs: Option<f64>,
    peak_db: f64,
    lowest: f64,
    limited: usize,
}

fn amplitude(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

impl Master {
    pub fn report(&self) -> &Value {
        &self.report
    }

    pub(super) fn new(
        frames: &[[f32; 2]],
        rate: u32,
        target: LoudnessTarget,
    ) -> Result<Self, String> {
        target.validate()?;
        let ceiling = target
            .true_peak_db
            .unwrap_or(LoudnessTarget::DEFAULT_TRUE_PEAK_DB);
        let peaks = Meter::block_peaks(frames, Limiter::block_frames(rate));
        let pass = |gain_db: f64| limit(frames, rate, &peaks, gain_db, ceiling - GUARD_DB);
        let mut gain_db = 0.0;
        let before = measure(frames.iter().copied(), rate);
        let mut result = pass(gain_db);
        if let (Some(target), Some(level)) = (target.lufs, before.0) {
            gain_db = (target - level).min(MAX_GAIN_DB);
            result = pass(gain_db);
            // The limiter takes loudness away, so that the next gain is a line
            // through the last two results.
            let mut earlier = (0.0, level);
            for _ in 1..MAX_PASSES {
                let now = result.lufs.unwrap_or(level);
                let missing = target - now;
                if missing.abs() <= CLOSE_LU || gain_db >= MAX_GAIN_DB && missing > 0.0 {
                    break;
                }
                let change = gain_db - earlier.0;
                let slope = if change.abs() < 1e-6 {
                    1.0
                } else {
                    ((now - earlier.1) / change).clamp(0.1, 1.0)
                };
                earlier = (gain_db, now);
                gain_db = (gain_db + (missing / slope).clamp(-6.0, 6.0)).min(MAX_GAIN_DB);
                result = pass(gain_db);
            }
        }
        let after = result.lufs;
        let reduction = -20.0 * result.lowest.log10();
        let mut warnings = Vec::new();
        if target.lufs.is_some() && before.0.is_none() {
            warnings.push("The range is silent or shorter than 400 ms, so its loudness is unknown. Its gain did not change.".to_owned());
        }
        if let (Some(target), Some(after)) = (target.lufs, after)
            && (target - after).abs() > 0.5
        {
            warnings.push(format!(
                "The result has {after:.1} LUFS instead of {target:.1}. The limiter cannot make this mix louder. Lower the loudest peaks in the mix, or choose a lower target."
            ));
        } else if reduction > HEAVY_REDUCTION_DB {
            warnings.push(format!(
                "The limiter lowers the loudest peak by {reduction:.1} dB, which can be heard. Lower that sound in the mix, or choose a lower target."
            ));
        }
        let tenth = |value: f64| (value * 100.0).round() / 100.0;
        let report = json!({
            "lufs_before":before.0.map(tenth), "lufs":after.map(tenth),
            "true_peak_db_before":tenth(before.1), "true_peak_db":tenth(result.peak_db),
            "gain_db":tenth(gain_db),
            "limited_percent":(100.0 * result.limited as f64 / frames.len().max(1) as f64 * 10.0).round() / 10.0,
            "largest_reduction_db":tenth(reduction.max(0.0)),
            "warnings":warnings,
        });
        Ok(Self {
            gains: result.gains,
            report,
        })
    }
}

fn measure(frames: impl Iterator<Item = [f32; 2]>, rate: u32) -> (Option<f64>, f64) {
    let mut meter = Meter::new(rate);
    for frame in frames {
        meter.frame(frame.map(f64::from), 0);
    }
    let report = meter.report(0.0, 0.0);
    (
        report.integrated_lufs,
        report.true_peak_dbtp.unwrap_or(-144.0).max(-144.0),
    )
}

fn limit(frames: &[[f32; 2]], rate: u32, peaks: &[f64], gain_db: f64, ceiling_db: f64) -> Pass {
    let size = Limiter::block_frames(rate);
    let ceiling = amplitude(ceiling_db);
    let mut gain = amplitude(gain_db);
    let cap = |index: usize| {
        peaks
            .get(index)
            .map_or(1.0, |peak| (ceiling / (peak * gain)).min(1.0))
    };
    let mut limiter = Limiter::new(rate, cap(0));
    let mut gains = Vec::with_capacity(frames.len());
    let (mut lowest, mut limited) = (1.0_f64, 0);
    for (index, block) in frames.chunks(size).enumerate() {
        let next = cap(index + 1);
        limiter.begin(next, block.len());
        for _ in block {
            let reduction = limiter.gain();
            limited += usize::from(reduction < 0.999);
            lowest = lowest.min(reduction);
            gains.push((reduction * gain) as f32);
        }
        limiter.end(next);
    }
    let output = |gains: &[f32]| {
        measure(
            frames
                .iter()
                .zip(gains)
                .map(|(frame, gain)| frame.map(|sample| sample * gain)),
            rate,
        )
    };
    let (mut lufs, mut peak_db) = output(&gains);
    if peak_db > ceiling_db {
        // A moving gain can lift the curve between two samples a little.
        gain = amplitude(ceiling_db - peak_db);
        for value in &mut gains {
            *value *= gain as f32;
        }
        (lufs, peak_db) = output(&gains);
    }
    Pass {
        gains,
        lufs,
        peak_db,
        lowest,
        limited,
    }
}

impl Document {
    /// Measures the saved mix and finds the gain that reaches a loudness.
    pub fn master_audio(
        &self,
        start: Option<u32>,
        end: Option<u32>,
        target: LoudnessTarget,
    ) -> Result<Master, String> {
        const BLOCK: usize = 4096;
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let (start, end) = audio.bounce_range(start, end)?;
        let mut render = Render::with_channels(self, audio, start, end, None)?;
        let mut buffer = vec![[0.0; 2]; BLOCK];
        let mut frames = Vec::with_capacity((end - start) as usize);
        for at in (render.start..end).step_by(BLOCK) {
            let buffer = &mut buffer[..((end - at) as usize).min(BLOCK)];
            render.block(at, buffer);
            frames.extend(
                buffer
                    .iter()
                    .skip(start.saturating_sub(at) as usize)
                    .map(|frame| frame.map(|sample| sample as f32)),
            );
        }
        Master::new(&frames, audio.sample_rate, target)
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn number(master: &Master, name: &str) -> f64 {
        master.report[name].as_f64().unwrap()
    }

    /// A steady tone with a loud burst in each second.
    fn program(rate: u32) -> Vec<[f32; 2]> {
        (0..rate * 6)
            .map(|index| {
                let time = f64::from(index) / f64::from(rate);
                let burst = if time.fract() < 0.05 { 0.8 } else { 0.0 };
                let value = 0.1 * (TAU * 220.0 * time).sin() + burst * (TAU * 997.0 * time).sin();
                [value as f32, 0.7 * value as f32]
            })
            .collect()
    }

    #[test]
    fn a_program_reaches_its_loudness_below_the_ceiling_at_both_rates() {
        for rate in [44_100, 48_000] {
            let frames = program(rate);
            for (lufs, ceiling) in [(-14.0, -1.0), (-23.0, -3.0), (-12.0, -1.5)] {
                let master = Master::new(
                    &frames,
                    rate,
                    LoudnessTarget {
                        lufs: Some(lufs),
                        true_peak_db: Some(ceiling),
                    },
                )
                .unwrap();
                let (level, peak) = measure(
                    frames
                        .iter()
                        .zip(&master.gains)
                        .map(|(frame, gain)| frame.map(|sample| sample * gain)),
                    rate,
                );
                assert!((level.unwrap() - lufs).abs() < 0.1, "{}", master.report);
                assert!(peak <= ceiling, "{}", master.report);
                assert_eq!(master.gains.len(), frames.len());
            }
        }
    }

    #[test]
    fn the_gain_moves_before_a_peak_and_without_steps() {
        let frames = program(48_000);
        let master = Master::new(
            &frames,
            48_000,
            LoudnessTarget {
                lufs: Some(-14.0),
                true_peak_db: Some(-1.0),
            },
        )
        .unwrap();
        assert!(number(&master, "largest_reduction_db") > 1.0);
        let largest_step = master
            .gains
            .windows(2)
            .map(|pair| (pair[1] / pair[0] - 1.0).abs())
            .fold(0.0, f32::max);
        assert!(largest_step < 0.02, "{largest_step}");
        assert!(master.gains[48_000 - 1] < 0.8 * master.gains[40_000]);
    }

    #[test]
    fn only_a_ceiling_keeps_the_level_and_silence_keeps_its_gain() {
        let quiet: Vec<_> = program(48_000)
            .iter()
            .map(|frame| frame.map(|sample| sample * 0.5))
            .collect();
        let ceiling = LoudnessTarget {
            lufs: None,
            true_peak_db: Some(-1.0),
        };
        let master = Master::new(&quiet, 48_000, ceiling).unwrap();
        assert!(master.gains.iter().all(|gain| *gain == 1.0));
        let silent = Master::new(
            &vec![[0.0; 2]; 48_000],
            48_000,
            LoudnessTarget {
                lufs: Some(-14.0),
                true_peak_db: None,
            },
        )
        .unwrap();
        assert!(silent.gains.iter().all(|gain| *gain == 1.0));
        assert!(
            silent.report["warnings"][0]
                .as_str()
                .unwrap()
                .contains("silent")
        );
        assert!(
            Master::new(
                &quiet,
                48_000,
                LoudnessTarget {
                    lufs: Some(-3.0),
                    true_peak_db: None
                }
            )
            .is_err()
        );
    }
}
