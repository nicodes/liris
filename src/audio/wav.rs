use std::{
    fmt,
    fs::File,
    ops::Deref,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use serde::{Deserialize, Serialize};

use super::{WAV_IMPORT_MAX_BYTES, bwf::Bwf};

const PCM_HEADER_BYTES: usize = 44;
const FLOAT_HEADER_BYTES: usize = PCM_HEADER_BYTES + 12;
const SUBFORMAT_TAIL: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];

/// Sample representation for WAV sources and stereo bounces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum WavDepth {
    #[default]
    #[serde(rename = "16")]
    Pcm16,
    #[serde(rename = "24")]
    Pcm24,
    #[serde(rename = "32f")]
    Float32,
}

impl WavDepth {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "16" => Ok(Self::Pcm16),
            "24" => Ok(Self::Pcm24),
            "32f" => Ok(Self::Float32),
            _ => Err("WAV bit depth must be 16, 24, or 32f".into()),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pcm16 => "16",
            Self::Pcm24 => "24",
            Self::Float32 => "32f",
        }
    }

    /// Largest stereo bounce duration in sample frames at this depth.
    pub const fn max_frames(self) -> u32 {
        ((super::AUDIO_EXPORT_MAX_BYTES as usize - self.header_bytes()) / (2 * self.sample_bytes()))
            as u32
    }

    pub(super) fn is_pcm16(&self) -> bool {
        *self == Self::Pcm16
    }

    pub(super) const fn header_bytes(self) -> usize {
        match self {
            Self::Float32 => FLOAT_HEADER_BYTES,
            Self::Pcm16 | Self::Pcm24 => PCM_HEADER_BYTES,
        }
    }

    pub(super) const fn sample_bytes(self) -> usize {
        match self {
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            Self::Float32 => 4,
        }
    }

    fn format_code(self) -> u16 {
        match self {
            Self::Float32 => 3,
            Self::Pcm16 | Self::Pcm24 => 1,
        }
    }

    pub(super) fn decoder(self) -> fn(&[u8]) -> f64 {
        match self {
            Self::Pcm16 => |raw| f64::from(i16::from_le_bytes([raw[0], raw[1]])) / 32768.0,
            Self::Pcm24 => {
                |raw| f64::from(i32::from_le_bytes([0, raw[0], raw[1], raw[2]])) / 2147483648.0
            }
            Self::Float32 => |raw| f64::from(f32::from_bits(four(raw))),
        }
    }

    pub(super) fn quantize_integer(self, sample: f64) -> Option<i32> {
        let scale = match self {
            Self::Pcm16 => 32768.0,
            Self::Pcm24 => 8388608.0,
            Self::Float32 => return None,
        };
        Some((sample * scale).round().clamp(-scale, scale - 1.0) as i32)
    }

    pub(super) fn encode(
        self,
        sample: f64,
        output: &mut Vec<u8>,
        container: &str,
    ) -> Result<(), String> {
        debug_assert!(sample.is_finite());
        match self {
            Self::Pcm16 | Self::Pcm24 => {
                let pcm = self.quantize_integer(sample).expect("integer depth");
                output.extend_from_slice(&pcm.to_le_bytes()[..self.sample_bytes()]);
            }
            Self::Float32 => {
                let value = sample as f32;
                if !value.is_finite() {
                    return Err(format!(
                        "{container} float bounce exceeded the finite 32-bit sample range"
                    ));
                }
                output.extend_from_slice(&value.to_le_bytes());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Format {
    pub(super) sample_rate: u32,
    pub(super) channels: u16,
    pub(super) frames: u32,
    pub(super) depth: WavDepth,
}

impl Format {
    pub(super) fn stride(self) -> usize {
        usize::from(self.channels) * self.depth.sample_bytes()
    }
}

/// The bytes of a normalized WAV, in memory or in a file that belongs to a project.
#[derive(Clone)]
pub(super) enum WaveBytes {
    Memory(Arc<Vec<u8>>),
    File(Arc<WaveFile>),
}

/// A sound file with its digest as the name. Nobody changes such a file, so the
/// system reads only the parts that are used.
pub(super) struct WaveFile {
    map: memmap2::Mmap,
    pub(super) path: PathBuf,
    asset: String,
    intact: OnceLock<bool>,
}

impl Deref for WaveBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Memory(bytes) => bytes,
            Self::File(file) => &file.map,
        }
    }
}

