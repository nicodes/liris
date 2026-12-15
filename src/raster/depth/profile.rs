use std::collections::BTreeMap;

use super::{Transfer, srgb_to_linear};

pub(super) const MAX_ICC_BYTES: usize = 65_536;
pub(super) const CHROMATICITIES: [f32; 8] = [0.3127, 0.3290, 0.64, 0.33, 0.30, 0.60, 0.15, 0.06];
const MATRIX: [[f32; 3]; 3] = [
    [0.436075, 0.222505, 0.013932],
    [0.385065, 0.716879, 0.097105],
    [0.143080, 0.060617, 0.714173],
];
const WHITE: [f32; 3] = [0.96422, 1.0, 0.82521];

pub(super) fn parse(bytes: &[u8]) -> Result<Transfer, String> {
    if bytes.len() < 132
        || bytes.len() > MAX_ICC_BYTES
        || be32(bytes, 0)? as usize != bytes.len()
        || bytes.get(36..40) != Some(b"acsp")
        || bytes.get(16..24) != Some(b"RGB XYZ ")
        || !matches!(bytes.get(12..16), Some(b"mntr" | b"scnr"))
    {
        return Err("unsupported or malformed RGB ICC profile".into());
    }
    let count = be32(bytes, 128)? as usize;
    let end = 132 + count.min(64) * 12;
    if !(7..=64).contains(&count) || end > bytes.len() {
        return Err("invalid ICC tag table".into());
    }
    let mut tags = BTreeMap::new();
    for record in bytes[132..end].chunks_exact(12) {
        let name: [u8; 4] = record[..4].try_into().expect("tag ID");
        let start = be32(record, 4)? as usize;
        let size = be32(record, 8)? as usize;
        if start < end || size == 0 || !start.is_multiple_of(4) || size > MAX_ICC_BYTES {
            return Err("invalid ICC tag bounds".into());
        }
        let body = bytes
            .get(start..start.saturating_add(size))
            .ok_or("truncated ICC tag")?;
        if tags.insert(name, body).is_some() {
            return Err("duplicate ICC tag".into());
        }
        if matches!(
            &name,
            b"A2B0"
                | b"A2B1"
                | b"A2B2"
                | b"B2A0"
                | b"B2A1"
                | b"B2A2"
                | b"D2B0"
                | b"D2B1"
                | b"D2B2"
                | b"B2D0"
                | b"B2D1"
                | b"B2D2"
        ) {
            return Err("ICC LUT profiles are outside the sRGB matrix profile scope".into());
        }
    }
    let require = |key: &[u8; 4]| {
        tags.get(key)
            .copied()
            .ok_or("ICC matrix profile is missing a color tag")
    };
    for (key, expected) in [
        (b"rXYZ", MATRIX[0]),
        (b"gXYZ", MATRIX[1]),
        (b"bXYZ", MATRIX[2]),
        (b"wtpt", WHITE),
    ] {
        let data = require(key)?;
        if data.len() != 20 || &data[..4] != b"XYZ " {
            return Err("unsupported ICC matrix tag".into());
        }
        for (i, expected) in expected.into_iter().enumerate() {
            if (fixed(data, 8 + i * 4)? - expected).abs() > 0.0025 {
                return Err("ICC primaries or white point are outside the sRGB gamut".into());
            }
        }
    }
    let channels = [b"rTRC", b"gTRC", b"bTRC"]
        .map(|name| require(name).map_err(str::to_owned).and_then(curve));
    let [red, green, blue] = channels;
    let transfer = red?;
    if green? != transfer || blue? != transfer {
        return Err("ICC red, green and blue transfer curves must match".into());
    }
    Ok(transfer)
}

fn curve(bytes: &[u8]) -> Result<Transfer, String> {
    match bytes.get(..4) {
        Some(b"para") => {
            let kind = be16(bytes, 8)?;
            let len = match kind {
                0 => 1,
                3 => 5,
                4 => 7,
                _ => return Err("unsupported ICC parametric transfer type".into()),
            };
            if bytes.len() != 12 + len * 4 {
                return Err("invalid ICC parametric curve length".into());
            }
            let mut params = [0.0; 7];
            for (i, value) in params.iter_mut().take(len).enumerate() {
                *value = fixed(bytes, 12 + i * 4)?;
            }
            let [g, a, b, c, d, e, f] = params;
            if g <= 0.0 || g > 5.0 {
                return Err("invalid ICC curve exponent".into());
            }
            if kind == 0 {
                classify_curve(|v| v.powf(g))
            } else {
                classify_curve(|v| {
                    if v >= d {
                        (a * v + b).powf(g) + e
                    } else {
                        c * v + f
                    }
                })
            }
        }
        Some(b"curv") => {
            let count = be32(bytes, 8)? as usize;
            if count > 4096 || bytes.len() != 12 + count * 2 {
                return Err("invalid ICC sampled curve length".into());
            }
            match count {
                0 => Ok(Transfer::LinearSrgb),
                1 => {
                    let gamma = f32::from(be16(bytes, 12)?) / 256.0;
                    classify_curve(|v| v.powf(gamma))
                }
                _ => {
                    let table = bytes[12..]
                        .chunks_exact(2)
                        .map(|v| f32::from(u16::from_be_bytes([v[0], v[1]])) / 65535.0)
                        .collect::<Vec<_>>();
                    if table.windows(2).any(|pair| pair[0] > pair[1]) {
                        return Err("ICC curve must be monotone".into());
                    }
                    classify_curve(|v| {
                        let position = v * (count - 1) as f32;
                        let index = position as usize;
                        let next = (index + 1).min(count - 1);
                        table[index] + (table[next] - table[index]) * (position - index as f32)
                    })
                }
            }
        }
        _ => Err("unsupported ICC transfer curve type".into()),
    }
}

