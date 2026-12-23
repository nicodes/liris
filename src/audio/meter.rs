//! Stereo loudness and true peak from ITU-R BS.1770-5 Annexes 1 and 2, with the
//! EBU Tech 3341 windows and the EBU Tech 3342 loudness range.
use std::f64::consts::PI;

use crate::episode::audio::EpisodeAudioReport;

/// Loudness steps in one second. Each window is a whole number of steps.
pub(crate) const STEPS_PER_SECOND: u32 = 10;
const MOMENTARY_STEPS: usize = 4;
const SHORT_TERM_STEPS: usize = 30;
/// Standard coefficients for 48 kHz: high shelf, then high-pass.
const K_WEIGHTING_48K: [[f64; 5]; 2] = [
    [
        1.53512485958697,
        -2.69169618940638,
        1.19839281085285,
        -1.69065929318241,
        0.73248077421585,
    ],
    [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
];
const ABSOLUTE_GATE: f64 = -70.0;
const LOUDNESS_OFFSET: f64 = -0.691;
const TRUE_PEAK: [[f64; 12]; 4] = [
    [
        0.001708984375,
        0.010986328125,
        -0.0196533203125,
        0.033203125,
        -0.0594482421875,
        0.1373291015625,
        0.97216796875,
        -0.102294921875,
        0.047607421875,
        -0.026611328125,
        0.014892578125,
        -0.00830078125,
    ],
    [
        -0.0291748046875,
        0.029296875,
        -0.0517578125,
        0.089111328125,
        -0.16650390625,
        0.465087890625,
        0.77978515625,
        -0.2003173828125,
        0.1015625,
        -0.0582275390625,
        0.0330810546875,
        -0.0189208984375,
    ],
    [
        -0.0189208984375,
        0.0330810546875,
        -0.0582275390625,
        0.1015625,
        -0.2003173828125,
        0.77978515625,
        0.465087890625,
        -0.16650390625,
        0.089111328125,
        -0.0517578125,
        0.029296875,
        -0.0291748046875,
    ],
    [
        -0.00830078125,
        0.014892578125,
        -0.026611328125,
        0.047607421875,
        -0.102294921875,
        0.97216796875,
        0.1373291015625,
        -0.0594482421875,
        0.033203125,
        -0.0196533203125,
        0.010986328125,
        0.001708984375,
    ],
];

#[derive(Default)]
struct Biquad {
    past: [f64; 2],
}

impl Biquad {
    fn frame(&mut self, input: f64, coefficients: [f64; 5]) -> f64 {
        let [b0, b1, b2, a1, a2] = coefficients;
        let output = b0 * input + self.past[0];
        self.past = [
            b1 * input - a1 * output + self.past[1],
            b2 * input - a2 * output,
        ];
        output
    }
}

const PEAK_TAPS: usize = 12;
/// Above the sum of the sizes of the taps of each phase, so that a curve
/// through samples below half of a peak stays below that peak.
const PEAK_REACH: f64 = 2.03;

#[derive(Clone, Default)]
struct Peak {
    /// The last samples, two times, so that a window of them has no break.
    history: [[f64; 2]; 2 * PEAK_TAPS],
    head: usize,
    /// Samples until no loud sample is left in the window.
    loud: usize,
    value: f64,
    frames: u64,
    at: u64,
}

impl Peak {
    fn frame(&mut self, stereo: [f64; 2]) {
        self.history[self.head] = stereo;
        self.history[self.head + PEAK_TAPS] = stereo;
        self.head = (self.head + 1) % PEAK_TAPS;
        if stereo[0].abs().max(stereo[1].abs()) * PEAK_REACH > self.value {
            self.loud = PEAK_TAPS;
        }
        if self.loud > 0 {
            self.loud -= 1;
            let window = &self.history[self.head..self.head + PEAK_TAPS];
            for taps in &TRUE_PEAK {
                let mut channel = [0.0; 2];
                for (pair, tap) in window.iter().rev().zip(taps) {
                    channel[0] += tap * pair[0];
                    channel[1] += tap * pair[1];
                }
                let value = channel[0].abs().max(channel[1].abs());
                if value > self.value {
                    self.value = value;
                    self.at = self.frames;
                }
            }
        }
        self.frames += 1;
    }
}

pub(crate) struct Meter {
    weighting: [[f64; 5]; 2],
    step: u64,
    shelf: [Biquad; 2],
    high_pass: [Biquad; 2],
    peak: Peak,
    sample_peak: f64,
    energy: f64,
    steps: Vec<f64>,
    frames: u64,
    clipped: u64,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new(48_000)
    }
}

