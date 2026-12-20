//! Parent-only monitoring of an already validated offline plug-in block.
use serde_json::{Value, json};

use super::{BLOCK, Monitor, STRIDE};

pub(super) struct MonitorMix {
    input: [u8; BLOCK * STRIDE],
    wet: f64,
    gain: f64,
}

impl MonitorMix {
    pub(super) fn new(settings: Monitor) -> Self {
        Self {
            input: [0; BLOCK * STRIDE],
            wet: settings.wet,
            gain: 10_f64.powf(settings.gain_db / 20.0),
        }
    }

    pub(super) fn save_input(&mut self, block: &[u8]) {
        self.input[..block.len()].copy_from_slice(block);
    }

    pub(super) fn process(&self, start_frame: u32, block: &mut [u8]) -> Value {
        let mut input_peak = [0.0_f32; 2];
        let mut processed_peak = [0.0_f32; 2];
        let mut monitor_peak = [0.0_f32; 2];
        let mut input_over_full_scale = [0; 2];
        let mut processed_over_full_scale = [0; 2];
        let mut mixed_over_full_scale = [0; 2];
        let mut output_clipped_samples = [0; 2];
        let len = block.len();
        let dry = 1.0 - self.wet;
        for (index, (sample, input)) in block
            .chunks_exact_mut(4)
            .zip(self.input[..len].chunks_exact(4))
            .enumerate()
        {
            let channel = index % 2;
            let input = f32::from_le_bytes(input.try_into().expect("one PCM sample"));
            let processed = f32::from_le_bytes((&*sample).try_into().expect("one PCM sample"));
            let mixed = dry * f64::from(input) + self.wet * f64::from(processed);
            let adjusted = mixed * self.gain;
            let emitted = adjusted.clamp(-1.0, 1.0) as f32;
            input_peak[channel] = input_peak[channel].max(input.abs());
            processed_peak[channel] = processed_peak[channel].max(processed.abs());
            monitor_peak[channel] = monitor_peak[channel].max(emitted.abs());
            input_over_full_scale[channel] += u32::from(input.abs() > 1.0);
            processed_over_full_scale[channel] += u32::from(processed.abs() > 1.0);
            mixed_over_full_scale[channel] += u32::from(mixed.abs() > 1.0);
            output_clipped_samples[channel] += u32::from(adjusted.abs() > 1.0);
            sample.copy_from_slice(&emitted.to_le_bytes());
        }
        json!({
            "status":"meter","version":1,"start_frame":start_frame,"frames":len / STRIDE,
            "input_peak":input_peak,"processed_peak":processed_peak,"monitor_peak":monitor_peak,
            "input_over_full_scale":input_over_full_scale,
            "processed_over_full_scale":processed_over_full_scale,
            "mixed_over_full_scale":mixed_over_full_scale,
            "output_clipped_samples":output_clipped_samples
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(samples: &[f32]) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect()
    }

    #[test]
    fn attenuates_float_overages_before_clamping_and_reports_transmitted_peaks() {
        for (gain_db, expected_clip) in [(-12.0, [0, 0]), (0.0, [1, 1])] {
            let mut monitoring = MonitorMix::new(Monitor { wet: 0.5, gain_db });
            monitoring.save_input(&block(&[0.5, -1.25, 0.25, 0.0]));
            let mut emitted = block(&[2.0, -1.75, 0.75, 1.0]);
            let meter = monitoring.process(1024, &mut emitted);
            let expected: Vec<_> = [1.25_f64, -1.5, 0.5, 0.5]
                .iter()
                .map(|sample| (sample * 10_f64.powf(gain_db / 20.0)).clamp(-1.0, 1.0) as f32)
                .collect();
            assert_eq!(emitted, block(&expected));
            assert_eq!(meter["start_frame"], 1024);
            assert_eq!(meter["frames"], 2);
            assert_eq!(meter["input_peak"], json!([0.5, 1.25]));
            assert_eq!(meter["processed_peak"], json!([2.0, 1.75]));
            assert_eq!(meter["input_over_full_scale"], json!([0, 1]));
            assert_eq!(meter["processed_over_full_scale"], json!([1, 1]));
            assert_eq!(meter["mixed_over_full_scale"], json!([1, 1]));
            assert_eq!(meter["output_clipped_samples"], json!(expected_clip));
            assert_eq!(
                meter["monitor_peak"],
                json!([expected[0], expected[1].abs()])
            );
        }
    }
}
