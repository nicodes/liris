//! A deterministic, low-level file reference for offline return measurements.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Options;
use crate::audio::wav::{Format, WavDepth, header};

const VERSION: u32 = 1;
const DURATION_MS: u32 = 2500;
const PACKET_MS: u32 = 120;
const WINDOW_MS: u32 = 80;
const WINDOW_INSET_MS: u32 = 20;
const PACKETS_MS: [u32; 3] = [120, 850, 1690];
const PEAK_PCM16: i16 = 1024;
pub const SETTINGS_MAX_BYTES: usize = 4096;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReturnTestSettings {
    pub version: u32,
    pub sample_rate: u32,
    pub reference_frames: u32,
    pub reference_channels: u16,
    pub reference_sha256: String,
    pub peak_pcm16: i16,
    pub max_delay_ms: u32,
    pub window_ms: u32,
    pub starts: [u32; 3],
    pub minimum_return_frames: u32,
}

pub struct ReturnTest {
    pub settings: ReturnTestSettings,
    pub wav: Vec<u8>,
}

impl ReturnTest {
    /// Publishes the generated WAV at a new destination.
    pub fn write_reference(&self, path: &Path) -> Result<(), String> {
        crate::project::store(path, &self.wav, false).map_err(|error| error.to_string())
    }
}

pub fn prepare_return_test(sample_rate: u32, max_delay_ms: u32) -> Result<ReturnTest, String> {
    if !matches!(sample_rate, 44_100 | 48_000) {
        return Err("Return test reference requires a 44100 or 48000 Hz sample rate".into());
    }
    if !(4..=500).contains(&max_delay_ms) {
        return Err("Return test searches between 4 and 500 ms of delay".into());
    }
    let frames = |ms| sample_rate * ms / 1000;
    let reference_frames = frames(DURATION_MS);
    let packet_frames = frames(PACKET_MS) as usize;
    let ramp = frames(10) as usize;
    let mut signal = vec![0i16; reference_frames as usize];
    for (number, packet) in PACKETS_MS.into_iter().enumerate() {
        let start = frames(packet) as usize;
        write_packet(
            &mut signal[start..start + packet_frames],
            ramp,
            0x7fe0_17ac ^ ((number as u32 + 1) * 0x184e_90f3),
        );
    }
    let mut wav = header(Format {
        sample_rate,
        channels: 1,
        frames: reference_frames,
        depth: WavDepth::Pcm16,
    });
    wav.extend(signal.into_iter().flat_map(i16::to_le_bytes));
    let starts = PACKETS_MS.map(|ms| frames(ms + WINDOW_INSET_MS));
    let minimum_return_frames = starts[2] + frames(WINDOW_MS) + frames(max_delay_ms);
    let settings = ReturnTestSettings {
        version: VERSION,
        sample_rate,
        reference_frames,
        reference_channels: 1,
        reference_sha256: format!("{:x}", Sha256::digest(&wav)),
        peak_pcm16: PEAK_PCM16,
        max_delay_ms,
        window_ms: WINDOW_MS,
        starts,
        minimum_return_frames,
    };
    Ok(ReturnTest { settings, wav })
}

fn write_packet(output: &mut [i16], ramp: usize, mut seed: u32) {
    let last = output.len() - 1;
    let mut history = [0i64; 3];
    for (i, sample) in output.iter_mut().enumerate() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        history[i % 3] = i64::from((seed >> 16) as i32 - 32_768);
        let taper = i.min(last - i).min(ramp) as i64;
        let filtered = history.iter().sum::<i64>();
        *sample = (filtered * i64::from(PEAK_PCM16) * taper / (3 * 32_768 * ramp as i64)) as i16;
    }
}

