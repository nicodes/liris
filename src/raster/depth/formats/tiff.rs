use std::collections::BTreeMap;

use super::*;

const WIDTH: u16 = 256;
const HEIGHT: u16 = 257;
const BITS: u16 = 258;
const COMPRESSION: u16 = 259;
const PHOTOMETRIC: u16 = 262;
const STRIP_OFFSETS: u16 = 273;
const ORIENTATION: u16 = 274;
const CHANNELS: u16 = 277;
const ROWS_PER_STRIP: u16 = 278;
const BYTE_COUNTS: u16 = 279;
const PLANAR: u16 = 284;
const PREDICTOR: u16 = 317;
const EXTRA: u16 = 338;
const SAMPLE_FORMAT: u16 = 339;
const ICC: u16 = 34675;

#[derive(Clone, Copy)]
enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    fn short(self, bytes: &[u8]) -> u16 {
        let value = bytes.try_into().expect("two-byte TIFF word");
        match self {
            Self::Little => u16::from_le_bytes(value),
            Self::Big => u16::from_be_bytes(value),
        }
    }
    fn long(self, bytes: &[u8]) -> u32 {
        let value = bytes.try_into().expect("four-byte TIFF word");
        match self {
            Self::Little => u32::from_le_bytes(value),
            Self::Big => u32::from_be_bytes(value),
        }
    }
}

struct Reader<'a> {
    order: ByteOrder,
    bytes: &'a [u8],
    directory: std::ops::Range<usize>,
    fields: BTreeMap<u16, Tag<'a>>,
}

struct Tag<'a> {
    kind: u16,
    count: usize,
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        let order = if bytes.starts_with(b"II\x2a\0") {
            ByteOrder::Little
        } else if bytes.starts_with(b"MM\0\x2a") {
            ByteOrder::Big
        } else {
            return Err("expected classic TIFF magic".into());
        };
        let offset = order.long(bytes.get(4..8).ok_or("missing TIFF directory offset")?) as usize;
        if offset < 8 || !offset.is_multiple_of(2) {
            return Err("invalid TIFF directory offset".into());
        }
        let count = usize::from(order.short(slice(bytes, offset, 2)?));
        if count == 0 || count > 128 {
            return Err("invalid TIFF directory field count".into());
        }
        let size = 2 + count * 12 + 4;
        let table = slice(bytes, offset, size)?;
        let directory = offset..offset + table.len();
        let records = &table[2..table.len() - 4];
        if order.long(&table[table.len() - 4..]) != 0 {
            return Err(
                "high-depth Photo requires a single TIFF image without thumbnails or pages".into(),
            );
        }
        let mut fields = BTreeMap::new();
        for record in records.chunks_exact(12) {
            let name = order.short(&record[..2]);
            let kind = order.short(&record[2..4]);
            let count = order.long(&record[4..8]) as usize;
            let component = match kind {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 => 4,
                5 | 10 | 12 => 8,
                _ => return Err("unsupported TIFF field type".into()),
            };
            let len = count
                .checked_mul(component)
                .filter(|len| *len <= PHOTO_DEPTH_MAX_BYTES)
                .ok_or("invalid TIFF field size")?;
            let value = if len <= 4 {
                &record[8..8 + len]
            } else {
                let address = order.long(&record[8..12]) as usize;
                let value = slice(bytes, address, len)?;
                if address < 8
                    || !address.is_multiple_of(2)
                    || overlap(&directory, &(address..address + value.len()))
                {
                    return Err("invalid TIFF field data offset".into());
                }
                value
            };
            if fields
                .insert(
                    name,
                    Tag {
                        kind,
                        count,
                        bytes: value,
                    },
                )
                .is_some()
            {
                return Err(format!("duplicate TIFF field {name}"));
            }
        }
        Ok(Self {
            order,
            bytes,
            directory,
            fields,
        })
    }

    fn values(&self, tag: u16, limit: usize) -> Result<Option<Vec<u32>>, String> {
        let Some(field) = self.fields.get(&tag) else {
            return Ok(None);
        };
        if field.count == 0 || field.count > limit {
            return Err(format!("invalid TIFF field {tag} value count"));
        }
        Ok(Some(match field.kind {
            3 => field
                .bytes
                .chunks_exact(2)
                .map(|value| u32::from(self.order.short(value)))
                .collect(),
            4 => field
                .bytes
                .chunks_exact(4)
                .map(|value| self.order.long(value))
                .collect(),
            _ => {
                return Err(format!(
                    "TIFF field {tag} requires unsigned SHORT or LONG values"
                ));
            }
        }))
    }

    fn scalar(&self, tag: u16, default: Option<u32>) -> Result<u32, String> {
        self.values(tag, 1)?
            .map(|values| values[0])
            .or(default)
            .ok_or_else(|| format!("missing TIFF field {tag}"))
    }

    fn color(&self, depth: u8) -> Result<SourceColor, String> {
        if let Some(tag) = self.fields.get(&ICC) {
            if tag.kind != 7 {
                return Err("TIFF ICC profile has an invalid field type".into());
            }
            let transfer = profile::parse(tag.bytes)?;
            if depth == 32 && transfer != Transfer::LinearSrgb {
                return Err("floating-point TIFF requires a linear sRGB profile".into());
            }
            return Ok(SourceColor {
                transfer,
                profile: Profile::Icc,
            });
        }
        if [301, 318, 319, 342]
            .iter()
            .any(|tag| self.fields.contains_key(tag))
        {
            return Err(
                "TIFF custom transfer functions or color primaries require a supported ICC profile"
                    .into(),
            );
        }
        Ok(SourceColor {
            transfer: if depth == 32 {
                Transfer::LinearSrgb
            } else {
                Transfer::Srgb
            },
            profile: Profile::Assumed,
        })
    }
}