/// K-weighting coefficients for the shelf and the high-pass at a sample rate.
fn k_weighting(rate: u32) -> [[f64; 5]; 2] {
    if rate == 48_000 {
        return K_WEIGHTING_48K;
    }
    let quadratic = |hz: f64, q: f64| {
        let k = (PI * hz / f64::from(rate)).tan();
        (k, q, 1.0 + k / q + k * k)
    };
    let (k, q, scale) = quadratic(1_681.974_450_955_533, 0.707_175_236_955_419_6);
    let high = 10_f64.powf(3.999_843_853_973_347 / 20.0);
    let band = high.powf(0.499_666_774_154_541_6);
    let shelf = [
        (high + band * k / q + k * k) / scale,
        2.0 * (k * k - high) / scale,
        (high - band * k / q + k * k) / scale,
        2.0 * (k * k - 1.0) / scale,
        (1.0 - k / q + k * k) / scale,
    ];
    let (k, q, scale) = quadratic(38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let high_pass = [
        1.0,
        -2.0,
        1.0,
        2.0 * (k * k - 1.0) / scale,
        (1.0 - k / q + k * k) / scale,
    ];
    [shelf, high_pass]
}

/// Power gain of the loudness weighting at one frequency.
pub(crate) fn k_power(hz: f64, rate: u32) -> f64 {
    let (sin, cos) = (2.0 * PI * hz / f64::from(rate)).sin_cos();
    let (sin2, cos2) = (2.0 * sin * cos, cos * cos - sin * sin);
    let size =
        |a: f64, b: f64, c: f64| (a + b * cos + c * cos2).powi(2) + (b * sin + c * sin2).powi(2);
    k_weighting(rate)
        .into_iter()
        .map(|[b0, b1, b2, a1, a2]| size(b0, b1, b2) / size(1.0, a1, a2))
        .product()
}

/// Loudness of a mean K-weighted power summed over the channels.
pub(crate) fn lufs(power: f64) -> Option<f64> {
    (power > 0.0).then(|| LOUDNESS_OFFSET + 10.0 * power.log10())
}

impl Meter {
    pub(crate) fn new(rate: u32) -> Self {
        Self {
            weighting: k_weighting(rate),
            step: u64::from(rate / STEPS_PER_SECOND),
            shelf: Default::default(),
            high_pass: Default::default(),
            peak: Peak::default(),
            sample_peak: 0.0,
            energy: 0.0,
            steps: Vec::new(),
            frames: 0,
            clipped: 0,
        }
    }

    /// True peak of each block. A peak at an edge counts in both blocks.
    pub(crate) fn block_peaks(frames: &[[f32; 2]], block: usize) -> Vec<f64> {
        let mut peaks = vec![0.0_f64; frames.len().div_ceil(block)];
        let mut peak = Peak::default();
        let silence = [[0.0; 2]; PEAK_TAPS - 1];
        for (index, frame) in frames.iter().chain(&silence).enumerate() {
            peak.value = f64::from(frame[0].abs().max(frame[1].abs()));
            peak.loud = PEAK_TAPS;
            peak.frame(frame.map(f64::from));
            // The interpolated curve belongs to the frames in the filter.
            let first = index.saturating_sub(PEAK_TAPS - 1) / block;
            let last = (index / block).min(peaks.len().saturating_sub(1));
            for value in &mut peaks[first..=last] {
                *value = value.max(peak.value);
            }
        }
        peaks
    }

    pub(crate) fn frame(&mut self, stereo: [f64; 2], clipped: u64) {
        self.clipped += clipped;
        self.peak.frame(stereo);
        for (i, sample) in stereo.into_iter().enumerate() {
            self.sample_peak = self.sample_peak.max(sample.abs());
            let sample = self.shelf[i].frame(sample, self.weighting[0]);
            let sample = self.high_pass[i].frame(sample, self.weighting[1]);
            self.energy += sample * sample;
        }
        self.frames += 1;
        if self.frames.is_multiple_of(self.step) {
            self.steps.push(std::mem::take(&mut self.energy));
        }
    }

    /// Mean K-weighted power of each complete tenth of a second.
    pub(crate) fn step_powers(&self) -> impl Iterator<Item = f64> {
        self.steps.iter().map(|energy| energy / self.step as f64)
    }

    fn windows(&self, steps: usize) -> impl Iterator<Item = f64> {
        let frames = (steps as u64 * self.step) as f64;
        self.steps
            .windows(steps)
            .map(move |window| window.iter().sum::<f64>() / frames)
    }

    /// The strongest power of a window, with the time in seconds of its end.
    fn loudest(&self, steps: usize) -> Option<(f64, f64)> {
        let (index, power) = self
            .windows(steps)
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        Some((
            lufs(power)?,
            (index + steps) as f64 / f64::from(STEPS_PER_SECOND),
        ))
    }

    /// Loudest 400 ms window.
    pub(crate) fn max_momentary(&self) -> Option<(f64, f64)> {
        self.loudest(MOMENTARY_STEPS)
    }

    /// Loudest 3 s window.
    pub(crate) fn max_short_term(&self) -> Option<(f64, f64)> {
        self.loudest(SHORT_TERM_STEPS)
    }

    /// Loudness range in LU. It needs at least one 3 s window above the gate.
    pub(crate) fn range_lu(&self) -> Option<f64> {
        let absolute = 10.0_f64.powf((ABSOLUTE_GATE - LOUDNESS_OFFSET) / 10.0);
        let mean = self.mean_over(SHORT_TERM_STEPS, absolute)?;
        let gate = absolute.max(mean / 100.0);
        let mut levels: Vec<f64> = self
            .windows(SHORT_TERM_STEPS)
            .filter(|&power| power > gate)
            .filter_map(lufs)
            .collect();
        levels.sort_by(f64::total_cmp);
        let at = |share: f64| levels[((levels.len() - 1) as f64 * share).round() as usize];
        (!levels.is_empty()).then(|| at(0.95) - at(0.10))
    }

    /// Position of the true peak, counted from the first metered frame.
    pub(crate) fn peak_frame(&self) -> u64 {
        // The interpolation filter is centered six samples behind its newest input.
        self.peak.at.saturating_sub(6)
    }

    pub(crate) fn report(
        &self,
        target_lufs: f64,
        target_true_peak_dbtp: f64,
    ) -> EpisodeAudioReport {
        let absolute = 10.0_f64.powf((ABSOLUTE_GATE - LOUDNESS_OFFSET) / 10.0);
        let integrated_lufs = self
            .mean_over(MOMENTARY_STEPS, absolute)
            .and_then(|power| self.mean_over(MOMENTARY_STEPS, absolute.max(power / 10.0)))
            .and_then(lufs);
        let mut peak = self.peak.clone();
        for _ in 0..PEAK_TAPS - 1 {
            peak.frame([0.0; 2]);
        }
        let db = |amplitude: f64| (amplitude > 0.0).then(|| 20.0 * amplitude.log10());
        let true_peak_dbtp = db(peak.value.max(self.sample_peak));
        EpisodeAudioReport {
            samples: self.frames,
            clipped_samples: self.clipped,
            original_full_scale_samples: 0,
            integrated_lufs,
            sample_peak_dbfs: db(self.sample_peak),
            true_peak_dbtp,
            target_lufs,
            target_true_peak_dbtp,
            loudness_delta_lu: integrated_lufs.map(|level| level - target_lufs),
            true_peak_above_target: true_peak_dbtp
                .is_some_and(|level| level > target_true_peak_dbtp),
        }
    }

    fn mean_over(&self, steps: usize, threshold: f64) -> Option<f64> {
        let (sum, count) = self
            .windows(steps)
            .filter(|&power| power > threshold)
            .fold((0.0, 0usize), |(sum, count), power| {
                (sum + power, count + 1)
            });
        (count > 0).then(|| sum / count as f64)
    }
}
