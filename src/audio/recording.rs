//! Bounded, normalized audio takes from an external PCM producer.
use std::f64::consts::PI;

mod monitor;
pub use monitor::{MonitorFilterPlan, MonitorMeter, MonitorOptions};

use super::{
    Document, WavPlacement,
    wav::{Format, WavDepth, Wave},
};

pub const RECORDING_MAX_SECONDS: u32 = 30;
pub const PCM_CAPTURE_MIN_RATE: u32 = 8_000;
pub const PCM_CAPTURE_MAX_RATE: u32 = 96_000;
pub const PCM_CAPTURE_MAX_BYTES: usize =
    (RECORDING_MAX_SECONDS * PCM_CAPTURE_MAX_RATE * 8) as usize;
pub const PCM_CAPTURE_FORMATS: [&str; 3] = ["s16le", "s24le", "f32le"];

const PHASES: usize = 512;
const TAPS: usize = 32;

/// The external producer's interleaved, little-endian PCM format.
#[derive(Clone, Copy)]
pub struct PcmCapture {
    rate: u32,
    channels: u16,
    depth: WavDepth,
}

impl PcmCapture {
    pub fn new(rate: u32, channels: u16, format: &str) -> Result<Self, String> {
        if !(PCM_CAPTURE_MIN_RATE..=PCM_CAPTURE_MAX_RATE).contains(&rate)
            || !matches!(channels, 1 | 2)
        {
            return Err(format!(
                "PCM capture requires one or two channels at {PCM_CAPTURE_MIN_RATE} to {PCM_CAPTURE_MAX_RATE} Hz"
            ));
        }
        let depth = match format {
            "s16le" => WavDepth::Pcm16,
            "s24le" => WavDepth::Pcm24,
            "f32le" => WavDepth::Float32,
            _ => return Err("PCM capture format must be s16le, s24le, or f32le".into()),
        };
        Ok(Self {
            rate,
            channels,
            depth,
        })
    }

    pub fn stride(self) -> usize {
        usize::from(self.channels) * self.depth.sample_bytes()
    }

    pub fn input_rate(self) -> u32 {
        self.rate
    }

    pub fn channels(self) -> u16 {
        self.channels
    }

    pub fn format(self) -> &'static str {
        match self.depth {
            WavDepth::Pcm16 => "s16le",
            WavDepth::Pcm24 => "s24le",
            WavDepth::Float32 => "f32le",
        }
    }

    pub fn max_frames(self) -> u32 {
        self.rate * RECORDING_MAX_SECONDS
    }

    pub fn max_bytes(self) -> usize {
        self.max_frames() as usize * self.stride()
    }

    pub(crate) fn placement(
        self,
        document: &Document,
        bytes: &[u8],
        id: &str,
        start: u32,
    ) -> Result<WavPlacement, String> {
        super::validate_id(id)?;
        let stride = self.stride();
        if bytes.is_empty() || !bytes.len().is_multiple_of(stride) {
            return Err("PCM take must contain complete, nonempty interleaved frames".into());
        }
        if bytes.len() > self.max_bytes() {
            return Err(format!("PCM take exceeds {RECORDING_MAX_SECONDS} seconds"));
        }
        let decode = self.depth.decoder();
        if self.depth == WavDepth::Float32
            && bytes
                .chunks_exact(4)
                .any(|sample| !(-1.0..=1.0).contains(&decode(sample)))
        {
            return Err("PCM float samples must be finite and between -1 and 1".into());
        }
        let frames = (bytes.len() / stride) as u32;
        let rate = document.audio.as_ref().map_or_else(
            || if self.rate == 44_100 { 44_100 } else { 48_000 },
            |audio| audio.sample_rate,
        );
        let converted;
        let samples = if self.rate == rate {
            bytes
        } else {
            converted = self.resample(bytes, frames, rate)?;
            &converted
        };
        let wave = Wave::from_samples(
            Format {
                sample_rate: rate,
                channels: self.channels,
                frames: (samples.len() / stride) as u32,
                depth: self.depth,
            },
            samples,
            true,
        )?;
        let mut placement = WavPlacement::from_wave(wave, None, id, start)?;
        placement.clip.recorded_take = Some(super::take_timing::RecordedTake::new(
            id,
            &placement.clip.asset,
            self.rate,
        ));
        Ok(placement)
    }

    fn resample(self, input: &[u8], frames: u32, rate: u32) -> Result<Vec<u8>, String> {
        let output_frames =
            (u64::from(frames) * u64::from(rate)).div_ceil(u64::from(self.rate)) as usize;
        let samples = input
            .chunks_exact(self.depth.sample_bytes())
            .map(self.depth.decoder())
            .collect::<Vec<_>>();
        let channels = usize::from(self.channels);
        let filter = resampling_filter((f64::from(rate) / f64::from(self.rate)).min(1.0) * 0.96);
        let mut output = Vec::with_capacity(output_frames * self.stride());
        for target in 0..output_frames {
            let numerator = target as u64 * u64::from(self.rate) * PHASES as u64;
            let position = ((numerator + u64::from(rate / 2)) / u64::from(rate)) as usize;
            let first = (position / PHASES) as i32 - (TAPS as i32 / 2 - 1);
            let weights = &filter[position % PHASES];
            for channel in 0..channels {
                let value = weights
                    .iter()
                    .enumerate()
                    .map(|(tap, weight)| {
                        let frame = (first + tap as i32).clamp(0, frames as i32 - 1) as usize;
                        samples[frame * channels + channel] * weight
                    })
                    .sum::<f64>();
                self.depth
                    .encode(value.clamp(-1.0, 1.0), &mut output, "PCM capture")?;
            }
        }
        Ok(output)
    }
}

