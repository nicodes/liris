//! Delay of an explicitly aligned pair of stored signals.

use serde::{Deserialize, Serialize};

use super::wav::{Format, parse};
use super::waveform_sync::{
    MIN_MARGIN, MIN_MATCH, SAMPLE_TIE, center, normalized_scores, strongest,
};

mod reference;
pub use reference::{ReturnTest, ReturnTestSettings, SETTINGS_MAX_BYTES, prepare_return_test};

pub const MAX_WAV_BYTES: usize = 4 * 1024 * 1024;
const MAX_WINDOWS: usize = 8;

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub same_origin: bool,
    pub reference_channel: u16,
    pub return_channel: u16,
    pub max_delay_ms: u32,
    pub window_ms: u32,
    pub starts: Option<Vec<u32>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            same_origin: false,
            reference_channel: 0,
            return_channel: 0,
            max_delay_ms: 100,
            window_ms: 125,
            starts: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub basis: &'static str,
    pub sample_rate: u32,
    pub reference_frames: u32,
    pub return_frames: u32,
    pub reference_channel: u16,
    pub return_channel: u16,
    pub maximum_delay_frames: u32,
    pub distinct_separation_frames: u32,
    pub status: &'static str,
    pub delay_frames: Option<u32>,
    pub delay_ms: Option<f64>,
    pub spread_frames: Option<u32>,
    pub first_to_last_change_frames: Option<i64>,
    pub windows: Vec<Window>,
}

#[derive(Debug, Serialize)]
pub struct Peak {
    pub delay_frames: u32,
    pub delay_ms: f64,
    pub correlation: f64,
}

#[derive(Debug, Serialize)]
pub struct Window {
    pub reference_start: u32,
    pub frames: u32,
    pub status: &'static str,
    pub best: Option<Peak>,
    pub second: Option<Peak>,
    pub margin: Option<f64>,
    pub signed_gain: Option<f64>,
    pub gain_db: Option<f64>,
    pub polarity: Option<&'static str>,
}

struct Signal<'a> {
    format: Format,
    bytes: &'a [u8],
    channel: u16,
}

impl<'a> Signal<'a> {
    fn read(bytes: &'a [u8], channel: u16, label: &str) -> Result<Self, String> {
        if bytes.len() > MAX_WAV_BYTES {
            return Err(format!("{label} WAV exceeds 4 MiB"));
        }
        let (format, bytes, _) = parse(bytes).map_err(|error| format!("{label} WAV: {error}"))?;
        if !matches!(format.sample_rate, 44_100 | 48_000) {
            return Err(format!("{label} WAV must use 44100 or 48000 Hz"));
        }
        if channel >= format.channels {
            return Err(format!("{label} channel {channel} is unavailable"));
        }
        Ok(Self {
            format,
            bytes,
            channel,
        })
    }

    fn window(&self, start: u32, length: u32) -> Vec<f64> {
        let stride = self.format.stride();
        let offset = usize::from(self.channel) * self.format.depth.sample_bytes();
        let decode = self.format.depth.decoder();
        self.bytes[(start as usize * stride)..((start + length) as usize * stride)]
            .chunks_exact(stride)
            .map(|frame| decode(&frame[offset..]))
            .collect()
    }
}

