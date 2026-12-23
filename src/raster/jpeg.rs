use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

use super::{Image, PNG_MAX_DIMENSION, encode_image, validate_dimensions};

/// Maximum compressed size for a JPEG accepted by Photo.
pub const JPEG_IMPORT_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_SCANS: usize = 64;
pub(super) const MAX_SCAN_PIXELS: u64 = 240_000_000;
const MAX_SEGMENTS: usize = 16_384;

pub(super) fn normalized_jpeg(bytes: &[u8]) -> Result<Image, String> {
    normalized_jpeg_checked(bytes, |_, _, _| Ok(()))
}

pub(super) fn normalized_jpeg_checked(
    bytes: &[u8],
    check: impl FnOnce(u32, u32, u64) -> Result<(), String>,
) -> Result<Image, String> {
    let jpeg = Jpeg::parse(bytes)?;
    let width = jpeg.width as u32;
    let height = jpeg.height as u32;
    let scan_pixels = u64::from(width) * u64::from(height) * jpeg.scans as u64;
    check(width, height, scan_pixels)?;
    normalize(jpeg)
}

pub(super) fn depth_jpeg(
    bytes: &[u8],
    check: impl FnOnce(u32, u32) -> Result<(), String>,
) -> Result<(Image, Option<Vec<u8>>), String> {
    let mut jpeg = Jpeg::parse_with_icc(bytes, true)?;
    check(jpeg.width as u32, jpeg.height as u32)?;
    let profile = jpeg.icc.take();
    Ok((normalize(jpeg)?, profile))
}

pub(super) fn normalized_mov_jpeg(bytes: &[u8], dimensions: (u32, u32)) -> Result<Image, String> {
    let jpeg = Jpeg::parse(bytes)?;
    if (jpeg.width as u32, jpeg.height as u32) != dimensions {
        return Err("JPEG dimensions do not match the MOV sample description".into());
    }
    if jpeg.orientation != 1 || jpeg.scans != 1 {
        return Err("MOV JPEG samples must use native orientation and one scan".into());
    }
    normalize(jpeg)
}

pub(crate) fn validate_cached_jpeg(
    bytes: &[u8],
    dimensions: (u32, u32),
    decode: bool,
) -> Result<(), String> {
    let jpeg = Jpeg::parse_profile(bytes, true, true)?;
    if (jpeg.width as u32, jpeg.height as u32) != dimensions
        || u64::from(dimensions.0) * u64::from(dimensions.1) * jpeg.scans as u64 > MAX_SCAN_PIXELS
    {
        return Err("JPEG does not match the cached rendition dimensions".into());
    }
    if decode {
        decode_samples(&jpeg)?;
    }
    Ok(())
}

/// Decode a digest-bound native cache in its recorded pixel axes, then discard metadata.
pub(crate) fn normalize_cached_jpeg_placement(
    bytes: &[u8],
    dimensions: (u32, u32),
) -> Result<Vec<u8>, String> {
    // The existing cache parser recognizes only the exact InDesign Adobe suffix.
    // Placement still requires ordinary sRGB components without an embedded profile.
    let jpeg = Jpeg::parse_profile(bytes, false, true)?;
    if (jpeg.width as u32, jpeg.height as u32) != dimensions {
        return Err("JPEG does not match the verified rendition dimensions".into());
    }
    if jpeg.orientation != 1 {
        return Err("A native crop requires cached JPEG pixels in the original orientation".into());
    }
    Ok(std::sync::Arc::unwrap_or_clone(normalize(jpeg)?.png))
}

fn normalize(jpeg: Jpeg) -> Result<Image, String> {
    let pixels = decode_samples(&jpeg)?;
    let (width, height, mut rgba) = oriented_rgba(&jpeg, &pixels);
    if let Some(profile) = &jpeg.icc
        && let Some(profile) = super::color::icc_profile(profile)?
    {
        super::color::to_srgb(&profile, &mut rgba)?;
    }
    encode_image(width as u32, height as u32, rgba)
}

