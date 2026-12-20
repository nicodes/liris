//! 48 kHz stereo metering from ITU-R BS.1770-5 Annexes 1 and 2.
use super::EpisodeAudioReport;

const STEP: u32 = 4_800;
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
        let output = b0.mul_add(input, self.past[0]);
        self.past = [
            b1 * input - a1 * output + self.past[1],
            b2 * input - a2 * output,
        ];
        output
    }
}

#[derive(Clone, Default)]
struct Peak {
    history: [[f64; 2]; 12],
    head: usize,
    value: f64,
}

impl Peak {
    fn frame(&mut self, stereo: [f64; 2]) {
        self.history[self.head] = stereo;
        for taps in TRUE_PEAK {
            let mut channel = [0.0; 2];
            for (offset, tap) in taps.into_iter().enumerate() {
                let pair = self.history[(self.head + 12 - offset) % 12];
                channel[0] = tap.mul_add(pair[0], channel[0]);
                channel[1] = tap.mul_add(pair[1], channel[1]);
            }
            self.value = self.value.max(channel[0].abs()).max(channel[1].abs());
        }
        self.head = (self.head + 1) % 12;
    }
}

#[derive(Default)]
pub(super) struct Meter {
    shelf: [Biquad; 2],
    high_pass: [Biquad; 2],
    peak: Peak,
    sample_peak: f64,
    energy: f64,
    steps: [f64; 4],
    powers: Vec<f64>,
    frames: u64,
    clipped: u64,
}

impl Meter {
    pub(super) fn frame(&mut self, stereo: [f64; 2], clipped: u64) {
        self.clipped += clipped;
        self.peak.frame(stereo);
        for (i, sample) in stereo.into_iter().enumerate() {
            self.sample_peak = self.sample_peak.max(sample.abs());
            let sample = self.shelf[i].frame(
                sample,
                [
                    1.53512485958697,
                    -2.69169618940638,
                    1.19839281085285,
                    -1.69065929318241,
                    0.73248077421585,
                ],
            );
            let sample = self.high_pass[i].frame(
                sample,
                [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
            );
            self.energy += sample * sample;
        }
        self.frames += 1;
        if self.frames.is_multiple_of(u64::from(STEP)) {
            let steps = self.frames / u64::from(STEP);
            self.steps[((steps - 1) % 4) as usize] = std::mem::take(&mut self.energy);
            if steps >= 4 {
                self.powers
                    .push(self.steps.iter().sum::<f64>() / f64::from(4 * STEP));
            }
        }
    }

    pub(super) fn report(
        &self,
        target_lufs: f64,
        target_true_peak_dbtp: f64,
    ) -> EpisodeAudioReport {
        let absolute = 10.0_f64.powf((ABSOLUTE_GATE - LOUDNESS_OFFSET) / 10.0);
        let integrated_lufs = self
            .mean_over(absolute)
            .and_then(|power| self.mean_over(absolute.max(power / 10.0)))
            .map(|power| LOUDNESS_OFFSET + 10.0 * power.log10());
        let mut peak = self.peak.clone();
        for _ in 0..peak.history.len() - 1 {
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

    fn mean_over(&self, threshold: f64) -> Option<f64> {
        let (sum, count) = self
            .powers
            .iter()
            .filter(|&&power| power > threshold)
            .fold((0.0, 0usize), |(sum, count), power| {
                (sum + power, count + 1)
            });
        (count > 0).then(|| sum / count as f64)
    }
}
