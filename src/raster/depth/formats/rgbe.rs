use super::*;

pub(super) fn read(bytes: &[u8]) -> Result<Original, String> {
    let mut cursor = 0;
    let mut format = false;
    let mut chromaticities = false;
    let magic = line(bytes, &mut cursor)?;
    if !matches!(magic, "#?RADIANCE" | "#?RGBE") {
        return Err("invalid Radiance signature".into());
    }
    loop {
        let value = line(bytes, &mut cursor)?;
        if value.is_empty() {
            break;
        }
        if value.starts_with('#') {
            continue;
        }
        let (key, v) = value.split_once('=').ok_or("malformed Radiance header")?;
        match key {
            "FORMAT" if !format && v == "32-bit_rle_rgbe" => format = true,
            "PRIMARIES" if !chromaticities => {
                let values = v
                    .split_ascii_whitespace()
                    .map(|n| n.parse::<f32>().map_err(|_| "invalid Radiance primaries"))
                    .collect::<Result<Vec<_>, _>>()?;
                let [rx, ry, gx, gy, bx, by, wx, wy] = values.as_slice() else {
                    return Err("Radiance requires eight chromaticities".into());
                };
                if [*wx, *wy, *rx, *ry, *gx, *gy, *bx, *by]
                    .into_iter()
                    .zip(CHROMATICITIES)
                    .any(|(actual, expected)| {
                        !actual.is_finite() || (actual - expected).abs() > 0.0005
                    })
                {
                    return Err("Radiance primaries are outside linear sRGB".into());
                }
                chromaticities = true;
            }
            "EXPOSURE" | "GAMMA" if v.parse::<f32>().is_ok_and(|factor| factor == 1.0) => (),
            "SOFTWARE" | "VIEW" | "CAPDATE" => (),
            _ => return Err(format!("unsupported Radiance header field {key:?}")),
        }
    }
    if !format {
        return Err("Radiance HDR requires 32-bit_rle_rgbe encoding".into());
    }
    let orientation = line(bytes, &mut cursor)?;
    let fields = orientation.split_ascii_whitespace().collect::<Vec<_>>();
    let ["-Y", h, "+X", w] = fields.as_slice() else {
        return Err("Radiance requires top-down -Y / +X scanlines".into());
    };
    let width = w.parse::<u32>().map_err(|_| "invalid Radiance width")?;
    let height = h.parse::<u32>().map_err(|_| "invalid Radiance height")?;
    let count = dimensions(width, height)?;
    let mut pixels = Vec::with_capacity(count);
    let mut planar = vec![0; width as usize * 4];
    for _ in 0..height {
        let first = bytes
            .get(cursor..cursor + 4)
            .ok_or("truncated Radiance scanline")?;
        if width >= 8 && first[0] == 2 && first[1] == 2 && first[2] & 0x80 == 0 {
            let advertised = u32::from(u16::from_be_bytes([first[2], first[3]]));
            if advertised != width {
                return Err("Radiance scanline width does not match its header".into());
            }
            cursor += 4;
            for channel in planar.chunks_exact_mut(width as usize) {
                decode_channel(bytes, &mut cursor, channel)?;
            }
            for x in 0..width as usize {
                let pixel = std::array::from_fn(|channel| planar[channel * width as usize + x]);
                pixels.push(decode(pixel));
            }
        } else {
            let end = cursor
                .checked_add(width as usize * 4)
                .ok_or("invalid Radiance scanline length")?;
            let data = bytes
                .get(cursor..end)
                .ok_or("truncated Radiance raw scanline")?;
            for pixel in data.chunks_exact(4) {
                let sample: [u8; 4] = pixel.try_into().expect("packed Radiance pixel");
                if sample[..3] == [1, 1, 1] {
                    return Err("legacy repeated-pixel Radiance scanlines are unsupported".into());
                }
                pixels.push(decode(sample));
            }
            cursor = end;
        }
    }
    if cursor != bytes.len() {
        return Err("unexpected Radiance trailing data".into());
    }
    Ok(Original {
        width,
        height,
        format: DepthFormat::Hdr,
        print_density: None,
        depth: 32,
        color: SourceColor {
            transfer: Transfer::LinearSrgb,
            profile: if chromaticities {
                Profile::Primaries
            } else {
                Profile::Assumed
            },
        },
        pixels,
    })
}

