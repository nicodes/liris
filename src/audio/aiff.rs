//! Bounded AIFF/AIFC exchange with sample-exact WAV normalization.

use super::{
    WAV_IMPORT_MAX_BYTES, WavDepth,
    wav::{Format, Wave},
};

/// Largest accepted AIFF or AIFC source, in bytes.
pub const AIFF_IMPORT_MAX_BYTES: usize = WAV_IMPORT_MAX_BYTES;
const PCM_HEADER_BYTES: usize = 54;
const FLOAT_HEADER_BYTES: usize = 84;
const VERSION: u32 = 0xA280_5140;

impl WavDepth {
    /// Largest stereo AIFF/AIFC bounce duration in sample frames at this depth.
    pub const fn max_aiff_frames(self) -> u32 {
        ((super::AUDIO_EXPORT_MAX_BYTES as usize - self.aiff_header_bytes())
            / (2 * self.sample_bytes())) as u32
    }

    const fn aiff_header_bytes(self) -> usize {
        match self {
            Self::Float32 => FLOAT_HEADER_BYTES,
            Self::Pcm16 | Self::Pcm24 => PCM_HEADER_BYTES,
        }
    }
}

fn two(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn four(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn sample_rate(bytes: &[u8]) -> Result<u32, String> {
    // The positive, normalized 80-bit encodings for both supported integer
    // rates have unbiased exponent 15 and a 16-bit integer significand.
    if two(bytes) != 16_383 + 15 || bytes[4..].iter().any(|byte| *byte != 0) {
        return Err("AIFF sample rate must be exactly 44.1 or 48 kHz".into());
    }
    let rate = u32::from(two(&bytes[2..]));
    if !matches!(rate, 44_100 | 48_000) {
        return Err("AIFF sample rate must be exactly 44.1 or 48 kHz".into());
    }
    Ok(rate)
}

fn common(bytes: &[u8], compressed: bool) -> Result<(Format, bool), String> {
    if (!compressed && bytes.len() != 18) || (compressed && bytes.len() < 23) {
        return Err("invalid AIFF common chunk length".into());
    }
    let channels = two(bytes);
    if !matches!(channels, 1 | 2) {
        return Err("AIFF must use mono or stereo".into());
    }
    let frames = four(&bytes[2..]);
    let bits = two(&bytes[6..]);
    let sample_rate = sample_rate(&bytes[8..18])?;
    let encoding = if compressed {
        let name_bytes = 1 + usize::from(bytes[22]);
        let name_end = 22 + name_bytes;
        if bytes.len() != name_end && bytes.len() != name_end + name_bytes % 2 {
            return Err("invalid AIFC compression name length".into());
        }
        &bytes[18..22]
    } else {
        b"NONE"
    };
    let depth = match (encoding, bits) {
        (b"NONE" | b"sowt", 16) => WavDepth::Pcm16,
        (b"NONE" | b"sowt", 24) => WavDepth::Pcm24,
        (b"fl32" | b"FL32", 32) => WavDepth::Float32,
        _ => {
            return Err(
                "AIFF/AIFC must use signed 16-bit or 24-bit PCM, or 32-bit IEEE float".into(),
            );
        }
    };
    if frames == 0 {
        return Err("AIFF requires at least one sample frame".into());
    }
    Ok((
        Format {
            sample_rate,
            channels,
            frames,
            depth,
        },
        encoding == b"sowt",
    ))
}

fn parse(bytes: &[u8]) -> Result<(Format, &[u8], bool), String> {
    if bytes.len() > AIFF_IMPORT_MAX_BYTES {
        return Err("AIFF input exceeds the 16 MiB limit".into());
    }
    if bytes.len() < 12
        || !bytes.starts_with(b"FORM")
        || !matches!(&bytes[8..12], b"AIFF" | b"AIFC")
    {
        return Err("expected a FORM AIFF or AIFC file".into());
    }
    if four(&bytes[4..8]) as usize != bytes.len() - 8 {
        return Err("AIFF container length does not match file size".into());
    }
    let compressed = &bytes[8..12] == b"AIFC";
    let mut format = None;
    let mut samples = None;
    let mut version = false;
    let mut chunks = &bytes[12..];
    while !chunks.is_empty() {
        if chunks.len() < 8 {
            return Err("truncated AIFF chunk header".into());
        }
        let length = four(&chunks[4..]) as usize;
        if length > chunks.len() - 8 || length % 2 > chunks.len() - 8 - length {
            return Err("truncated AIFF chunk or missing pad".into());
        }
        let chunk = &chunks[8..8 + length];
        match &chunks[..4] {
            b"COMM" => {
                if format.is_some() {
                    return Err("AIFF contains more than one common chunk".into());
                }
                format = Some(common(chunk, compressed)?);
            }
            b"SSND" => {
                if samples.is_some() || chunk.len() < 8 {
                    return Err("invalid or duplicate AIFF sound data chunk".into());
                }
                let offset = four(chunk) as usize;
                if offset > chunk.len() - 8 {
                    return Err("AIFF sound data offset exceeds the chunk".into());
                }
                samples = Some(&chunk[8 + offset..]);
            }
            b"FVER" if compressed => {
                if version || chunk.len() != 4 || four(chunk) != VERSION {
                    return Err("invalid or duplicate AIFC format version".into());
                }
                version = true;
            }
            _ => {}
        }
        chunks = &chunks[8 + length + length % 2..];
    }
    if compressed && !version {
        return Err("AIFC requires its format version chunk".into());
    }
    let (format, little_endian) = format.ok_or("AIFF has no common chunk")?;
    let samples = samples.ok_or("AIFF has no sound data chunk")?;
    if !samples.len().is_multiple_of(format.stride())
        || samples.len() / format.stride() != format.frames as usize
    {
        return Err("AIFF sample frame count does not match the sound data".into());
    }
    if format.depth == WavDepth::Float32
        && samples
            .chunks_exact(4)
            .any(|sample| !f32::from_bits(four(sample)).is_finite())
    {
        return Err("AIFF float samples must be finite".into());
    }
    Ok((format, samples, little_endian))
}

pub(super) fn normalize(bytes: &[u8]) -> Result<Wave, String> {
    let (format, samples, little_endian) = parse(bytes)?;
    Wave::from_samples(format, samples, little_endian)
}

pub(super) fn header(format: Format) -> Vec<u8> {
    let is_float = format.depth == WavDepth::Float32;
    let data_bytes = format.frames * format.stride() as u32;
    let header_len = format.depth.aiff_header_bytes();
    let mut out = Vec::with_capacity(header_len);
    out.extend_from_slice(b"FORM");
    out.extend_from_slice(&(header_len as u32 - 8 + data_bytes + data_bytes % 2).to_be_bytes());
    if is_float {
        out.extend_from_slice(b"AIFCFVER");
        out.extend_from_slice(&4_u32.to_be_bytes());
        out.extend_from_slice(&VERSION.to_be_bytes());
    } else {
        out.extend_from_slice(b"AIFF");
    }
    out.extend_from_slice(b"COMM");
    out.extend_from_slice(&(if is_float { 36_u32 } else { 18_u32 }).to_be_bytes());
    out.extend_from_slice(&format.channels.to_be_bytes());
    out.extend_from_slice(&format.frames.to_be_bytes());
    out.extend_from_slice(&((format.depth.sample_bytes() * 8) as u16).to_be_bytes());
    out.extend_from_slice(&(16_383_u16 + 15).to_be_bytes());
    out.extend_from_slice(&(format.sample_rate as u16).to_be_bytes());
    out.extend_from_slice(&[0; 6]);
    if is_float {
        out.extend_from_slice(b"fl32\x0c32-bit float\x00");
    }
    out.extend_from_slice(b"SSND");
    out.extend_from_slice(&(data_bytes + 8).to_be_bytes());
    out.extend_from_slice(&[0; 8]);
    debug_assert_eq!(out.len(), header_len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(kind);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            out.push(0);
        }
    }

    fn fixture(
        channels: u16,
        frames: u32,
        bits: u16,
        encoding: Option<[u8; 4]>,
        sound: &[u8],
        offset: &[u8],
    ) -> Vec<u8> {
        let mut out = b"FORM\0\0\0\0".to_vec();
        let mut common = Vec::new();
        if let Some(encoding) = encoding {
            out.extend_from_slice(b"AIFC");
            chunk(&mut out, b"FVER", &VERSION.to_be_bytes());
            common.extend_from_slice(&channels.to_be_bytes());
            common.extend_from_slice(&frames.to_be_bytes());
            common.extend_from_slice(&bits.to_be_bytes());
            common.extend_from_slice(&[0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);
            common.extend_from_slice(&encoding);
            // A nonempty Pascal name with an odd chunk payload, padded externally.
            common.extend_from_slice(b"\x02ok");
        } else {
            out.extend_from_slice(b"AIFF");
            common.extend_from_slice(&channels.to_be_bytes());
            common.extend_from_slice(&frames.to_be_bytes());
            common.extend_from_slice(&bits.to_be_bytes());
            common.extend_from_slice(&[0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);
        }
        chunk(&mut out, b"ANNO", b"test case");
        chunk(&mut out, b"COMM", &common);
        let mut ssnd = (offset.len() as u32).to_be_bytes().to_vec();
        ssnd.extend_from_slice(&16_u32.to_be_bytes());
        ssnd.extend_from_slice(offset);
        ssnd.extend_from_slice(sound);
        chunk(&mut out, b"SSND", &ssnd);
        fix_form_length(&mut out);
        out
    }

    fn fix_form_length(bytes: &mut [u8]) {
        let len = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&len.to_be_bytes());
    }

    #[test]
    fn preserves_samples_and_digest_across_endian_encodings_and_offsets() {
        let big_endian = [0x80, 0, 0, 0, 0, 1, 0x7f, 0xff, 0xff];
        let little_endian = [0, 0, 0x80, 1, 0, 0, 0xff, 0xff, 0x7f];
        let plain = fixture(1, 3, 24, None, &big_endian, &[92, 44, 18, 22]);
        let none = fixture(1, 3, 24, Some(*b"NONE"), &big_endian, &[10]);
        let sowt = fixture(1, 3, 24, Some(*b"sowt"), &little_endian, &[]);
        let format = Format {
            sample_rate: 44100,
            channels: 1,
            frames: 3,
            depth: WavDepth::Pcm24,
        };
        let mut expected = super::super::wav::header(format);
        expected.extend_from_slice(&little_endian);
        expected.push(0);
        let wav = Document::from_wav(&expected, "sample").unwrap();
        for bytes in [plain, none, sowt] {
            assert_eq!(*normalize(&bytes).unwrap().bytes, expected);
            let doc = Document::from_audio(&bytes, "sample").unwrap();
            let strict = Document::from_aiff(&bytes, "sample").unwrap();
            assert_eq!(doc.inspect()["audio"], wav.inspect()["audio"]);
            assert_eq!(strict.inspect(), doc.inspect());
            assert!(Document::from_wav(&bytes, "sample").is_err());
        }
        assert!(Document::from_aiff(&expected, "sample").is_err());
        assert_eq!(
            Document::from_audio(&expected, "sample").unwrap().inspect(),
            wav.inspect()
        );
    }

    #[test]
    fn rejects_malformed_lengths_rates_formats_and_nonfinite_float() {
        for bits in [
            f32::NAN.to_bits(),
            f32::INFINITY.to_bits(),
            f32::NEG_INFINITY.to_bits(),
        ] {
            let invalid = fixture(1, 1, 32, Some(*b"fl32"), &bits.to_be_bytes(), &[]);
            assert!(normalize(&invalid).unwrap_err().contains("finite"));
        }
        for encoding in [*b"fl32", *b"FL32"] {
            let source = fixture(1, 1, 32, Some(encoding), &1.5_f32.to_be_bytes(), &[9]);
            let wave = normalize(&source).unwrap();
            assert_eq!(wave.samples(0, 1), &1.5_f32.to_le_bytes());
            for prefix in 0..source.len() {
                assert!(normalize(&source[..prefix]).is_err());
            }
            let mut no_version = source.clone();
            no_version.drain(12..24);
            fix_form_length(&mut no_version);
            assert!(normalize(&no_version).unwrap_err().contains("version"));
        }
        let valid = fixture(2, 1, 16, None, &[0, 1, 2, 3], &[]);
        let mut wrong_rate = valid.clone();
        let comm = valid.windows(4).position(|word| word == b"COMM").unwrap();
        wrong_rate[comm + 8 + 17] = 1;
        assert!(normalize(&wrong_rate).unwrap_err().contains("sample rate"));
        let mut wrong_frames = valid.clone();
        wrong_frames[comm + 8 + 5] = 2;
        assert!(
            normalize(&wrong_frames)
                .unwrap_err()
                .contains("frame count")
        );
        let mut bad_offset = valid.clone();
        let ssnd = valid.windows(4).position(|word| word == b"SSND").unwrap();
        bad_offset[ssnd + 8 + 3] = 127;
        assert!(normalize(&bad_offset).unwrap_err().contains("offset"));
        let mut duplicate = valid.clone();
        duplicate.extend_from_slice(&valid[ssnd..]);
        fix_form_length(&mut duplicate);
        assert!(normalize(&duplicate).unwrap_err().contains("duplicate"));
        let unsupported = fixture(2, 1, 16, Some(*b"alaw"), &[0, 1, 2, 3], &[]);
        assert!(normalize(&unsupported).unwrap_err().contains("PCM"));
    }

    #[test]
    fn stereo_aiff_bounces_share_wave_mix_and_exact_header_limits() {
        let mut input = Vec::new();
        for sample in [1.375_f32, -0.25, 0.5, 0.75, -0.125, 0.25] {
            input.extend_from_slice(&sample.to_be_bytes());
        }
        let source = fixture(2, 3, 32, Some(*b"fl32"), &input, &[]);
        let doc = Document::from_aiff(&source, "tone").unwrap();
        for depth in [WavDepth::Pcm16, WavDepth::Pcm24, WavDepth::Float32] {
            let aiff = doc.bounce_aiff_with_depth(Some(0), Some(4), depth).unwrap();
            let wav = doc.bounce_wav_with_depth(Some(0), Some(4), depth).unwrap();
            assert_eq!(*normalize(&aiff).unwrap().bytes, wav);
            assert_eq!(
                aiff.len(),
                depth.aiff_header_bytes() + 8 * depth.sample_bytes()
            );
            if depth == WavDepth::Float32 {
                assert_eq!(&aiff[8..12], b"AIFC");
                assert_eq!(&aiff[50..68], b"fl32\x0c32-bit float\x00");
                assert_eq!(&aiff[84..92], &input[..8]);
            } else {
                assert_eq!(&aiff[8..12], b"AIFF");
                assert_eq!(&aiff[38..42], b"SSND");
            }
            let maximum = depth.max_aiff_frames() as u64 * 2 * depth.sample_bytes() as u64
                + depth.aiff_header_bytes() as u64;
            assert!(maximum <= super::super::AUDIO_EXPORT_MAX_BYTES);
            assert!(
                maximum + (2 * depth.sample_bytes()) as u64 > super::super::AUDIO_EXPORT_MAX_BYTES
            );
            assert!(
                doc.bounce_aiff_with_depth(None, Some(super::super::AUDIO_MAX_END + 1), depth)
                    .unwrap_err()
                    .contains("sample frames")
            );
        }
    }
}