fn overlap(a: &std::ops::Range<usize>, b: &std::ops::Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn slice(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], String> {
    let end = offset
        .checked_add(len)
        .ok_or("TIFF field offset overflow")?;
    bytes
        .get(offset..end)
        .ok_or_else(|| "truncated TIFF field".into())
}

/// Validate the single-image, 8-bit strip layout of an extracted cached raster.
pub(crate) fn validate_cached_tiff(
    bytes: &[u8],
    width: u32,
    height: u32,
    decode: bool,
) -> Result<(), String> {
    cached_tiff(bytes, width, height, decode, false).map(|_| ())
}

pub(crate) fn decode_cached_tiff_rgba(
    bytes: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    cached_tiff(bytes, width, height, true, true)
}

fn cached_tiff(
    bytes: &[u8],
    width: u32,
    height: u32,
    decode: bool,
    placement: bool,
) -> Result<Vec<u8>, String> {
    let invalid = "unsupported cached TIFF strip layout";
    let tiff = Reader::new(bytes)?;
    if placement
        && (bytes.len() > 2 * 1024 * 1024
            || width.max(height) > 2048
            || u64::from(width) * u64::from(height) > 2_000_000
            || tiff.scalar(266, Some(1))? != 1
            || [290, 291, 300, 301, 318, 319, 320, 342, ICC]
                .iter()
                .any(|tag| tiff.fields.contains_key(tag)))
    {
        return Err("Cached TIFF placement requires bounded 8-bit gray or RGB in default color and sample order".into());
    }
    let mode = tiff.scalar(COMPRESSION, Some(1))?;
    let predictor = tiff.scalar(PREDICTOR, Some(1))?;
    let samples = tiff.scalar(CHANNELS, Some(1))?;
    let rows = tiff.scalar(ROWS_PER_STRIP, Some(height))?;
    if width == 0
        || height == 0
        || tiff.scalar(WIDTH, None)? != width
        || tiff.scalar(HEIGHT, None)? != height
        || !matches!(mode, 1 | 5)
        || !matches!((mode, predictor), (1, 1) | (5, 1 | 2))
        || tiff.scalar(PLANAR, Some(1))? != 1
        || tiff.scalar(ORIENTATION, Some(1))? != 1
        || rows == 0
        || !matches!(
            (tiff.scalar(PHOTOMETRIC, None)?, samples),
            (1, 1) | (2, 3 | 4)
        )
        || [322, 323, 324, 325, 330, 37724]
            .iter()
            .any(|tag| tiff.fields.contains_key(tag))
    {
        return Err(invalid.into());
    }
    let bits = tiff.values(BITS, 4)?.ok_or(invalid)?;
    if !matches!(bits.len(), 1) && bits.len() != samples as usize
        || bits.iter().any(|bits| *bits != 8)
        || tiff
            .values(SAMPLE_FORMAT, 4)?
            .is_some_and(|values| values.iter().any(|value| *value != 1))
        || !matches!(
            (samples, tiff.values(EXTRA, 1)?.as_deref()),
            (4, Some(&[2])) | (1 | 3, None)
        )
    {
        return Err(invalid.into());
    }
    let strips = height.div_ceil(rows) as usize;
    let offsets = tiff.values(STRIP_OFFSETS, strips)?.ok_or(invalid)?;
    let lengths = tiff.values(BYTE_COUNTS, strips)?.ok_or(invalid)?;
    if offsets.len() != strips || lengths.len() != strips {
        return Err(invalid.into());
    }
    let mut seen = Vec::with_capacity(strips);
    let mut output = Vec::new();
    let mut rgba = Vec::new();
    for (i, (start, length)) in offsets.into_iter().zip(lengths).enumerate() {
        let start = start as usize;
        let length = length as usize;
        let input = slice(bytes, start, length)?;
        let region = start..start + length;
        if start < 8
            || length == 0
            || overlap(&tiff.directory, &region)
            || seen.iter().any(|other| overlap(other, &region))
            || (placement
                && tiff.fields.values().any(|tag| {
                    let offset = tag.bytes.as_ptr() as usize - bytes.as_ptr() as usize;
                    overlap(&(offset..offset + tag.bytes.len()), &region)
                }))
        {
            return Err(invalid.into());
        }
        seen.push(region);
        let required =
            u64::from(width) * u64::from(samples) * u64::from(rows.min(height - (i as u32) * rows));
        let required = usize::try_from(required).map_err(|_| invalid)?;
        if mode == 1 && required != input.len() {
            return Err(invalid.into());
        }
        if decode && mode == 5 {
            output.resize(required.checked_add(1).ok_or(invalid)?, 0);
            validate_lzw_strip(input, &mut output)?;
            if placement && predictor == 2 {
                let stride = width as usize * samples as usize;
                for row in output[..required].chunks_exact_mut(stride) {
                    for offset in samples as usize..row.len() {
                        row[offset] = row[offset].wrapping_add(row[offset - samples as usize]);
                    }
                }
            }
        }
        if placement {
            let data = if mode == 1 {
                input
            } else {
                &output[..required]
            };
            for pixel in data.chunks_exact(samples as usize) {
                let color = match pixel {
                    [gray] => [*gray, *gray, *gray, 255],
                    [r, g, b] => [*r, *g, *b, 255],
                    [r, g, b, a] => [*r, *g, *b, *a],
                    _ => unreachable!("TIFF sample layout was validated"),
                };
                rgba.extend_from_slice(&color);
            }
        }
    }
    Ok(rgba)
}

fn validate_lzw_strip(mut input: &[u8], mut output: &mut [u8]) -> Result<(), String> {
    let mut decoder = weezl::decode::Decoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8);
    loop {
        let step = decoder.decode_bytes(input, output);
        input = &input[step.consumed_in..];
        output = &mut output[step.consumed_out..];
        match step.status {
            Ok(weezl::LzwStatus::Done) if input.is_empty() && output.len() == 1 => return Ok(()),
            Ok(weezl::LzwStatus::Ok)
                if step.consumed_in + step.consumed_out != 0 && !output.is_empty() => {}
            _ => return Err("cached TIFF compressed strip is incomplete".into()),
        }
    }
}