fn line<'a>(bytes: &'a [u8], cursor: &mut usize) -> Result<&'a str, String> {
    if *cursor > 8192 {
        return Err("Radiance header exceeds 8 KiB".into());
    }
    let start = *cursor;
    let end = bytes
        .get(start..)
        .ok_or("truncated Radiance header")?
        .iter()
        .take(1025)
        .position(|&byte| byte == b'\n')
        .map(|offset| start + offset)
        .ok_or("invalid Radiance header line")?;
    *cursor = end + 1;
    std::str::from_utf8(&bytes[start..end])
        .map(|line| line.trim_end_matches('\r'))
        .map_err(|_| "Radiance header must be valid UTF-8".into())
}

fn decode_channel(bytes: &[u8], cursor: &mut usize, channel: &mut [u8]) -> Result<(), String> {
    let mut position = 0;
    while position < channel.len() {
        let code = *bytes.get(*cursor).ok_or("truncated Radiance packet")?;
        *cursor += 1;
        let count = if code > 128 { code - 128 } else { code } as usize;
        let end = position + count;
        if count == 0 || end > channel.len() {
            return Err("invalid Radiance run length".into());
        }
        if code > 128 {
            let value = *bytes
                .get(*cursor)
                .ok_or("truncated Radiance repeat packet")?;
            *cursor += 1;
            channel[position..end].fill(value);
        } else {
            let data = bytes
                .get(*cursor..*cursor + count)
                .ok_or("truncated Radiance literal packet")?;
            *cursor += count;
            channel[position..end].copy_from_slice(data);
        }
        position = end;
    }
    Ok(())
}

fn decode([r, g, b, e]: [u8; 4]) -> Pixel {
    if e == 0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let scale = 2.0_f64.powi(i32::from(e) - 136);
    [
        (f64::from(r) * scale) as f32,
        (f64::from(g) * scale) as f32,
        (f64::from(b) * scale) as f32,
        1.0,
    ]
}

fn encode(rgb: Pixel) -> [u8; 4] {
    let [r, g, b, _] = matte_white(rgb);
    let max = r.max(g).max(b);
    if max == 0.0 {
        return [0; 4];
    }
    let exponent = ((f64::from(max).to_bits() >> 52) as i32 - 1022).max(-127);
    let scale = 2.0_f64.powi(8 - exponent);
    let [r, g, b] =
        [r, g, b].map(|channel| (f64::from(channel) * scale).floor().clamp(0.0, 255.0) as u8);
    [r, g, b, (exponent + 128) as u8]
}

pub(super) fn write(width: u32, height: u32, pixels: &[Pixel]) -> Result<Vec<u8>, String> {
    if pixels.iter().any(|&pixel| {
        matte_white(pixel)[..3]
            .iter()
            .any(|value| *value > MAX_LINEAR)
    }) {
        return Err(
            "Radiance Photo export exceeds the supported linear sample range; lower exposure"
                .into(),
        );
    }
    let mut bytes=format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y {height} +X {width}\n").into_bytes();
    for row in pixels.chunks_exact(width as usize) {
        let encoded = row.iter().copied().map(encode).collect::<Vec<_>>();
        if width < 8 {
            bytes.extend(encoded.into_iter().flatten());
            continue;
        }
        bytes.extend([2, 2, (width >> 8) as u8, width as u8]);
        for channel in 0..4 {
            for packet in encoded.chunks(128) {
                bytes.push(packet.len() as u8);
                bytes.extend(packet.iter().map(|pixel| pixel[channel]));
            }
        }
    }
    Ok(bytes)
}