fn decode_samples(jpeg: &Jpeg) -> Result<Vec<u8>, String> {
    let output = if jpeg.channels == 1 {
        ColorSpace::Luma
    } else {
        ColorSpace::RGB
    };
    let options = DecoderOptions::new_safe()
        .set_use_unsafe(false)
        .set_strict_mode(true)
        .set_max_width(PNG_MAX_DIMENSION as usize)
        .set_max_height(PNG_MAX_DIMENSION as usize)
        .jpeg_set_max_scans(MAX_SCANS)
        .jpeg_set_out_colorspace(output);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(&jpeg.bytes), options);
    let expected = jpeg.width * jpeg.height * jpeg.channels;
    decoder
        .decode_headers()
        .map_err(|error| format!("invalid JPEG: {error}"))?;
    match decoder.input_colorspace() {
        Some(ColorSpace::Luma | ColorSpace::RGB | ColorSpace::YCbCr) => {}
        // Adobe transform 0 can signify a three-channel RGB JPEG. The decoder
        // resolves that case when decoding the image data.
        Some(ColorSpace::CMYK) if jpeg.channels == 3 => {}
        _ => return Err("unsupported JPEG color space".into()),
    }
    if decoder.output_buffer_size() != Some(expected) {
        return Err("JPEG decoded dimensions or channel count do not match its frame".into());
    }
    let mut pixels = vec![0; expected];
    decoder
        .decode_into(&mut pixels)
        .map_err(|error| format!("invalid JPEG: {error}"))?;
    Ok(pixels)
}

struct Jpeg {
    bytes: Vec<u8>,
    width: usize,
    height: usize,
    channels: usize,
    orientation: u16,
    scans: usize,
    icc: Option<Vec<u8>>,
}