pub(super) fn read(bytes: &[u8]) -> Result<Original, String> {
    let tiff = Reader::new(bytes)?;
    let width = tiff.scalar(WIDTH, None)?;
    let height = tiff.scalar(HEIGHT, None)?;
    let total = dimensions(width, height)?;
    if tiff.scalar(COMPRESSION, Some(1))? != 1
        || tiff.scalar(PREDICTOR, Some(1))? != 1
        || tiff.scalar(PLANAR, Some(1))? != 1
        || tiff.scalar(ORIENTATION, Some(1))? != 1
    {
        return Err("high-depth TIFF requires uncompressed chunky samples, no predictor and top-left orientation".into());
    }
    if [322, 323, 324, 325, 330, 37724]
        .iter()
        .any(|name| tiff.fields.contains_key(name))
    {
        return Err(
            "tiled TIFF, subimages and embedded Photoshop layer data are unsupported".into(),
        );
    }
    let channels = tiff.scalar(CHANNELS, Some(1))? as usize;
    let channels_rgb = match (tiff.scalar(PHOTOMETRIC, None)?, channels) {
        (2, 3 | 4) => true,
        (1, 1 | 2) => false,
        _ => {
            return Err("TIFF must use RGB or black-is-zero grayscale, with optional alpha".into());
        }
    };
    let alpha = if channels_rgb {
        channels == 4
    } else {
        channels == 2
    };
    let extra = tiff.values(EXTRA, 1)?;
    if alpha && extra.as_deref() != Some(&[2]) || !alpha && extra.is_some() {
        return Err("TIFF alpha must be explicitly unassociated".into());
    }
    let bits = tiff
        .values(BITS, 4)?
        .ok_or("missing TIFF bits per sample")?;
    let depth = u8::try_from(bits[0]).map_err(|_| "invalid TIFF sample depth")?;
    if !matches!(depth, 8 | 16 | 32)
        || !matches!(bits.len(), 1) && bits.len() != channels
        || bits.iter().any(|&n| n != u32::from(depth))
    {
        return Err("TIFF requires a uniform 8-, 16- or 32-bit sample layout".into());
    }
    let sample_format = tiff.values(SAMPLE_FORMAT, 4)?.unwrap_or_else(|| vec![1]);
    let expected = if depth == 32 { 3 } else { 1 };
    if !matches!(sample_format.len(), 1) && sample_format.len() != channels
        || sample_format.iter().any(|&n| n != expected)
    {
        return Err("TIFF requires unsigned 8/16-bit or IEEE floating-point 32-bit samples".into());
    }
    let color = tiff.color(depth)?;
    let rows = tiff.scalar(ROWS_PER_STRIP, Some(height))?;
    if rows == 0 {
        return Err("invalid TIFF rows per strip".into());
    }
    let expected = height.div_ceil(rows) as usize;
    let strips = tiff
        .values(STRIP_OFFSETS, MAX_SIDE as usize)?
        .ok_or("missing TIFF strip offsets")?;
    let counts = tiff
        .values(BYTE_COUNTS, MAX_SIDE as usize)?
        .ok_or("missing TIFF strip lengths")?;
    if strips.len() != expected || counts.len() != expected {
        return Err("TIFF strip count does not match its dimensions".into());
    }
    let stride = channels * (depth / 8) as usize;
    let mut regions = Vec::with_capacity(expected);
    let mut pixels = Vec::with_capacity(total);
    for (index, (&offset, &length)) in strips.iter().zip(&counts).enumerate() {
        let rows = rows.min(height - rows * index as u32);
        let required = width as usize * rows as usize * stride;
        if length as usize != required || offset < 8 {
            return Err("TIFF strip length does not match its packed samples".into());
        }
        let start = offset as usize;
        let end = start
            .checked_add(required)
            .ok_or("invalid TIFF strip offset")?;
        let region = start..end;
        if overlap(&tiff.directory, &region) {
            return Err("TIFF strip overlaps its metadata directory".into());
        }
        regions.push(region);
        for data in slice(tiff.bytes, start, required)?.chunks_exact(stride) {
            let get = |index: usize| match depth {
                8 => f32::from(data[index]) / 255.0,
                16 => f32::from(tiff.order.short(&data[index * 2..index * 2 + 2])) / 65535.0,
                _ => f32::from_bits(tiff.order.long(&data[index * 4..index * 4 + 4])),
            };
            let rgb = if channels_rgb {
                [get(0), get(1), get(2)]
            } else {
                [get(0); 3]
            };
            let [r, g, b] = color.decode_rgb(rgb);
            pixels.push([r, g, b, if alpha { get(channels - 1) } else { 1.0 }]);
        }
    }
    regions.sort_unstable_by_key(|region| region.start);
    if regions.windows(2).any(|pair| overlap(&pair[0], &pair[1])) {
        return Err("overlapping TIFF sample strips".into());
    }
    Ok(Original {
        width,
        height,
        format: DepthFormat::Tiff,
        print_density: None,
        depth,
        color,
        pixels,
    })
}