pub fn measure(
    reference: &[u8],
    returned: &[u8],
    options: &Options,
    cancelled: impl Fn() -> bool,
) -> Result<Report, String> {
    if !options.same_origin {
        return Err("Confirm that frame zero of both WAVs is the same instant on one clock".into());
    }
    if !(4..=500).contains(&options.max_delay_ms) || !(64..=250).contains(&options.window_ms) {
        return Err("Search 4–500 ms of delay and use 64–250 ms comparison windows".into());
    }

    let reference = Signal::read(reference, options.reference_channel, "Reference")?;
    let returned = Signal::read(returned, options.return_channel, "Return")?;
    let rate = reference.format.sample_rate;
    if rate != returned.format.sample_rate {
        return Err("Reference and return WAVs must have the same sample rate".into());
    }
    let length = rate * options.window_ms / 1000;
    let maximum = rate * options.max_delay_ms / 1000;
    let separation = rate.div_ceil(500);
    let last = reference
        .format
        .frames
        .saturating_sub(length)
        .min(returned.format.frames.saturating_sub(length + maximum));
    if reference.format.frames < length || returned.format.frames < length + maximum {
        return Err(
            "The WAVs must contain a complete comparison window and the full return search".into(),
        );
    }
    let starts = if let Some(starts) = &options.starts {
        if starts.is_empty()
            || starts.len() > MAX_WINDOWS
            || starts.iter().any(|&start| start > last)
        {
            return Err("Specify 1–8 window starts within both WAVs and leave room for the full delay search".into());
        }
        if starts.windows(2).any(|pair| pair[1] < pair[0] + length) {
            return Err(
                "Window starts must increase and the reference windows must not overlap".into(),
            );
        }
        starts.clone()
    } else {
        if last < 2 * length {
            return Err("The WAVs are too short for three separated windows; choose an explicit start for one window".into());
        }
        vec![0, last / 2, last]
    };

    let to_ms = |frames: u32| f64::from(frames) * 1000.0 / f64::from(rate);
    let mut windows = Vec::with_capacity(starts.len());
    for start in starts {
        if cancelled() {
            return Err("Round-trip signal analysis cancelled".into());
        }
        let needle = reference.window(start, length);
        let haystack = returned.window(start, length + maximum);
        windows.push(compare(
            start,
            length,
            separation as usize,
            needle,
            haystack,
            to_ms,
        ));
    }
    let mut valid = windows
        .iter()
        .filter(|window| window.status == "matched")
        .map(|window| {
            window
                .best
                .as_ref()
                .expect("matched window has a peak")
                .delay_frames
        });
    let first = valid.next();
    let (spread, drift) = first.map_or((None, None), |first| {
        let (lo, hi, last) = valid.fold((first, first, first), |(lo, hi, _), delay| {
            (lo.min(delay), hi.max(delay), delay)
        });
        (Some(hi - lo), Some(i64::from(last) - i64::from(first)))
    });
    let complete = windows.iter().all(|window| window.status == "matched");
    let delay = first.filter(|_| complete && spread == Some(0));
    Ok(Report {
        basis: "Relative signal delay in two WAVs with a user-confirmed common frame-zero origin",
        sample_rate: rate,
        reference_frames: reference.format.frames,
        return_frames: returned.format.frames,
        reference_channel: reference.channel,
        return_channel: returned.channel,
        maximum_delay_frames: maximum,
        distinct_separation_frames: separation,
        status: if !complete {
            "unreliable"
        } else if delay.is_some() {
            "matched"
        } else {
            "inconsistent"
        },
        delay_frames: delay,
        delay_ms: delay.map(to_ms),
        spread_frames: spread.filter(|_| complete && windows.len() > 1),
        first_to_last_change_frames: drift.filter(|_| complete && windows.len() > 1),
        windows,
    })
}