fn classify_curve(sample: impl Fn(f32) -> f32) -> Result<Transfer, String> {
    let mut linear = 0.0_f32;
    let mut srgb = 0.0_f32;
    for i in 0..=1024 {
        let x = i as f32 / 1024.0;
        let v = sample(x);
        if !v.is_finite() || !(-0.003..=1.003).contains(&v) {
            return Err("ICC transfer curve has invalid samples".into());
        }
        linear = linear.max((v - x).abs());
        srgb = srgb.max((v - srgb_to_linear(x)).abs());
    }
    if linear <= 0.0015 {
        Ok(Transfer::LinearSrgb)
    } else if srgb <= 0.0015 {
        Ok(Transfer::Srgb)
    } else {
        Err("ICC transfer curve is outside standard sRGB and linear sRGB".into())
    }
}

fn be32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    bytes
        .get(offset..offset + 4)
        .map(|word| u32::from_be_bytes(word.try_into().expect("four byte ICC word")))
        .ok_or_else(|| "truncated ICC value".into())
}

fn be16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    bytes
        .get(offset..offset + 2)
        .map(|word| u16::from_be_bytes(word.try_into().expect("two byte ICC word")))
        .ok_or_else(|| "truncated ICC value".into())
}

fn fixed(bytes: &[u8], offset: usize) -> Result<f32, String> {
    Ok((be32(bytes, offset)? as i32) as f32 / 65536.0)
}

fn fixed_bytes(value: f32) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

pub(super) fn canonical(transfer: Transfer) -> Vec<u8> {
    let xyz = |values: [f32; 3]| {
        let mut tag = b"XYZ \0\0\0\0".to_vec();
        tag.extend(values.into_iter().flat_map(fixed_bytes));
        tag
    };
    let mut trc = b"para\0\0\0\0".to_vec();
    let name = match transfer {
        Transfer::Srgb => {
            trc.extend([0, 3, 0, 0]);
            trc.extend(
                [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045]
                    .into_iter()
                    .flat_map(fixed_bytes),
            );
            "Liris sRGB"
        }
        Transfer::LinearSrgb => {
            trc.extend([0, 0, 0, 0]);
            trc.extend(fixed_bytes(1.0));
            "Liris linear sRGB"
        }
    };
    let tags = [
        (*b"desc", localized(name)),
        (*b"cprt", localized("Liris standard RGB profile")),
        (*b"wtpt", xyz(WHITE)),
        (*b"rXYZ", xyz(MATRIX[0])),
        (*b"gXYZ", xyz(MATRIX[1])),
        (*b"bXYZ", xyz(MATRIX[2])),
        (*b"rTRC", trc.clone()),
        (*b"gTRC", trc.clone()),
        (*b"bTRC", trc),
    ];
    let mut data = vec![0_u8; 132 + tags.len() * 12];
    data[8..12].copy_from_slice(&[4, 0x30, 0, 0]);
    data[12..24].copy_from_slice(b"mntrRGB XYZ ");
    for (index, value) in [2026_u16, 1, 1, 0, 0, 0].into_iter().enumerate() {
        data[24 + index * 2..26 + index * 2].copy_from_slice(&value.to_be_bytes());
    }
    data[36..40].copy_from_slice(b"acsp");
    for (index, value) in WHITE.into_iter().enumerate() {
        data[68 + index * 4..72 + index * 4].copy_from_slice(&fixed_bytes(value));
    }
    data[80..84].copy_from_slice(b"Lirs");
    data[128..132].copy_from_slice(&(tags.len() as u32).to_be_bytes());
    for (index, (tag, value)) in tags.into_iter().enumerate() {
        while !data.len().is_multiple_of(4) {
            data.push(0);
        }
        let pos = 132 + index * 12;
        let offset = data.len() as u32;
        data[pos..pos + 4].copy_from_slice(&tag);
        data[pos + 4..pos + 8].copy_from_slice(&offset.to_be_bytes());
        data[pos + 8..pos + 12].copy_from_slice(&(value.len() as u32).to_be_bytes());
        data.extend(value);
    }
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let len = data.len() as u32;
    data[..4].copy_from_slice(&len.to_be_bytes());
    data
}

fn localized(value: &str) -> Vec<u8> {
    let mut tag = b"mluc\0\0\0\0".to_vec();
    tag.extend(1_u32.to_be_bytes());
    tag.extend(12_u32.to_be_bytes());
    tag.extend(b"enUS");
    let utf16 = value
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect::<Vec<_>>();
    tag.extend((utf16.len() as u32).to_be_bytes());
    tag.extend(28_u32.to_be_bytes());
    tag.extend(utf16);
    tag
}