enum Field {
    Short(Vec<u16>),
    Long(u32),
    Bytes(Vec<u8>),
}

impl Field {
    fn data(self) -> (u16, u32, Vec<u8>) {
        match self {
            Self::Short(values) => (
                3,
                values.len() as u32,
                values.into_iter().flat_map(u16::to_le_bytes).collect(),
            ),
            Self::Long(value) => (4, 1, value.to_le_bytes().to_vec()),
            Self::Bytes(bytes) => (7, bytes.len() as u32, bytes),
        }
    }
}

pub(super) fn write(
    width: u32,
    height: u32,
    pixels: &[Pixel],
    depth: u8,
) -> Result<Vec<u8>, String> {
    let alpha = pixels.iter().any(|pixel| pixel[3] != 1.0);
    let channels = if alpha { 4 } else { 3 };
    let length = pixels.len() * channels * (depth / 8) as usize;
    let transfer = if depth == 32 {
        Transfer::LinearSrgb
    } else {
        Transfer::Srgb
    };
    use Field::{Bytes, Long, Short};
    let mut fields = BTreeMap::from([
        (WIDTH, Long(width)),
        (HEIGHT, Long(height)),
        (BITS, Short(vec![u16::from(depth); channels])),
        (COMPRESSION, Short(vec![1])),
        (PHOTOMETRIC, Short(vec![2])),
        (STRIP_OFFSETS, Long(0)),
        (ORIENTATION, Short(vec![1])),
        (CHANNELS, Short(vec![channels as u16])),
        (ROWS_PER_STRIP, Long(height)),
        (BYTE_COUNTS, Long(length as u32)),
        (PLANAR, Short(vec![1])),
        (
            SAMPLE_FORMAT,
            Short(vec![if depth == 32 { 3 } else { 1 }; channels]),
        ),
        (ICC, Bytes(profile::canonical(transfer))),
    ]);
    if alpha {
        fields.insert(EXTRA, Short(vec![2]));
    }
    let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
    bytes.extend((fields.len() as u16).to_le_bytes());
    bytes.resize(14 + fields.len() * 12, 0);
    let mut strip_field = None;
    for (index, (tag, data)) in fields.into_iter().enumerate() {
        let position = 10 + index * 12;
        let (kind, count, data) = data.data();
        bytes[position..position + 2].copy_from_slice(&tag.to_le_bytes());
        bytes[position + 2..position + 4].copy_from_slice(&kind.to_le_bytes());
        bytes[position + 4..position + 8].copy_from_slice(&count.to_le_bytes());
        if tag == STRIP_OFFSETS {
            strip_field = Some(position + 8);
        }
        if data.len() <= 4 {
            bytes[position + 8..position + 8 + data.len()].copy_from_slice(&data);
        } else {
            align(&mut bytes);
            let offset = bytes.len() as u32;
            bytes[position + 8..position + 12].copy_from_slice(&offset.to_le_bytes());
            bytes.extend(data);
        }
    }
    align(&mut bytes);
    let strip = bytes.len() as u32;
    let field = strip_field.expect("TIFF strip offset tag");
    bytes[field..field + 4].copy_from_slice(&strip.to_le_bytes());
    for &pixel in pixels {
        let encoded = if depth == 32 {
            pixel
        } else {
            display_values(pixel)
        };
        for value in encoded.into_iter().take(channels) {
            match depth {
                8 => bytes.push(as_u8(value)),
                16 => bytes.extend(as_u16(value).to_le_bytes()),
                _ => bytes.extend(value.to_le_bytes()),
            }
        }
    }
    Ok(bytes)
}