fn resampling_filter(cutoff: f64) -> Vec<[f64; TAPS]> {
    // A polyphase Blackman-windowed sinc rejects frequencies above the output
    // Nyquist limit without moving the first sample or mixing the channels.
    (0..PHASES)
        .map(|phase| {
            let mut kernel = std::array::from_fn(|tap| {
                let distance =
                    tap as f64 - (TAPS as f64 / 2.0 - 1.0) - phase as f64 / PHASES as f64;
                let angle = PI * distance * cutoff;
                let sinc = if angle == 0.0 {
                    1.0
                } else {
                    angle.sin() / angle
                };
                let window = 2.0 * PI * distance / TAPS as f64;
                sinc * (0.42 + 0.5 * window.cos() + 0.08 * (2.0 * window).cos())
            });
            let sum = kernel.iter().sum::<f64>();
            kernel.iter_mut().for_each(|weight| *weight /= sum);
            kernel
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_capture_preserves_native_samples_and_rejects_partial_or_invalid_frames() {
        let document = Document::new(8, 8).unwrap();
        let packed = [0xff, 0xff, 0x7f, 0x00, 0x00, 0x80, 0, 0, 0];
        let input = PcmCapture::new(44_100, 1, "s24le").unwrap();
        let wave = input
            .placement(&document, &packed, "take", 12)
            .unwrap()
            .wave;
        assert_eq!(wave.format.sample_rate, 44_100);
        assert_eq!(wave.format.frames, 3);
        assert_eq!(wave.samples(0, 3), packed);
        assert!(input.placement(&document, &packed[1..], "take", 0).is_err());
        let float = PcmCapture::new(48_000, 1, "f32le").unwrap();
        for value in [f32::NAN, f32::INFINITY, 1.001] {
            assert!(
                float
                    .placement(&document, &value.to_le_bytes(), "take", 0)
                    .is_err()
            );
        }
    }

    #[test]
    fn pcm_capture_resampling_preserves_channels_and_rejects_out_of_band_energy() {
        let mut document = Document::new(8, 8).unwrap();
        document.start_empty_otio_audio(44_100);
        let bytes = (0..960)
            .flat_map(|i| {
                let high = (2.0 * PI * 32_000.0 * f64::from(i) / 96_000.0).sin() as f32;
                high.to_le_bytes().into_iter().chain(0.25_f32.to_le_bytes())
            })
            .collect::<Vec<_>>();
        let input = PcmCapture::new(96_000, 2, "f32le").unwrap();
        let wave = input.placement(&document, &bytes, "take", 9).unwrap().wave;
        assert_eq!(wave.format.sample_rate, 44_100);
        assert_eq!(wave.format.frames, 441);
        let decoder = WavDepth::Float32.decoder();
        for frame in wave.samples(30, 300).chunks_exact(8) {
            assert!(decoder(&frame[..4]).abs() < 0.01);
            assert_eq!(decoder(&frame[4..]), 0.25);
        }
    }
}