impl Jpeg {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        Self::parse_with_icc(bytes, true)
    }

    fn parse_with_icc(bytes: &[u8], allow_icc: bool) -> Result<Self, String> {
        Self::parse_profile(bytes, allow_icc, false)
    }

    fn parse_profile(bytes: &[u8], allow_icc: bool, indesign_cache: bool) -> Result<Self, String> {
        if bytes.len() > JPEG_IMPORT_MAX_BYTES {
            return Err("JPEG exceeds the 16 MiB import limit".into());
        }
        if !bytes.starts_with(b"\xff\xd8") {
            return Err("invalid JPEG start marker".into());
        }

        // Retain only coding segments and Adobe color-space signaling. In
        // particular, the decoder never reads metadata offsets or payloads.
        let mut filtered = Vec::with_capacity(bytes.len());
        filtered.extend_from_slice(b"\xff\xd8");
        let mut cursor = 2;
        let mut scans = 0;
        let mut orientation = None;
        let mut frame = None;
        let mut saw_adobe = false;
        let mut profile = Vec::new();
        let mut profile_parts = 0_u8;
        let mut profile_next = 1_u8;
        for _ in 0..MAX_SEGMENTS {
            let start = cursor;
            if bytes.get(cursor) != Some(&0xff) {
                return Err("invalid or truncated JPEG marker".into());
            }
            while bytes.get(cursor) == Some(&0xff) {
                cursor += 1;
            }
            let marker = *bytes.get(cursor).ok_or("truncated JPEG marker")?;
            cursor += 1;
            if marker == 0xd9 {
                if scans == 0 || cursor != bytes.len() {
                    return Err("JPEG requires a complete image without trailing data".into());
                }
                filtered.extend_from_slice(&bytes[start..cursor]);
                let (width, height, channels) = frame.ok_or("JPEG has no frame")?;
                if profile_parts != 0 && profile_next != profile_parts + 1 {
                    return Err("incomplete JPEG ICC profile".into());
                }
                return Ok(Self {
                    bytes: filtered,
                    width,
                    height,
                    channels,
                    orientation: orientation.unwrap_or(1),
                    scans,
                    icc: (profile_parts > 0).then_some(profile),
                });
            }
            if matches!(marker, 0x00 | 0x01 | 0xd0..=0xd8) {
                return Err("invalid JPEG marker outside a scan".into());
            }
            let length_bytes = bytes
                .get(cursor..cursor + 2)
                .ok_or("truncated JPEG segment length")?;
            let length = usize::from(u16::from_be_bytes([length_bytes[0], length_bytes[1]]));
            if length < 2 {
                return Err("invalid JPEG segment length".into());
            }
            let segment = bytes
                .get(cursor + 2..cursor + length)
                .ok_or("truncated JPEG segment")?;
            cursor += length;
            match marker {
                0xc0 | 0xc2 => {
                    if frame.is_some() || scans != 0 {
                        return Err("JPEG must have exactly one frame".into());
                    }
                    frame = Some(check_frame(segment)?);
                }
                0xc1 | 0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                    return Err("JPEG must use 8-bit baseline or progressive coding".into());
                }
                0xe1 if orientation.is_none() => {
                    orientation = segment.strip_prefix(b"Exif\0\0").and_then(exif_orientation);
                }
                0xe2 if segment.starts_with(b"ICC_PROFILE\0") => {
                    if !allow_icc {
                        return Err("JPEG color profile is unsupported; supply sRGB JPEG".into());
                    }
                    let &[index, total, ref body @ ..] = &segment[12..] else {
                        return Err("truncated JPEG ICC profile segment".into());
                    };
                    if scans != 0
                        || !(1..=16).contains(&total)
                        || index != profile_next
                        || index > total
                        || profile_parts != 0 && total != profile_parts
                        || profile.len() + body.len() > 65_536
                    {
                        return Err(
                            "invalid, duplicate, or oversized JPEG ICC profile segments".into()
                        );
                    }
                    profile_parts = total;
                    profile_next += 1;
                    profile.extend_from_slice(body);
                }
                0xee if segment.starts_with(b"Adobe") => {
                    let cached_suffix =
                        indesign_cache && segment.get(12..) == Some(b"\x05\x00\x02ID");
                    if saw_adobe
                        || scans != 0
                        || (!cached_suffix && segment.len() != 12)
                        || segment[11] > 2
                    {
                        return Err("invalid or duplicate JPEG Adobe color-space marker".into());
                    }
                    saw_adobe = true;
                    if cached_suffix {
                        // The InDesign extension follows the standard Adobe fields.
                        // Only the validation decoder gets the standard-length marker.
                        filtered.extend_from_slice(b"\xff\xee\x00\x0e");
                        filtered.extend_from_slice(&segment[..12]);
                    } else {
                        filtered.extend_from_slice(&bytes[start..cursor]);
                    }
                }
                0xda => {
                    let (width, height, _) = frame.ok_or("JPEG scan precedes its frame")?;
                    scans += 1;
                    if scans > MAX_SCANS
                        || width as u64 * height as u64 * scans as u64 > MAX_SCAN_PIXELS
                    {
                        return Err("JPEG exceeds the decode work limit".into());
                    }
                    cursor = end_of_scan(bytes, cursor)?;
                }
                _ => {}
            }
            if !matches!(marker, 0xe0..=0xef | 0xfe) {
                filtered.extend_from_slice(&bytes[start..cursor]);
            }
        }
        Err("JPEG exceeds the marker segment limit".into())
    }
}

fn check_frame(segment: &[u8]) -> Result<(usize, usize, usize), String> {
    if segment.len() < 6 || segment[0] != 8 {
        return Err("JPEG frame must use 8-bit samples".into());
    }
    let height = u16::from_be_bytes([segment[1], segment[2]]);
    let width = u16::from_be_bytes([segment[3], segment[4]]);
    let channels = usize::from(segment[5]);
    match channels {
        1 | 3 => {}
        4 => return Err("CMYK and YCCK JPEG are unsupported".into()),
        _ => return Err("JPEG must have one or three color channels".into()),
    }
    if segment.len() != 6 + 3 * channels {
        return Err("invalid JPEG frame component list".into());
    }
    let mut blocks = 0;
    for component in segment[6..].chunks_exact(3) {
        let (horizontal, vertical) = (component[1] >> 4, component[1] & 0x0f);
        if !(1..=4).contains(&horizontal) || !(1..=4).contains(&vertical) || component[2] > 3 {
            return Err("invalid JPEG frame sampling or quantization selector".into());
        }
        blocks += u16::from(horizontal) * u16::from(vertical);
    }
    if blocks > 10 {
        return Err("JPEG frame has too many blocks per coding unit".into());
    }
    validate_dimensions(u32::from(width), u32::from(height))
        .map_err(|error| error.replacen("PNG", "JPEG", 1))?;
    Ok((usize::from(width), usize::from(height), channels))
}