fn compare(
    start: u32,
    length: u32,
    separation: usize,
    mut needle: Vec<f64>,
    mut haystack: Vec<f64>,
    to_ms: impl Fn(u32) -> f64,
) -> Window {
    let mut result = Window {
        reference_start: start,
        frames: length,
        status: "silent-reference",
        best: None,
        second: None,
        margin: None,
        signed_gain: None,
        gain_db: None,
        polarity: None,
    };
    let Ok(scores) = normalized_scores(needle.clone(), haystack.clone()) else {
        return result;
    };
    // Skip invalid negative-infinity windows before taking the absolute value.
    let candidates = || {
        scores
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, score)| score.is_finite())
            .map(|(index, score)| (index, score.abs()))
    };
    let Some((index, strength)) = strongest(candidates()) else {
        result.status = "silent-return";
        return result;
    };
    let peak = |index: usize| Peak {
        delay_frames: index as u32,
        delay_ms: to_ms(index as u32),
        correlation: scores[index],
    };
    let second = strongest(candidates().filter(|(i, _)| i.abs_diff(index) >= separation));
    result.best = Some(peak(index));
    result.second = second.map(|(i, _)| peak(i));
    result.margin = second.map(|(_, score)| strength - score);
    let tied = candidates().any(|(i, score)| i != index && strength - score <= SAMPLE_TIE);
    result.status = if strength < MIN_MATCH {
        "weak"
    } else if tied || result.margin.is_some_and(|margin| margin < MIN_MARGIN) {
        "ambiguous"
    } else if second.is_none() {
        "no-distinct-candidate"
    } else {
        "matched"
    };
    if result.status == "matched" {
        let slice = &mut haystack[index..index + needle.len()];
        center(slice);
        center(&mut needle);
        let energy = needle.iter().map(|x| x * x).sum::<f64>();
        let gain = needle.iter().zip(slice).map(|(x, y)| x * *y).sum::<f64>() / energy;
        result.signed_gain = Some(gain);
        result.gain_db = Some(20.0 * gain.abs().log10());
        result.polarity = Some(if gain < 0.0 { "inverted" } else { "same" });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::wav::{WavDepth, header};

    fn source(length: usize) -> Vec<i16> {
        let mut seed = 351_u32;
        (0..length)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as i16 / 2
            })
            .collect()
    }

    fn pcm(rate: u32, samples: &[i16], right: bool) -> Vec<u8> {
        let mut wav = header(Format {
            sample_rate: rate,
            channels: if right { 2 } else { 1 },
            frames: samples.len() as u32,
            depth: WavDepth::Pcm16,
        });
        for &sample in samples {
            if right {
                wav.extend_from_slice(&[0, 0]);
            }
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        wav
    }

    #[test]
    fn roundtrip_recovers_delay_inversion_and_gain_at_both_rates() {
        for (rate, delay) in [(48_000, 173), (44_100, 91)] {
            let reference = source(rate as usize);
            let noise = source(rate as usize + delay);
            let mut returned = noise.iter().map(|value| value / 300).collect::<Vec<_>>();
            for (value, &original) in returned[delay..].iter_mut().zip(&reference) {
                *value += -original / 3 + 80;
            }
            let options = Options {
                same_origin: true,
                reference_channel: 1,
                max_delay_ms: 14,
                ..Options::default()
            };
            let report = measure(
                &pcm(rate, &reference, true),
                &pcm(rate, &returned, false),
                &options,
                || false,
            )
            .unwrap();
            assert_eq!(report.status, "matched");
            assert_eq!(report.delay_frames, Some(delay as u32));
            assert_eq!(
                report.delay_ms,
                Some(delay as f64 * 1000.0 / f64::from(rate))
            );
            assert_eq!(report.spread_frames, Some(0));
            assert_eq!(report.windows.len(), 3);
            for window in report.windows {
                assert_eq!(window.status, "matched");
                assert_eq!(window.polarity, Some("inverted"));
                assert!((window.signed_gain.unwrap() + 1.0 / 3.0).abs() < 0.002);
                assert!(window.best.unwrap().correlation < -0.999);
                assert!(window.margin.unwrap() > 0.8);
            }
        }
    }

    #[test]
    fn roundtrip_reports_drift_and_refuses_ambiguous_or_invalid_inputs() {
        let rate = 48_000;
        let starts = [0, 5_000, 10_000];
        let mut options = Options {
            same_origin: true,
            max_delay_ms: 20,
            window_ms: 64,
            starts: Some(starts.to_vec()),
            ..Options::default()
        };
        let reference = source(15_000);
        let length = (rate * options.window_ms / 1000) as usize;
        let mut returned = vec![0; 16_000];
        for (&start, delay) in starts.iter().zip([100, 102, 104]) {
            let start = start as usize;
            returned[start + delay..start + delay + length]
                .copy_from_slice(&reference[start..start + length]);
        }
        let reference = pcm(rate, &reference, false);
        let returned = pcm(rate, &returned, false);
        let report = measure(&reference, &returned, &options, || false).unwrap();
        assert_eq!(report.status, "inconsistent");
        assert_eq!(report.spread_frames, Some(4));
        assert_eq!(report.first_to_last_change_frames, Some(4));
        assert!(report.delay_frames.is_none());

        let base = source(240);
        let repeated = base.into_iter().cycle().take(18_000).collect::<Vec<_>>();
        let repeated = pcm(rate, &repeated, false);
        let report = measure(&repeated, &repeated, &options, || false).unwrap();
        assert_eq!(report.status, "unreliable");
        assert!(
            report
                .windows
                .iter()
                .all(|window| window.status == "ambiguous")
        );
        let silent = pcm(rate, &[0; 15_000], false);
        let report = measure(&silent, &returned, &options, || false).unwrap();
        assert!(
            report
                .windows
                .iter()
                .all(|window| window.status == "silent-reference")
        );
        assert!(
            measure(&reference, &returned, &options, || true)
                .unwrap_err()
                .contains("cancelled")
        );
        let different_rate = pcm(44_100, &[0; 15_000], false);
        assert!(
            measure(&reference, &different_rate, &options, || false)
                .unwrap_err()
                .contains("same sample rate")
        );
        options.starts = Some(vec![0, 100]);
        assert!(
            measure(&reference, &returned, &options, || false)
                .unwrap_err()
                .contains("not overlap")
        );
        options.same_origin = false;
        assert!(measure(&reference, &returned, &options, || false).is_err());
    }
}