impl ReturnTestSettings {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > SETTINGS_MAX_BYTES {
            return Err("Return test settings exceed 4 KiB".into());
        }
        serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid Return test settings: {error}"))
    }

    /// Presets bind exact file bytes to the corresponding authored windows.
    pub fn measurement_options(
        &self,
        reference: &[u8],
        return_channel: u16,
        same_origin: bool,
    ) -> Result<Options, String> {
        let prepared = prepare_return_test(self.sample_rate, self.max_delay_ms)?;
        if *self != prepared.settings || reference != prepared.wav.as_slice() {
            return Err(
                "Return test settings and the original generated reference WAV must match exactly"
                    .into(),
            );
        }
        Ok(Options {
            same_origin,
            reference_channel: 0,
            return_channel,
            max_delay_ms: self.max_delay_ms,
            window_ms: self.window_ms,
            starts: Some(self.starts.to_vec()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::roundtrip::measure;
    use crate::audio::wav::parse;

    #[test]
    fn authored_return_reference_is_quiet_with_three_separated_unique_windows() {
        for rate in [44_100, 48_000] {
            let prepared = prepare_return_test(rate, 500).unwrap();
            let repeated = prepare_return_test(rate, 500).unwrap();
            assert_eq!(prepared.settings, repeated.settings);
            assert_eq!(prepared.wav, repeated.wav);
            let (format, samples, _) = parse(&prepared.wav).unwrap();
            assert_eq!(
                (format.sample_rate, format.channels, format.frames),
                (rate, 1, rate * 5 / 2)
            );
            let values = samples
                .chunks_exact(2)
                .map(|sample| i16::from_le_bytes(sample.try_into().unwrap()))
                .collect::<Vec<_>>();
            assert!(values.iter().all(|value| value.abs() <= PEAK_PCM16));
            assert!(
                values[..(rate / 10) as usize]
                    .iter()
                    .all(|&value| value == 0)
            );
            assert!(
                values[(rate * 2) as usize..]
                    .iter()
                    .all(|&value| value == 0)
            );
            let length = (rate * WINDOW_MS / 1000) as usize;
            let windows = prepared
                .settings
                .starts
                .map(|start| &values[start as usize..start as usize + length]);
            for pair in windows.windows(2) {
                assert_ne!(pair[0], pair[1]);
                assert!(pair[0].iter().any(|value| value.abs() > 300));
            }
            assert!(
                prepared
                    .settings
                    .starts
                    .windows(2)
                    .all(|pair| pair[1] - pair[0] > rate * 580 / 1000)
            );
            let json = serde_json::to_vec(&prepared.settings).unwrap();
            let settings = ReturnTestSettings::read(&json).unwrap();
            assert_eq!(
                settings
                    .measurement_options(&prepared.wav, 0, true)
                    .unwrap()
                    .starts,
                Some(prepared.settings.starts.to_vec())
            );
            let mut wrong = prepared.wav.clone();
            wrong[60] ^= 1;
            assert!(settings.measurement_options(&wrong, 0, true).is_err());
            assert!(prepare_return_test(96_000, 500).is_err());
            assert!(prepare_return_test(48_000, 501).is_err());
        }
    }

    #[test]
    fn generated_test_detects_offset_inversion_and_nonconstant_returns() {
        let prepared = prepare_return_test(44_100, 24).unwrap();
        let settings = &prepared.settings;
        let (format, samples, _) = parse(&prepared.wav).unwrap();
        let options = settings
            .measurement_options(&prepared.wav, 0, true)
            .unwrap();
        let mut returned = header(format);
        returned.resize(returned.len() + samples.len(), 0);
        let start = returned.len() - samples.len();
        let length = (format.sample_rate * WINDOW_MS / 1000) as usize;
        for delays in [[137; 3], [137, 140, 145]] {
            returned[start..].fill(0);
            for (from, delay) in settings.starts.into_iter().zip(delays) {
                let from = from as usize;
                let first = start + (from + delay) * 2;
                for (target, source) in returned[first..first + length * 2]
                    .chunks_exact_mut(2)
                    .zip(samples[from * 2..(from + length) * 2].chunks_exact(2))
                {
                    let sample = i16::from_le_bytes(source.try_into().unwrap());
                    target.copy_from_slice(&(-sample / 2).to_le_bytes());
                }
            }
            let report = measure(&prepared.wav, &returned, &options, || false).unwrap();
            assert!(
                report
                    .windows
                    .iter()
                    .all(|window| window.polarity == Some("inverted"))
            );
            if delays[0] == delays[2] {
                assert_eq!(report.delay_frames, Some(137));
                assert_eq!(report.spread_frames, Some(0));
            } else {
                assert_eq!(report.status, "inconsistent");
                assert_eq!(report.delay_frames, None);
                assert_eq!(report.first_to_last_change_frames, Some(8));
            }
        }
    }
}