fn end_of_scan(bytes: &[u8], mut cursor: usize) -> Result<usize, String> {
    let scan_start = cursor;
    while let Some(&byte) = bytes.get(cursor) {
        if byte != 0xff {
            cursor += 1;
            continue;
        }
        let start = cursor;
        while bytes.get(cursor) == Some(&0xff) {
            cursor += 1;
        }
        match bytes.get(cursor) {
            Some(0x00 | 0xd0..=0xd7) => cursor += 1,
            Some(_) if start == scan_start => return Err("empty JPEG scan".into()),
            Some(_) => return Ok(start),
            None => break,
        }
    }
    Err("truncated JPEG scan".into())
}

fn exif_orientation(tiff: &[u8]) -> Option<u16> {
    let le = match tiff.get(..4)? {
        b"II\x2a\0" => true,
        b"MM\0\x2a" => false,
        _ => return None,
    };
    let word = |bytes: &[u8]| {
        let raw = [bytes[0], bytes[1]];
        if le {
            u16::from_le_bytes(raw)
        } else {
            u16::from_be_bytes(raw)
        }
    };
    let dword = |bytes: &[u8]| {
        let raw = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if le {
            u32::from_le_bytes(raw)
        } else {
            u32::from_be_bytes(raw)
        }
    };
    let offset = usize::try_from(dword(tiff.get(4..8)?)).ok()?;
    if offset < 8 {
        return None;
    }
    let ifd = tiff.get(offset..)?;
    let entries = usize::from(word(ifd.get(..2)?));
    for field in ifd.get(2..2 + entries * 12)?.chunks_exact(12) {
        if word(field) == 0x0112 {
            let value = word(&field[8..10]);
            return (word(&field[2..4]) == 3
                && dword(&field[4..8]) == 1
                && (1..=8).contains(&value))
            .then_some(value);
        }
    }
    None
}

