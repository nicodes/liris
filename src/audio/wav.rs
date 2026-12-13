use std::sync::Arc;

use super::WAV_IMPORT_MAX_BYTES;

const HEADER_BYTES: usize = 44;

#[derive(Clone, Copy, Debug)]
pub(super) struct Format {
    pub(super) sample_rate: u32,
    pub(super) channels: u16,
    pub(super) frames: u32,
}

#[derive(Clone, Debug)]
pub(super) struct Wave {
    pub(super) bytes: Arc<Vec<u8>>,
    pub(super) format: Format,
}

impl Wave {
    pub(super) fn normalize(bytes: &[u8]) -> Result<Self, String> {
        let (format, samples) = parse(bytes)?;
        let mut normalized = header(format);
        normalized.extend_from_slice(samples);
        Ok(Self {
            bytes: Arc::new(normalized),
            format,
        })
    }

    pub(super) fn from_normalized(bytes: Vec<u8>) -> Result<Self, String> {
        let (format, samples) = parse(&bytes)?;
        if samples.len() != bytes.len() - HEADER_BYTES || bytes[..HEADER_BYTES] != header(format) {
            return Err("embedded WAV is not normalized PCM16".into());
        }
        Ok(Self {
            bytes: Arc::new(bytes),
            format,
        })
    }

    pub(super) fn samples(&self, start: u32, frames: u32) -> &[u8] {
        let stride = usize::from(self.format.channels) * 2;
        let start = HEADER_BYTES + start as usize * stride;
        &self.bytes[start..start + frames as usize * stride]
    }
}

fn two(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn four(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn parse(bytes: &[u8]) -> Result<(Format, &[u8]), String> {
    if bytes.len() > WAV_IMPORT_MAX_BYTES {
        return Err("WAV input exceeds the 16 MiB limit".into());
    }
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("expected a RIFF WAVE file".into());
    }
    if four(&bytes[4..8]) as usize != bytes.len() - 8 {
        return Err("WAV container length does not match file size".into());
    }
    let mut format = None;
    let mut samples = None;
    let mut rest = &bytes[12..];
    while !rest.is_empty() {
        if rest.len() < 8 {
            return Err("truncated WAV chunk header".into());
        }
        let length = four(&rest[4..8]) as usize;
        if length > rest.len() - 8 || length % 2 > rest.len() - 8 - length {
            return Err("truncated WAV chunk".into());
        }
        let chunk = &rest[8..8 + length];
        match &rest[..4] {
            b"fmt " => {
                if format.is_some() {
                    return Err("WAV contains more than one format chunk".into());
                }
                if !matches!(length, 16 | 18)
                    || (length == 18 && chunk[16..18] != [0, 0])
                    || two(&chunk[..2]) != 1
                    || two(&chunk[14..16]) != 16
                {
                    return Err("WAV must use signed 16-bit PCM".into());
                }
                let channels = two(&chunk[2..4]);
                let sample_rate = four(&chunk[4..8]);
                if !matches!(channels, 1 | 2) || !matches!(sample_rate, 44_100 | 48_000) {
                    return Err("WAV must use mono or stereo at 44.1 or 48 kHz".into());
                }
                let stride = channels * 2;
                if two(&chunk[12..14]) != stride
                    || four(&chunk[8..12]) != sample_rate * u32::from(stride)
                {
                    return Err("WAV PCM block alignment or byte rate does not match format".into());
                }
                format = Some(Format {
                    sample_rate,
                    channels,
                    frames: 0,
                });
            }
            b"data" => {
                if format.is_none() || samples.replace(chunk).is_some() {
                    return Err("WAV requires one data chunk after its format".into());
                }
            }
            _ => {}
        }
        rest = &rest[8 + length + length % 2..];
    }

    let mut format = format.ok_or("WAV has no format chunk")?;
    let samples = samples.ok_or("WAV has no data chunk")?;
    let stride = usize::from(format.channels) * 2;
    if samples.is_empty() || !samples.len().is_multiple_of(stride) {
        return Err("WAV data must contain complete, nonempty PCM sample frames".into());
    }
    format.frames = (samples.len() / stride) as u32;
    Ok((format, samples))
}

pub(super) fn header(format: Format) -> Vec<u8> {
    let stride = format.channels * 2;
    let data_bytes = format.frames * u32::from(stride);
    let mut out = Vec::with_capacity(HEADER_BYTES);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(data_bytes + 36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&format.channels.to_le_bytes());
    out.extend_from_slice(&format.sample_rate.to_le_bytes());
    out.extend_from_slice(&(format.sample_rate * u32::from(stride)).to_le_bytes());
    out.extend_from_slice(&stride.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out
}
