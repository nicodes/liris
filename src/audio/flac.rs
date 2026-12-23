use std::{
    io::Write,
    panic::{AssertUnwindSafe, catch_unwind},
};

use md5::{Digest, Md5};
use rusty_flac::{EncodedFrame, Encoder, FrameDecoder};

use super::AUDIO_EXPORT_MAX_BYTES;
use crate::bounded_output::LimitedOutput;

use super::{
    WAV_IMPORT_MAX_BYTES,
    wav::{Format, WavDepth, Wave, header},
};

mod framing;

pub const FLAC_IMPORT_MAX_BYTES: usize = WAV_IMPORT_MAX_BYTES;
pub(super) const BLOCK: u32 = 4096;
const SAMPLE_RATE_ERROR: &str = "FLAC sample rate must be exactly 44.1 or 48 kHz";
const NORMALIZED_LIMIT: &str = "normalized FLAC audio exceeds the 16 MiB WAV asset limit";

impl WavDepth {
    /// Largest allowed stereo FLAC bounce in sample frames, or zero for float.
    pub const fn max_flac_frames(self) -> u32 {
        match self {
            Self::Pcm16 | Self::Pcm24 => self.max_frames(),
            Self::Float32 => 0,
        }
    }
}

pub(super) fn normalize(bytes: &[u8]) -> Result<Wave, String> {
    if bytes.len() > FLAC_IMPORT_MAX_BYTES {
        return Err("FLAC exceeds the 16 MiB input byte limit".into());
    }
    let (info, mut data) = framing::stream(bytes)?;
    let channels = info.channels as usize;
    let depth = match info.bits_per_sample {
        16 => WavDepth::Pcm16,
        24 => WavDepth::Pcm24,
        _ => return Err("FLAC source must use signed 16-bit or 24-bit integer PCM".into()),
    };
    if !matches!(info.sample_rate, 44_100 | 48_000) {
        return Err(SAMPLE_RATE_ERROR.into());
    }
    if !matches!(channels, 1 | 2) {
        return Err("FLAC source must be mono or stereo".into());
    }
    let sample_bytes = depth.sample_bytes();
    let stride = channels * sample_bytes;
    let header_size = depth.header_bytes();
    let max_frames = (WAV_IMPORT_MAX_BYTES - header_size) / stride;
    if info.total_samples > max_frames as u64 {
        return Err(NORMALIZED_LIMIT.into());
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(header_size + info.total_samples as usize * stride)
        .map_err(|_| NORMALIZED_LIMIT)?;
    output.resize(header_size, 0);
    let mut decoder = FrameDecoder::new(info.clone()).map_err(codec)?;
    let mut pcm = Vec::<i32>::new();
    let mut clock = framing::FrameClock::default();
    let range = -(1 << (info.bits_per_sample - 1))..(1 << (info.bits_per_sample - 1));
    while !data.is_empty() {
        let frame = framing::FrameHeader::parse(data, &info)?;
        let next = clock.start(frame, &info)?;
        if next > max_frames {
            return Err(NORMALIZED_LIMIT.into());
        }
        let limit = if info.max_frame_size == 0 {
            data.len()
        } else {
            data.len().min(info.max_frame_size as usize)
        };
        pcm.clear();
        // Bound the codec's frame dimensions and remaining input before decode.
        // Convert unexpected codec failures into a rejected placement.
        let (samples, size) = catch_unwind(AssertUnwindSafe(|| {
            decoder.decode_frame_interleaved(&data[..limit], &mut pcm)
        }))
        .map_err(|_| "invalid FLAC frame")?
        .map_err(codec)?;
        if samples != frame.samples
            || size == 0
            || size > limit
            || (info.min_frame_size != 0 && size < info.min_frame_size as usize)
            || pcm.len() != samples * channels
        {
            return Err("FLAC frame dimensions or length disagree with STREAMINFO".into());
        }
        data = &data[size..];
        clock.finish(frame, &info, !data.is_empty())?;
        let needed = output.len() + pcm.len() * sample_bytes;
        if needed > output.capacity() {
            let capacity = needed.max(output.capacity() * 2).min(WAV_IMPORT_MAX_BYTES);
            output
                .try_reserve_exact(capacity - output.len())
                .map_err(|_| NORMALIZED_LIMIT)?;
        }
        for &sample in &pcm {
            if !range.contains(&sample) {
                return Err("FLAC decoded sample exceeds its declared bit depth".into());
            }
            output.extend_from_slice(&sample.to_le_bytes()[..sample_bytes]);
        }
    }
    let frames = clock.samples();
    if frames == 0 || (info.total_samples != 0 && info.total_samples != frames as u64) {
        return Err("FLAC frame count does not match STREAMINFO or contains no samples".into());
    }
    if info.md5 != [0; 16] && Md5::digest(&output[header_size..])[..] != info.md5 {
        return Err("FLAC decoded sample MD5 does not match STREAMINFO".into());
    }
    let padding = (output.len() - header_size) % 2;
    if output.len() + padding > WAV_IMPORT_MAX_BYTES {
        return Err(NORMALIZED_LIMIT.into());
    }
    if padding != 0 {
        output.push(0);
    }
    output[..header_size].copy_from_slice(&header(Format {
        sample_rate: info.sample_rate,
        channels: info.channels as u16,
        frames: frames as u32,
        depth,
    }));
    Wave::from_normalized(output)
}

pub(super) struct Bounce {
    encoder: Encoder,
    output: LimitedOutput,
    pcm: Vec<i32>,
    depth: WavDepth,
}

impl Bounce {
    pub(super) fn new(format: Format) -> Result<Self, String> {
        let bits = match format.depth {
            WavDepth::Pcm16 => 16,
            WavDepth::Pcm24 => 24,
            WavDepth::Float32 => return Err("FLAC output accepts only PCM16 or PCM24".into()),
        };
        let mut encoder =
            Encoder::new(format.sample_rate, u32::from(format.channels), bits).map_err(codec)?;
        encoder.set_compression_level(2);
        encoder.set_block_size(BLOCK).map_err(codec)?;
        let mut output = LimitedOutput::new(AUDIO_EXPORT_MAX_BYTES, "FLAC bounce");
        output
            .write_all(&encoder.stream_info_placeholder().stream_header())
            .map_err(|error| error.to_string())?;
        Ok(Self {
            encoder,
            output,
            pcm: Vec::with_capacity(BLOCK as usize * usize::from(format.channels)),
            depth: format.depth,
        })
    }

    pub(super) fn push(&mut self, mix: &[[f64; 2]]) -> Result<(), String> {
        self.pcm.clear();
        self.pcm.extend(mix.iter().flatten().map(|&sample| {
            self.depth
                .quantize_integer(sample)
                .expect("validated FLAC integer depth")
        }));
        self.encoder.push_interleaved(&self.pcm).map_err(codec)?;
        append_frames(&mut self.output, self.encoder.take_frames())
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, String> {
        let Self {
            encoder,
            mut output,
            ..
        } = self;
        let (tail, info) = encoder.finish_frames();
        append_frames(&mut output, tail)?;
        let header = info.stream_header();
        output.bytes[..header.len()].copy_from_slice(&header);
        Ok(output.bytes)
    }
}

fn append_frames(output: &mut LimitedOutput, frames: Vec<EncodedFrame>) -> Result<(), String> {
    for frame in frames {
        output
            .write_all(&frame.data)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn codec(error: impl std::fmt::Display) -> String {
    format!("FLAC codec: {error}")
}

#[cfg(test)]
mod tests;