fn oriented_rgba(jpeg: &Jpeg, bytes: &[u8]) -> (usize, usize, Vec<u8>) {
    let (w, h) = (jpeg.width, jpeg.height);
    let (width, height) = if jpeg.orientation > 4 { (h, w) } else { (w, h) };
    let mut rgba = vec![255; w * h * 4];
    for (index, pixel) in bytes.chunks_exact(jpeg.channels).enumerate() {
        let (x, y) = (index % w, index / w);
        let (dx, dy) = match jpeg.orientation {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (h - 1 - y, x),
            7 => (h - 1 - y, w - 1 - x),
            8 => (y, w - 1 - x),
            _ => (x, y),
        };
        let target = (dy * width + dx) * 4;
        if jpeg.channels == 1 {
            rgba[target..target + 3].fill(pixel[0]);
        } else {
            rgba[target..target + 3].copy_from_slice(pixel);
        }
    }
    (width, height, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_segment(bytes: &mut Vec<u8>, marker: u8, data: &[u8]) {
        bytes.extend_from_slice(&[0xff, marker]);
        bytes.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(data);
    }

    // One DC=0, AC=EOB block reconstructs a constant level of 128.
    fn gray_jpeg(progressive: bool) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        let mut quantization = [1; 65];
        quantization[0] = 0;
        push_segment(&mut bytes, 0xdb, &quantization);
        push_segment(
            &mut bytes,
            if progressive { 0xc2 } else { 0xc0 },
            &[8, 0, 3, 0, 2, 1, 1, 0x11, 0],
        );
        let mut huffman = [0; 18];
        huffman[1] = 1;
        push_segment(&mut bytes, 0xc4, &huffman);
        huffman[0] = 16;
        push_segment(&mut bytes, 0xc4, &huffman);
        if progressive {
            push_segment(&mut bytes, 0xda, &[1, 1, 0, 0, 0, 0]);
            bytes.push(0x7f);
            push_segment(&mut bytes, 0xda, &[1, 1, 0, 1, 63, 0]);
            bytes.push(0x7f);
        } else {
            push_segment(&mut bytes, 0xda, &[1, 1, 0, 0, 63, 0]);
            bytes.push(0x3f);
        }
        bytes.extend_from_slice(&[0xff, 0xd9]);
        bytes
    }

    fn orientation_segment(orientation: u16, le: bool) -> Vec<u8> {
        let short = |value: u16| {
            if le {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            }
        };
        let long = |value: u32| {
            if le {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            }
        };
        let mut exif = Vec::from(b"Exif\0\0");
        exif.extend_from_slice(if le { b"II" } else { b"MM" });
        exif.extend(short(42));
        exif.extend(long(8));
        exif.extend(short(1));
        exif.extend(short(0x0112));
        exif.extend(short(3));
        exif.extend(long(1));
        exif.extend(short(orientation));
        exif.extend(short(0));
        exif.extend(long(0));
        exif
    }

    #[test]
    fn performs_all_eight_orientation_mappings_for_both_tiff_byte_orders() {
        let expected = [
            [1, 2, 3, 4, 5, 6],
            [2, 1, 4, 3, 6, 5],
            [6, 5, 4, 3, 2, 1],
            [5, 6, 3, 4, 1, 2],
            [1, 3, 5, 2, 4, 6],
            [5, 3, 1, 6, 4, 2],
            [6, 4, 2, 5, 3, 1],
            [2, 4, 6, 1, 3, 5],
        ];
        for le in [true, false] {
            for orientation in 1..=8 {
                let source = gray_jpeg(false);
                let mut bytes = source[..2].to_vec();
                push_segment(&mut bytes, 0xe1, &orientation_segment(orientation, le));
                bytes.extend_from_slice(&source[2..]);
                let jpeg = Jpeg::parse(&bytes).unwrap();
                assert_eq!(jpeg.bytes, source);
                assert_eq!(jpeg.orientation, orientation);
                let (w, h, rgba) = oriented_rgba(&jpeg, &[1, 2, 3, 4, 5, 6]);
                assert_eq!((w, h), if orientation > 4 { (3, 2) } else { (2, 3) });
                let values: Vec<_> = rgba.chunks_exact(4).map(|p| p[0]).collect();
                assert_eq!(values, expected[usize::from(orientation - 1)]);
                let doc = crate::Document::from_jpeg(&bytes, "photo").unwrap();
                let bounds = doc.bounds("photo").unwrap();
                assert_eq!((bounds.width, bounds.height), (w as f64, h as f64));
            }
        }
    }

    #[test]
    fn baseline_and_progressive_gray_normalize_to_the_same_png() {
        let baseline = normalized_jpeg(&gray_jpeg(false)).unwrap();
        let progressive = normalized_jpeg(&gray_jpeg(true)).unwrap();
        assert_eq!(baseline.png, progressive.png);
        let (_, _, rgba) = super::super::decode_rgba(&baseline.png, true).unwrap();
        assert_eq!(rgba, [128, 128, 128, 255].repeat(6));
    }

    #[test]
    fn rejects_profiles_and_malformed_or_excessive_images() {
        let jpeg = gray_jpeg(false);
        for length in 0..jpeg.len() {
            assert!(
                normalized_jpeg(&jpeg[..length]).is_err(),
                "accepted prefix of {length} bytes"
            );
        }
        let mut profile = jpeg[..2].to_vec();
        push_segment(&mut profile, 0xe2, b"ICC_PROFILE\0\x01\x01bad profile");
        profile.extend_from_slice(&jpeg[2..]);
        assert!(
            normalized_jpeg(&profile)
                .unwrap_err()
                .contains("color profile")
        );
        assert!(normalized_jpeg(&vec![0; JPEG_IMPORT_MAX_BYTES + 1]).is_err());
        let mut huge = jpeg.clone();
        let sof = huge
            .windows(2)
            .position(|bytes| bytes == [0xff, 0xc0])
            .unwrap();
        huge[sof + 5..sof + 9].copy_from_slice(&[0x10, 0, 0x10, 0]);
        assert!(normalized_jpeg(&huge).unwrap_err().contains("dimensions"));

        let mut corrupt_exif = jpeg[..2].to_vec();
        push_segment(&mut corrupt_exif, 0xe1, b"Exif\0\0II\x2a\0\xff\xff\xff\xff");
        corrupt_exif.extend_from_slice(&jpeg[2..]);
        assert_eq!(
            normalized_jpeg(&corrupt_exif).unwrap().png,
            normalized_jpeg(&jpeg).unwrap().png
        );
    }
}
