//! Read-only compatibility measurements of the same Float32 samples used by the saved mix audition.
use serde::Serialize;

use super::{
    Document, WavDepth,
    wav::{Format, header},
};

pub const MIN_WINDOW_MS: u32 = 50;
pub const MAX_WINDOW_MS: u32 = 1000;
pub const DEFAULT_WINDOW_MS: u32 = 100;
const ANTICORRELATION: f64 = -0.5;
const MAX_FOLD_POWER_RATIO: f64 = 0.25;

pub fn check_window_ms(window: u32) -> Result<(), String> {
    if !(MIN_WINDOW_MS..=MAX_WINDOW_MS).contains(&window) {
        return Err(format!(
            "Stereo review windows must be {MIN_WINDOW_MS}–{MAX_WINDOW_MS} ms"
        ));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct StereoReview {
    start: u32,
    end: u32,
    sample_rate: u32,
    window_frames: u32,
    method: &'static str,
    overall: Window,
    windows: Vec<Window>,
}

#[derive(Debug, Serialize)]
struct Window {
    start: u32,
    end: u32,
    left: Level,
    right: Level,
    mono: Level,
    stereo_rms: f64,
    mono_relative_db: Option<f64>,
    correlation: Option<f64>,
    warnings: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
struct Level {
    peak: f64,
    peak_sample: Option<u32>,
    rms: f64,
}

#[derive(Default)]
struct Energy {
    sum: f64,
    peak: f64,
    peak_sample: Option<u32>,
}

impl Energy {
    fn add(&mut self, sample: f64, at: u32) {
        self.sum += sample * sample;
        if sample.abs() > self.peak {
            self.peak = sample.abs();
            self.peak_sample = Some(at);
        }
    }

    fn level(&self, frames: f64) -> Level {
        Level {
            peak: self.peak,
            peak_sample: self.peak_sample,
            rms: (self.sum / frames).sqrt(),
        }
    }
}

#[derive(Default)]
struct Measure {
    left: Energy,
    right: Energy,
    mono: Energy,
    cross: f64,
}

impl Measure {
    fn add(&mut self, left: f64, right: f64, at: u32) {
        self.left.add(left, at);
        self.right.add(right, at);
        self.mono.add(fold(left, right), at);
        self.cross += left * right;
    }

    fn finish(&self, start: u32, end: u32) -> Window {
        let frames = f64::from(end - start);
        let stereo_power = (self.left.sum + self.right.sum) * 0.5;
        let correlation = (self.left.sum > 0.0 && self.right.sum > 0.0)
            .then(|| (self.cross / (self.left.sum * self.right.sum).sqrt()).clamp(-1.0, 1.0));
        let ratio = (stereo_power > 0.0).then(|| self.mono.sum / stereo_power);
        let mut warnings = Vec::new();
        if stereo_power == 0.0 {
            warnings.push("silence");
        } else if self.left.sum == 0.0 {
            warnings.push("left-silent");
        } else if self.right.sum == 0.0 {
            warnings.push("right-silent");
        }
        if ratio == Some(0.0) {
            warnings.push("mono-silent");
        }
        if correlation.is_some_and(|value| value <= ANTICORRELATION)
            && ratio.is_some_and(|value| value <= MAX_FOLD_POWER_RATIO)
        {
            warnings.push("antiphase-cancellation");
        }
        if self.left.peak.max(self.right.peak) > 1.0 {
            warnings.push("stereo-over-full-scale");
        }
        Window {
            start,
            end,
            left: self.left.level(frames),
            right: self.right.level(frames),
            mono: self.mono.level(frames),
            stereo_rms: (stereo_power / frames).sqrt(),
            mono_relative_db: ratio
                .filter(|&value| value > 0.0)
                .map(|value| 10.0 * value.log10()),
            correlation,
            warnings,
        }
    }
}

fn fold(left: f64, right: f64) -> f64 {
    (left + right) * 0.5
}

fn frames(wav: &[u8]) -> impl Iterator<Item = [f64; 2]> + '_ {
    let decode = WavDepth::Float32.decoder();
    wav[WavDepth::Float32.header_bytes()..]
        .chunks_exact(8)
        .map(move |frame| [decode(&frame[..4]), decode(&frame[4..])])
}

impl Document {
    pub fn review_stereo_mix(
        &self,
        start: u32,
        end: u32,
        window_ms: u32,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<StereoReview, String> {
        check_window_ms(window_ms)?;
        let range = self.mix_audition_range(start, end)?;
        let window_frames = range.sample_rate * window_ms / 1000;
        let wav = self.render_mix_audition(start, end, &mut cancelled)?;
        let mut signal = frames(&wav);
        let mut total = Measure::default();
        let mut windows = Vec::with_capacity(range.frames.div_ceil(window_frames) as usize);
        for first in (start..end).step_by(window_frames as usize) {
            if cancelled() {
                return Err("Stereo mix review cancelled".into());
            }
            let last = (first + window_frames).min(end);
            let mut current = Measure::default();
            for at in first..last {
                let [left, right] = signal
                    .next()
                    .expect("native audition has the exact range length");
                current.add(left, right, at);
                total.add(left, right, at);
            }
            windows.push(current.finish(first, last));
        }
        Ok(StereoReview {
            start,
            end,
            sample_rate: range.sample_rate,
            window_frames,
            method: "Float32 saved stereo mix; mono=(L+R)/2; RMS reference=sqrt((mean(L²)+mean(R²))/2); zero-lag normalized dot product without DC removal",
            overall: total.finish(start, end),
            windows,
        })
    }

    pub fn render_mono_review(
        &self,
        start: u32,
        end: u32,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let range = self.mix_audition_range(start, end)?;
        let stereo = self.render_mix_audition(start, end, &mut cancelled)?;
        let mut output = header(Format {
            sample_rate: range.sample_rate,
            channels: 1,
            frames: range.frames,
            depth: WavDepth::Float32,
        });
        for (index, [left, right]) in frames(&stereo).enumerate() {
            if index % 1024 == 0 && cancelled() {
                return Err("Mono mix audition cancelled".into());
            }
            WavDepth::Float32.encode(fold(left, right), &mut output, "Mono mix audition")?;
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fixture(rate: u32, data: &[[f32; 2]]) -> Document {
        let mut wav = header(Format {
            sample_rate: rate,
            channels: 2,
            frames: data.len() as u32,
            depth: WavDepth::Float32,
        });
        for frame in data {
            wav.extend(frame.iter().flat_map(|sample| sample.to_le_bytes()));
        }
        Document::from_wav(&wav, "compatibility").unwrap()
    }

    #[test]
    fn distinguishes_correlated_antiphase_one_sided_and_silent_windows() {
        let mut data = Vec::new();
        for stereo in [[0.25, 0.25], [0.25, -0.25], [0.25, 0.], [0., 0.]] {
            data.extend([stereo; 2400]);
        }
        data.push([0., 0.]);
        let doc = fixture(48_000, &data);
        let before = doc.inspect();
        let report = doc.review_stereo_mix(0, 9601, 50, || false).unwrap();
        assert_eq!(report.windows.len(), 5);
        let same = &report.windows[0];
        assert_eq!(same.correlation, Some(1.0));
        assert_eq!(same.mono_relative_db, Some(0.0));
        assert_eq!(same.left.peak_sample, Some(0));
        assert!(same.warnings.is_empty());
        let opposite = &report.windows[1];
        assert_eq!(opposite.correlation, Some(-1.0));
        assert_eq!(opposite.mono_relative_db, None);
        assert_eq!(opposite.mono.rms, 0.0);
        assert_eq!(opposite.warnings, ["mono-silent", "antiphase-cancellation"]);
        let one = &report.windows[2];
        assert_eq!(one.correlation, None);
        assert_eq!(one.mono.peak_sample, Some(4800));
        assert!((one.mono_relative_db.unwrap() + 3.010_299_956_64).abs() < 1e-10);
        assert_eq!(one.warnings, ["right-silent"]);
        let last = &report.windows[4];
        assert_eq!((last.start, last.end), (9600, 9601));
        assert_eq!(last.warnings, ["silence"]);
        assert_eq!(last.mono.peak_sample, None);
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn mono_is_exact_average_of_the_rendered_window_including_effect_history() {
        let source: Vec<_> = (0..5000)
            .map(|i| {
                if i % 3 == 0 {
                    [0.25, -0.0625]
                } else {
                    [-0.125, 0.25]
                }
            })
            .collect();
        let mut doc = fixture(44_100, &source);
        doc.edit(&[
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
                "gain_keys":[{"frame":220,"value":-4.5}],"low_pass_hz":2200,"echo":{"delay_ms":5,"mix":0.35}
            }})
        ]).unwrap();
        let before = doc.inspect();
        let whole = doc
            .bounce_wav_with_depth(None, None, WavDepth::Float32)
            .unwrap();
        let stereo: Vec<_> = frames(&whole).skip(702).take(2210).collect();
        let mono = doc.render_mono_review(702, 2912, || false).unwrap();
        let expected: Vec<_> = stereo
            .iter()
            .flat_map(|[l, r]| (fold(*l, *r) as f32).to_le_bytes())
            .collect();
        assert_eq!(&mono[WavDepth::Float32.header_bytes()..], expected);
        let review = doc.review_stereo_mix(702, 2912, 50, || false).unwrap();
        assert_eq!(review.window_frames, 2205);
        assert_eq!(
            (review.windows[1].start, review.windows[1].end),
            (2907, 2912)
        );
        let maximum = stereo
            .iter()
            .map(|sample| sample[0].abs())
            .fold(0.0, f64::max);
        assert_eq!(review.overall.left.peak, maximum);
        assert_eq!(doc.inspect(), before);
        assert!(doc.review_stereo_mix(0, 20, 49, || false).is_err());
        assert!(doc.review_stereo_mix(20, 20, 50, || false).is_err());
        assert!(
            doc.review_stereo_mix(920, 1200, 50, || true)
                .unwrap_err()
                .contains("cancelled")
        );
    }
}