impl PartialEq for WaveBytes {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl fmt::Debug for WaveBytes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} WAV bytes", self.len())
    }
}

impl WaveBytes {
    pub(super) fn into_vec(self) -> Vec<u8> {
        match self {
            Self::Memory(bytes) => Arc::unwrap_or_clone(bytes),
            Self::File(file) => file.map.to_vec(),
        }
    }

    /// The file that holds the bytes.
    pub(super) fn file(&self) -> Option<&WaveFile> {
        match self {
            Self::Memory(_) => None,
            Self::File(file) => Some(file),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Wave {
    pub(super) bytes: WaveBytes,
    pub(super) format: Format,
}

impl Wave {
    #[cfg(test)]
    pub(super) fn normalize(bytes: &[u8]) -> Result<Self, String> {
        Self::normalize_with_bwf(bytes).map(|(wave, _)| wave)
    }

    pub(super) fn normalize_with_bwf(bytes: &[u8]) -> Result<(Self, Option<Bwf>), String> {
        let (format, samples, metadata) = parse(bytes)?;
        Ok((Self::from_samples(format, samples, true)?, metadata))
    }

    pub(super) fn from_samples(
        format: Format,
        samples: &[u8],
        little_endian: bool,
    ) -> Result<Self, String> {
        let mut normalized = header(format);
        let pad = samples.len() % 2;
        if normalized.len() + samples.len() + pad > WAV_IMPORT_MAX_BYTES {
            return Err("normalized WAV exceeds the 1 GiB limit".into());
        }
        normalized
            .try_reserve_exact(samples.len() + pad)
            .map_err(|error| format!("cannot allocate normalized WAV: {error}"))?;
        if little_endian {
            normalized.extend_from_slice(samples);
        } else {
            for bytes in samples.chunks_exact(format.depth.sample_bytes()) {
                normalized.extend(bytes.iter().rev());
            }
        }
        if pad != 0 {
            normalized.push(0);
        }
        Ok(Self {
            bytes: WaveBytes::Memory(Arc::new(normalized)),
            format,
        })
    }

    pub(super) fn from_normalized(bytes: Vec<u8>) -> Result<Self, String> {
        let (format, samples, metadata) = parse(&bytes)?;
        let header = header(format);
        let pad = samples.len() % 2;
        if metadata.is_some()
            || header.len() + samples.len() + pad != bytes.len()
            || !bytes.starts_with(&header)
            || (pad != 0 && bytes.last() != Some(&0))
        {
            return Err("embedded WAV is not in normalized form".into());
        }
        Ok(Self {
            bytes: WaveBytes::Memory(Arc::new(bytes)),
            format,
        })
    }

    /// Opens a sound of a project. It reads only the header. `check` compares the
    /// samples with the digest before they are heard.
    pub(super) fn from_file(file: &File, path: PathBuf, asset: String) -> Result<Self, String> {
        // SAFETY: Liris writes a sound file one time under the digest of its bytes
        // and replaces or removes it only as a whole, which keeps this mapping.
        let map = unsafe { memmap2::Mmap::map(file) }
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let format = map
            .get(20..36)
            .and_then(|chunk| parse_format(chunk, WavInput::Project).ok())
            .map(|format| {
                let samples = map.len().saturating_sub(format.depth.header_bytes());
                Format {
                    frames: (samples / format.stride()) as u32,
                    ..format
                }
            })
            .filter(|format| {
                let samples = format.frames as usize * format.stride();
                format.frames > 0
                    && map.starts_with(&header(*format))
                    && map.len() == format.depth.header_bytes() + samples + samples % 2
            })
            .ok_or_else(|| format!("{} is not a sound that Liris wrote", path.display()))?;
        Ok(Self {
            bytes: WaveBytes::File(Arc::new(WaveFile {
                map,
                path,
                asset,
                intact: OnceLock::new(),
            })),
            format,
        })
    }

    /// Refuses a sound file that somebody changed. It reads the file one time.
    pub(super) fn check(&self) -> Result<(), String> {
        let Some(file) = self.bytes.file() else {
            return Ok(());
        };
        if *file
            .intact
            .get_or_init(|| super::pool::digest(&file.map) == file.asset)
        {
            Ok(())
        } else {
            Err(format!(
                "{} is damaged: its content does not match its name",
                file.path.display()
            ))
        }
    }

    pub(super) fn samples(&self, start: u32, frames: u32) -> &[u8] {
        let stride = self.format.stride();
        let start = self.format.depth.header_bytes() + start as usize * stride;
        &self.bytes[start..start + frames as usize * stride]
    }
}

fn two(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn four(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[derive(Clone, Copy)]
enum WavInput {
    Project,
    Sound,
    Speech,
}

fn parse_format(chunk: &[u8], input: WavInput) -> Result<Format, String> {
    if chunk.len() < 16 {
        return Err("truncated WAV format chunk".into());
    }
    let channels = two(&chunk[2..4]);
    let sample_rate = four(&chunk[4..8]);
    match input {
        WavInput::Project | WavInput::Sound
            if !matches!(channels, 1 | 2) || !matches!(sample_rate, 44_100 | 48_000) =>
        {
            return Err("WAV must use mono or stereo at 44.1 or 48 kHz".into());
        }
        WavInput::Speech if channels != 1 || sample_rate != 16_000 => {
            return Err("Speech WAV must use mono audio at 16 kHz".into());
        }
        _ => {}
    }
    let bits = two(&chunk[14..16]);
    let encoding = match two(&chunk[..2]) {
        0xfffe => {
            if chunk.len() != 40 || two(&chunk[16..18]) != 22 || chunk[26..] != SUBFORMAT_TAIL {
                return Err("WAV extensible format requires a supported subformat GUID".into());
            }
            if two(&chunk[18..20]) != bits {
                return Err("WAV valid bits must equal the container bit depth".into());
            }
            let mask = four(&chunk[20..24]);
            let default_mask = if channels == 1 { 4 } else { 3 };
            if mask != 0 && mask != default_mask {
                return Err(
                    "WAV extensible channel mask must be mono center or stereo left/right".into(),
                );
            }
            two(&chunk[24..26])
        }
        code if chunk.len() == 16 || (chunk.len() == 18 && chunk[16..] == [0, 0]) => code,
        _ => return Err("unsupported WAV format chunk extension".into()),
    };
    let depth = match (encoding, bits) {
        (1, 16) => WavDepth::Pcm16,
        (1, 24) => WavDepth::Pcm24,
        (3, 32) => WavDepth::Float32,
        _ => return Err("WAV must use signed 16-bit or 24-bit PCM, or 32-bit IEEE float".into()),
    };
    if matches!(input, WavInput::Speech) && depth != WavDepth::Pcm16 {
        return Err("Speech WAV must use signed 16-bit PCM".into());
    }
    let format = Format {
        channels,
        sample_rate,
        frames: 0,
        depth,
    };
    let stride = format.stride() as u16;
    if two(&chunk[12..14]) != stride || four(&chunk[8..12]) != sample_rate * u32::from(stride) {
        return Err("WAV block alignment or byte rate does not match format".into());
    }
    Ok(format)
}

pub(super) fn parse(bytes: &[u8]) -> Result<(Format, &[u8], Option<Bwf>), String> {
    parse_input(bytes, WavInput::Project)
}

/// Reads WAV samples in place, without the size limit of a project asset.
pub(super) fn parse_sound(bytes: &[u8]) -> Result<(Format, &[u8]), String> {
    let (format, samples, _) = parse_input(bytes, WavInput::Sound)?;
    Ok((format, samples))
}

pub(crate) fn speech_wav_frames(bytes: &[u8]) -> Result<u32, String> {
    let (format, _, _) = parse_input(bytes, WavInput::Speech)?;
    Ok(format.frames)
}

fn parse_input(bytes: &[u8], input: WavInput) -> Result<(Format, &[u8], Option<Bwf>), String> {
    if bytes.len() > WAV_IMPORT_MAX_BYTES && !matches!(input, WavInput::Sound) {
        return Err("WAV input exceeds the 1 GiB limit".into());
    }
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("expected a RIFF WAVE file".into());
    }
    if four(&bytes[4..8]) as usize != bytes.len() - 8 {
        return Err("WAV container length does not match file size".into());
    }
    let mut format = None;
    let mut samples = None;
    let mut fact = None;
    let mut metadata = None;
    let mut duplicate_fact = false;
    let mut rest = &bytes[12..];
    while !rest.is_empty() {
        if rest.len() < 8 {
            return Err("truncated WAV chunk header".into());
        }
        let length = four(&rest[4..8]) as usize;
        let available = rest.len() - 8;
        if length > available {
            return Err("truncated WAV chunk".into());
        }
        let mut padding = length % 2;
        if padding > available - length {
            // Some writers omit the pad on the final data chunk, but
            // still declare the exact RIFF length and complete PCM payload.
            if &rest[..4] != b"data" {
                return Err("truncated WAV chunk".into());
            }
            padding = 0;
        }
        let chunk = &rest[8..8 + length];
        match &rest[..4] {
            b"fmt " => {
                if format.is_some() {
                    return Err("WAV contains more than one format chunk".into());
                }
                format = Some(parse_format(chunk, input)?);
            }
            b"data" => {
                if format.is_none() || samples.replace(chunk).is_some() {
                    return Err("WAV requires one data chunk after its format".into());
                }
            }
            b"fact" => duplicate_fact |= fact.replace(chunk).is_some(),
            b"bext" => {
                if metadata.is_some() {
                    return Err("WAV contains more than one bext chunk".into());
                }
                metadata = Some(Bwf::parse(chunk)?);
            }

            _ => {}
        }
        rest = &rest[8 + length + padding..];
    }

    let mut format = format.ok_or("WAV has no format chunk")?;
    let samples = samples.ok_or("WAV has no data chunk")?;
    let stride = format.stride();
    if samples.is_empty() || !samples.len().is_multiple_of(stride) {
        return Err("WAV data must contain complete, nonempty sample frames".into());
    }
    format.frames = (samples.len() / stride) as u32;
    if format.depth == WavDepth::Float32 {
        if duplicate_fact || fact.is_some_and(|chunk| chunk.len() < 4) {
            return Err("WAV contains an invalid or duplicate float fact chunk".into());
        }
        if fact.is_some_and(|chunk| four(chunk) != format.frames) {
            return Err("WAV float fact frame count does not match the data".into());
        }
        if samples
            .chunks_exact(4)
            .any(|sample| !f32::from_bits(four(sample)).is_finite())
        {
            return Err("WAV float samples must be finite".into());
        }
    }
    Ok((format, samples, metadata))
}

pub(super) fn header(format: Format) -> Vec<u8> {
    let stride = format.stride() as u16;
    let data_bytes = format.frames * u32::from(stride);
    let header_bytes = format.depth.header_bytes();
    let mut out = Vec::with_capacity(header_bytes);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(data_bytes + data_bytes % 2 + header_bytes as u32 - 8).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&format.depth.format_code().to_le_bytes());
    out.extend_from_slice(&format.channels.to_le_bytes());
    out.extend_from_slice(&format.sample_rate.to_le_bytes());
    out.extend_from_slice(&(format.sample_rate * u32::from(stride)).to_le_bytes());
    out.extend_from_slice(&stride.to_le_bytes());
    out.extend_from_slice(&((format.depth.sample_bytes() * 8) as u16).to_le_bytes());
    if format.depth == WavDepth::Float32 {
        out.extend_from_slice(b"fact");
        out.extend_from_slice(&4_u32.to_le_bytes());
        out.extend_from_slice(&format.frames.to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extensible(mut classic: Vec<u8>, mask: u32) -> Vec<u8> {
        let mut fmt = classic[12..36].to_vec();
        fmt[4..8].copy_from_slice(&40_u32.to_le_bytes());
        fmt[8..10].copy_from_slice(&0xfffe_u16.to_le_bytes());
        fmt.extend_from_slice(&22_u16.to_le_bytes());
        fmt.extend_from_slice(&classic[34..36]);
        fmt.extend_from_slice(&mask.to_le_bytes());
        fmt.extend_from_slice(&classic[20..22]);
        fmt.extend_from_slice(&SUBFORMAT_TAIL);
        classic.splice(12..36, fmt);
        let len = (classic.len() - 8) as u32;
        classic[4..8].copy_from_slice(&len.to_le_bytes());
        classic
    }

    #[test]
    fn extensible_and_classic_sources_share_one_normalized_wave() {
        for depth in [WavDepth::Pcm16, WavDepth::Pcm24, WavDepth::Float32] {
            let format = Format {
                sample_rate: 44100,
                channels: 1,
                frames: 1,
                depth,
            };
            let mut classic = header(format);
            depth.encode(0.125, &mut classic, "WAV").unwrap();
            if depth == WavDepth::Pcm24 {
                classic.push(0);
            }
            let ext = extensible(classic.clone(), 4);
            let wave = Wave::normalize(&ext).unwrap();
            assert_eq!(*wave.bytes, classic);
            assert_eq!((wave.format.depth.decoder())(wave.samples(0, 1)), 0.125);
            assert!(Wave::from_normalized(ext.clone()).is_err());
            for index in [36, 39, 40, 45, 58] {
                let mut malformed = ext.clone();
                malformed[index] ^= 0x80;
                assert!(
                    Wave::normalize(&malformed).is_err(),
                    "{depth:?} byte {index}"
                );
            }
        }
    }

    #[test]
    fn odd_pcm_precision_and_float_fact_and_finiteness_are_checked() {
        let format = Format {
            sample_rate: 48000,
            channels: 1,
            frames: 1,
            depth: WavDepth::Pcm24,
        };
        let mut pcm = header(format);
        pcm.extend_from_slice(&[1, 0, 0, 17]);
        assert_eq!(Wave::normalize(&pcm).unwrap().bytes.last(), Some(&0));
        assert!(Wave::from_normalized(pcm.clone()).is_err());
        pcm.pop();
        assert!(
            Wave::normalize(&pcm)
                .unwrap_err()
                .contains("container length")
        );
        let len = (pcm.len() - 8) as u32;
        pcm[4..8].copy_from_slice(&len.to_le_bytes());
        let padded = Wave::normalize(&pcm).unwrap();
        assert_eq!(padded.samples(0, 1), [1, 0, 0]);
        assert_eq!(padded.bytes.last(), Some(&0));
        assert!(Wave::from_normalized(pcm.clone()).is_err());

        let fix_size = |bytes: &mut Vec<u8>| {
            let len = (bytes.len() - 8) as u32;
            bytes[4..8].copy_from_slice(&len.to_le_bytes());
        };
        let mut truncated = pcm.clone();
        truncated.pop();
        fix_size(&mut truncated);
        assert!(
            Wave::normalize(&truncated)
                .unwrap_err()
                .contains("truncated WAV chunk")
        );
        truncated[40..44].copy_from_slice(&2_u32.to_le_bytes());
        assert!(
            Wave::normalize(&truncated)
                .unwrap_err()
                .contains("complete")
        );
        let mut missing_earlier_pad = pcm.clone();
        missing_earlier_pad.splice(36..36, *b"JUNK\x01\x00\x00\x00z");
        fix_size(&mut missing_earlier_pad);
        assert!(Wave::normalize(&missing_earlier_pad).is_err());
        let mut missing_non_data_pad = padded.bytes.to_vec();
        missing_non_data_pad.extend_from_slice(b"JUNK\x01\x00\x00\x00z");
        fix_size(&mut missing_non_data_pad);
        assert!(Wave::normalize(&missing_non_data_pad).is_err());

        let format = Format {
            depth: WavDepth::Float32,
            ..format
        };
        for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut wav = header(format);
            wav.extend_from_slice(&sample.to_le_bytes());
            assert!(Wave::normalize(&wav).unwrap_err().contains("finite"));
        }
        let mut wav = header(format);
        wav.extend_from_slice(&1.5_f32.to_le_bytes());
        assert!(Wave::normalize(&wav).is_ok());
        wav[44] = 2;
        assert!(Wave::normalize(&wav).unwrap_err().contains("frame count"));
    }
}