fn align(bytes: &mut Vec<u8>) {
    if !bytes.len().is_multiple_of(2) {
        bytes.push(0);
    }
}

#[cfg(test)]
mod cached_tests {
    use super::*;

    #[test]
    fn lzw_predictor_restarts_on_each_grayscale_row() {
        // TIFF MSB LZW codes: clear, 8, 242, 1, 250, end.
        let strip = [0x80, 0x02, 0x1e, 0x40, 0x17, 0xd4, 0x04];
        let count = 11u16;
        let start = u32::from(count) * 12 + 14;
        let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
        bytes.extend(count.to_le_bytes());
        for (tag, value) in [
            (WIDTH, 2),
            (HEIGHT, 2),
            (BITS, 8),
            (COMPRESSION, 5),
            (PHOTOMETRIC, 1),
            (STRIP_OFFSETS, start),
            (CHANNELS, 1),
            (ROWS_PER_STRIP, 2),
            (BYTE_COUNTS, strip.len() as u32),
            (PLANAR, 1),
            (PREDICTOR, 2),
        ] {
            bytes.extend(tag.to_le_bytes());
            bytes.extend(4u16.to_le_bytes());
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(strip);
        assert_eq!(
            decode_cached_tiff_rgba(&bytes, 2, 2).unwrap(),
            [
                8, 8, 8, 255, 250, 250, 250, 255, 1, 1, 1, 255, 251, 251, 251, 255
            ]
        );
        assert!(decode_cached_tiff_rgba(&bytes[..bytes.len() - 1], 2, 2).is_err());
        assert!(decode_cached_tiff_rgba(&bytes, 2, 4096).is_err());
    }

    #[test]
    fn placement_discards_metadata_but_refuses_color_profiles() {
        let mut bytes = write(1, 1, &[[1.0, 0.0, 0.0, 0.5]], 8).unwrap();
        assert!(decode_cached_tiff_rgba(&bytes, 1, 1).is_err());
        let count = u16::from_le_bytes(bytes[8..10].try_into().unwrap()) as usize;
        let icc = bytes[10..10 + count * 12]
            .chunks_exact_mut(12)
            .find(|record| record[..2] == ICC.to_le_bytes())
            .unwrap();
        icc[..2].copy_from_slice(&33333u16.to_le_bytes());
        assert_eq!(
            decode_cached_tiff_rgba(&bytes, 1, 1).unwrap(),
            [255, 0, 0, 128]
        );
    }
}
