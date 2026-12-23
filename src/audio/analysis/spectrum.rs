//! Band levels and pitches from windowed power spectra.
use std::f64::consts::TAU;

use super::super::fft::{Complex, Fft};
use super::super::meter::k_power;

/// Thirds of an octave from 25 Hz to 20 kHz, in groups of three for each octave.
pub(super) const THIRDS: usize = 30;
pub(super) const OCTAVES: usize = THIRDS / 3;
pub(super) const OCTAVE_NAMES: [&str; OCTAVES] = [
    "31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];
const FIRST_THIRD: i32 = -16;
const BAND_WINDOW: usize = 8192;
pub(super) const BAND_HOP: usize = 4096;
const PITCH_WINDOW: usize = 32_768;

pub(super) type Thirds = [f64; THIRDS];

pub(super) fn third_hz(index: usize) -> f64 {
    1000.0 * 2.0_f64.powf(f64::from(FIRST_THIRD + index as i32) / 3.0)
}

fn third_of(hz: f64) -> Option<usize> {
    let index = ((hz / 1000.0).log2() * 3.0).round() as i32 - FIRST_THIRD;
    usize::try_from(index).ok().filter(|&index| index < THIRDS)
}

/// Loudness weighting of each third.
pub(super) fn third_weights(rate: u32) -> Thirds {
    std::array::from_fn(|index| k_power(third_hz(index), rate))
}

pub(super) fn octaves(thirds: &Thirds) -> [f64; OCTAVES] {
    std::array::from_fn(|index| thirds[index * 3..index * 3 + 3].iter().sum())
}

pub(super) fn add_thirds(target: &mut Thirds, other: &Thirds, scale: f64) {
    for (sum, value) in target.iter_mut().zip(other) {
        *sum += value * scale;
    }
}

/// Hann-windowed stereo power spectrum. A full-scale sine in both channels
/// adds up to a power of one, so levels compare directly with LUFS.
pub(super) struct Spectrum {
    fft: Fft,
    window: Vec<f64>,
    scale: f64,
    buffer: Vec<Complex>,
}

impl Spectrum {
    pub(super) fn new(size: usize) -> Self {
        let window: Vec<f64> = (0..size)
            .map(|index| 0.5 - 0.5 * (TAU * index as f64 / size as f64).cos())
            .collect();
        let energy = window.iter().map(|value| value * value).sum::<f64>();
        Self {
            fft: Fft::new(size),
            scale: 1.0 / (size as f64 * energy),
            buffer: vec![[0.0; 2]; size],
            window,
        }
    }

    pub(super) fn size(&self) -> usize {
        self.window.len()
    }

    /// Power of each bin from zero up to half the sample rate.
    pub(super) fn measure(
        &mut self,
        frames: impl Iterator<Item = [f64; 2]>,
        mut bin: impl FnMut(usize, f64),
    ) {
        let mut frames = frames.fuse();
        for (slot, window) in self.buffer.iter_mut().zip(&self.window) {
            *slot = frames
                .next()
                .map_or([0.0; 2], |frame| frame.map(|sample| sample * window));
        }
        self.fft.run(&mut self.buffer, false);
        let size = self.buffer.len();
        let power = |value: Complex| value[0] * value[0] + value[1] * value[1];
        // Both real channels share one complex transform. Mirrored bins add up
        // to the power of the left and the right spectrum.
        for index in 1..size / 2 {
            let sum = power(self.buffer[index]) + power(self.buffer[size - index]);
            bin(index, sum * self.scale);
        }
    }
}

/// Follows the level in each third while samples arrive in blocks.
pub(super) struct BandTrack {
    spectrum: Spectrum,
    bins: Vec<Option<usize>>,
    pending: Vec<[f64; 2]>,
    frames: usize,
    pub(super) hops: Vec<[f32; THIRDS]>,
}

impl BandTrack {
    pub(super) fn new(rate: u32) -> Self {
        let bin_hz = f64::from(rate) / BAND_WINDOW as f64;
        Self {
            spectrum: Spectrum::new(BAND_WINDOW),
            bins: (0..BAND_WINDOW / 2)
                .map(|bin| third_of(bin as f64 * bin_hz).filter(|_| bin > 0))
                .collect(),
            // Windows are centered on their hop, so the first one starts early.
            pending: vec![[0.0; 2]; BAND_WINDOW / 2],
            frames: 0,
            hops: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, frame: [f64; 2]) {
        self.pending.push(frame);
        self.frames += 1;
        if self.pending.len() == BAND_WINDOW {
            self.hop();
        }
    }

    fn hop(&mut self) {
        let mut thirds = [0.0; THIRDS];
        self.spectrum
            .measure(self.pending.iter().copied(), |bin, power| {
                if let Some(third) = self.bins[bin] {
                    thirds[third] += power;
                }
            });
        self.hops.push(thirds.map(|power| power as f32));
        self.pending.drain(..BAND_HOP);
    }

    pub(super) fn finish(&mut self) {
        while self.hops.len() < self.frames.div_ceil(BAND_HOP) {
            self.hop();
        }
        self.pending = Vec::new();
    }

    /// Mean power of each third between two sample positions.
    pub(super) fn mean(&self, from: usize, to: usize) -> Thirds {
        let hops = hop_range(from, to, self.hops.len());
        let mut sum = [0.0; THIRDS];
        for hop in &self.hops[hops.clone()] {
            add_thirds(&mut sum, &hop.map(f64::from), 1.0 / hops.len() as f64);
        }
        sum
    }
}

pub(super) fn hop_range(from: usize, to: usize, count: usize) -> std::ops::Range<usize> {
    let start = from.div_ceil(BAND_HOP).min(count.saturating_sub(1));
    start..to.div_ceil(BAND_HOP).clamp(start + 1, count.max(start + 1))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pitch {
    pub(super) hz: f64,
    pub(super) db: f64,
}

impl Pitch {
    pub(super) fn key(self) -> f64 {
        69.0 + 12.0 * (self.hz / 440.0).log2()
    }
}

/// Separate tones in a passage, from low to high. Noise has no such peaks.
pub(super) fn tones(frames: &[[f32; 2]], rate: u32, highest_hz: f64) -> Vec<Pitch> {
    const RANGE_DB: f64 = 40.0;
    const PROMINENCE: f64 = 16.0;
    let mut spectrum = Spectrum::new(PITCH_WINDOW);
    let bin_hz = f64::from(rate) / PITCH_WINDOW as f64;
    let last = frames.len().saturating_sub(PITCH_WINDOW);
    let mut power = vec![0.0; PITCH_WINDOW / 2];
    let mut at = 0;
    loop {
        // Center a passage that is shorter than the window.
        spectrum.measure(
            frames[at.min(last)..]
                .iter()
                .map(|frame| frame.map(f64::from)),
            |bin, value| power[bin] += value,
        );
        at += PITCH_WINDOW / 2;
        if at >= last + PITCH_WINDOW / 2 {
            break;
        }
    }
    let weighted: Vec<f64> = power
        .iter()
        .enumerate()
        .map(|(bin, value)| value * k_power(bin as f64 * bin_hz, rate))
        .collect();
    let limit = |hz: f64| ((hz / bin_hz) as usize).min(weighted.len() - 3);
    let strongest = weighted.iter().copied().fold(0.0, f64::max);
    if strongest <= 1e-12 {
        return Vec::new();
    }
    let floor = strongest * 10.0_f64.powf(-RANGE_DB / 10.0);
    let mut found = Vec::new();
    for bin in limit(30.0).max(3)..limit(highest_hz) {
        let peak = weighted[bin];
        if peak < floor || (bin - 3..=bin + 3).any(|other| other != bin && weighted[other] >= peak)
        {
            continue;
        }
        let reach = (bin / 9).max(12);
        let mut around =
            weighted[bin.saturating_sub(reach)..(bin + reach).min(weighted.len())].to_vec();
        let middle = around.len() / 2;
        let median = *around.select_nth_unstable_by(middle, f64::total_cmp).1;
        if peak < median * PROMINENCE {
            continue;
        }
        // A parabola through three levels in dB finds the tone between two bins.
        let [low, center, high] =
            [bin - 1, bin, bin + 1].map(|index| power[index].max(1e-30).log10());
        let shift = 0.5 * (low - high) / (low - 2.0 * center + high);
        found.push(Pitch {
            hz: (bin as f64 + shift.clamp(-0.5, 0.5)) * bin_hz,
            db: 10.0 * peak.log10(),
        });
    }
    found
}

/// Keeps the strongest tones and removes those that are overtones of a lower one.
pub(super) fn fundamentals(tones: &[Pitch], count: usize) -> Vec<Pitch> {
    const OVERTONES: i32 = 48;
    let mut kept: Vec<Pitch> = Vec::new();
    for &tone in tones {
        let overtone = kept.iter().any(|lower| {
            let ratio = tone.hz / lower.hz;
            let nearest = ratio.round();
            nearest >= 2.0
                && nearest <= f64::from(OVERTONES)
                && (1200.0 * (ratio / nearest).log2()).abs() < 25.0
                && tone.db < lower.db + 3.0
        });
        if !overtone {
            kept.push(tone);
        }
    }
    kept.sort_by(|a, b| b.db.total_cmp(&a.db));
    kept.truncate(count);
    kept
}

pub(super) fn note_name(key: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!(
        "{}{}",
        NAMES[key.rem_euclid(12) as usize],
        key.div_euclid(12) - 1
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, gain: f64, frames: usize) -> Vec<[f32; 2]> {
        (0..frames)
            .map(|index| [(gain * (TAU * hz * index as f64 / 48_000.0).sin()) as f32; 2])
            .collect()
    }

    #[test]
    fn a_full_scale_stereo_sine_has_the_power_one_in_its_own_third() {
        let mut track = BandTrack::new(48_000);
        for frame in sine(1000.0, 1.0, 96_000) {
            track.push(frame.map(f64::from));
        }
        track.finish();
        let mean = track.mean(24_000, 72_000);
        assert!((mean[16] - 1.0).abs() < 1e-3, "{}", mean[16]);
        assert!(mean.iter().sum::<f64>() < 1.001);
        assert_eq!(octaves(&mean)[5], mean[15] + mean[16] + mean[17]);
    }

    #[test]
    fn tones_are_exact_to_a_few_cents_and_overtones_are_folded() {
        // A sawtooth-like E2 and an A#3 that is 14 cents sharp.
        let mut mix = sine(82.407, 0.3, 96_000);
        for (partial, gain) in [(2.0, 0.15), (3.0, 0.1), (4.0, 0.07)] {
            for (sum, add) in mix.iter_mut().zip(sine(82.407 * partial, gain, 96_000)) {
                *sum = [sum[0] + add[0], sum[1] + add[1]];
            }
        }
        for (sum, add) in mix.iter_mut().zip(sine(234.97, 0.05, 96_000)) {
            *sum = [sum[0] + add[0], sum[1] + add[1]];
        }
        let tones = tones(&mix, 48_000, 5_000.0);
        let kept = fundamentals(&tones, 6);
        assert!(tones.len() >= 5, "{tones:?}");
        assert!((kept[0].key() - 40.0).abs() < 0.04, "{kept:?}");
        assert!(
            kept.iter().any(|tone| (tone.key() - 58.14).abs() < 0.04),
            "{kept:?}"
        );
        assert_eq!(note_name(40), "E2");
        assert_eq!(note_name(60), "C4");
    }
}
