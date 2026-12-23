use std::io::{BufReader, Cursor};

use super::profile::{CHROMATICITIES, MAX_ICC_BYTES};
use super::*;

mod rgbe;
mod tiff;
pub(crate) use tiff::{decode_cached_tiff_rgba, validate_cached_tiff};

pub(super) fn read(bytes: &[u8], format: Option<DepthFormat>) -> Result<Original, String> {
    if bytes.len() > PHOTO_DEPTH_MAX_BYTES {
        return Err("high-depth input exceeds 16 MiB".into());
    }
    let detected = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        DepthFormat::Png
    } else if bytes.starts_with(b"II\x2a\x00") || bytes.starts_with(b"MM\x00\x2a") {
        DepthFormat::Tiff
    } else if bytes.starts_with(b"\xff\xd8") {
        DepthFormat::Jpeg
    } else if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
        DepthFormat::Hdr
    } else {
        return Err("expected PNG, classic TIFF, JPEG or Radiance RGBE input".into());
    };
    if format.is_some_and(|declared| declared != detected) {
        return Err("input signature does not match the selected Photo format".into());
    }
    let original = match detected {
        DepthFormat::Png => read_png(bytes),
        DepthFormat::Tiff => tiff::read(bytes),
        DepthFormat::Jpeg => read_jpeg(bytes),
        DepthFormat::Hdr => rgbe::read(bytes),
    }?;
    if original.pixels.len() != dimensions(original.width, original.height)?
        || original.pixels.iter().any(|&pixel| !valid_pixel(pixel))
    {
        return Err(
            "Photo source contains nonfinite, noncanonical, or out-of-range samples".into(),
        );
    }
    Ok(original)
}

pub(super) fn write(
    width: u32,
    height: u32,
    pixels: impl Iterator<Item = Pixel>,
    depth: u8,
    options: &DepthExport,
    print_density: Option<crate::PrintDensity>,
) -> Result<Vec<u8>, String> {
    let pixels = pixels.collect::<Vec<_>>();
    let encoded = match options.format {
        DepthFormat::Png => write_png(width, height, &pixels, depth, print_density),
        DepthFormat::Tiff => tiff::write(width, height, &pixels, depth),
        DepthFormat::Jpeg => write_jpeg(width, height, &pixels, options.quality),
        DepthFormat::Hdr => rgbe::write(width, height, &pixels),
    }?;
    if encoded.len() > PHOTO_DEPTH_MAX_BYTES {
        return Err("high-depth output exceeds 16 MiB".into());
    }
    Ok(encoded)
}

fn read_png(bytes: &[u8]) -> Result<Original, String> {
    let declared_icc = check_png_chunks(bytes)?;
    let mut options = png::DecodeOptions::default();
    options.set_ignore_checksums(false);
    options.set_skip_ancillary_crc_failures(false);
    options.set_ignore_text_chunk(true);
    let mut decoder = png::Decoder::new_with_options(BufReader::new(Cursor::new(bytes)), options);
    decoder.set_limits(png::Limits {
        bytes: PHOTO_DEPTH_MAX_BYTES,
    });
    let info = decoder.read_header_info().map_err(png_error)?;
    let count = dimensions(info.width, info.height)?;
    let (width, height) = (info.width, info.height);
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        _ => return Err("high-depth PNG supports RGB or grayscale, with optional alpha".into()),
    };
    let depth = match info.bit_depth {
        png::BitDepth::Eight => 8,
        png::BitDepth::Sixteen => 16,
        _ => return Err("high-depth PNG requires 8 or 16 bits per sample".into()),
    };
    let mut reader = decoder.read_info().map_err(png_error)?;
    let color = png_color(reader.info(), declared_icc)?;
    let print_density = reader
        .info()
        .pixel_dims
        .and_then(crate::PrintDensity::from_png);
    let mut buffer = vec![0; count * channels * (depth / 8) as usize];
    let decoded = reader.next_frame(&mut buffer).map_err(png_error)?;
    if decoded.buffer_size() != buffer.len() {
        return Err("unexpected decoded PNG sample layout".into());
    }
    reader.finish().map_err(png_error)?;
    let stride = channels * (depth / 8) as usize;
    let pixels = buffer
        .chunks_exact(stride)
        .map(|raw| {
            let get = |component: usize| {
                if depth == 8 {
                    f32::from(raw[component]) / 255.0
                } else {
                    f32::from(u16::from_be_bytes([
                        raw[component * 2],
                        raw[component * 2 + 1],
                    ])) / 65_535.0
                }
            };
            let rgb = if channels <= 2 {
                [get(0); 3]
            } else {
                [get(0), get(1), get(2)]
            };
            let [r, g, b] = color.decode_rgb(rgb);
            let a = if channels == 2 || channels == 4 {
                get(channels - 1)
            } else {
                1.0
            };
            [r, g, b, a]
        })
        .collect();
    Ok(Original {
        width,
        height,
        format: DepthFormat::Png,
        print_density,
        depth,
        color,
        pixels,
    })
}

fn check_png_chunks(bytes: &[u8]) -> Result<bool, String> {
    let mut offset = 8;
    let mut seen = std::collections::HashSet::new();
    let mut image_data = false;
    for _ in 0..8192 {
        let header = bytes.get(offset..offset + 8).ok_or("truncated PNG chunk")?;
        let len = u32::from_be_bytes(header[..4].try_into().expect("PNG length")) as usize;
        let kind: &[u8; 4] = header[4..].try_into().expect("PNG chunk name");
        offset = offset
            .checked_add(12)
            .and_then(|v| v.checked_add(len))
            .filter(|end| *end <= bytes.len())
            .ok_or("invalid PNG chunk length")?;
        match kind {
            b"IEND" if offset==bytes.len() && len==0=>return Ok(seen.contains(b"iCCP")),
            b"IEND"=>return Err("invalid PNG image terminator".into()),
            b"acTL"|b"fcTL"|b"fdAT"=>return Err("high-depth Photo imports one still PNG image".into()),
            b"cICP"|b"mDCV"|b"cLLI"=>return Err("HDR PNG transfer and mastering metadata are outside the sRGB scope".into()),
            b"tRNS"=>return Err("high-depth Photo requires explicit alpha samples rather than a PNG transparency key".into()),
            b"iCCP" if len>MAX_ICC_BYTES=>return Err("PNG ICC chunk exceeds the supported profile budget".into()),
            b"IDAT" => image_data = true,
            b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" => {
                if image_data || !seen.insert(*kind) {
                    return Err("PNG color metadata must appear once before image data".into());
                }
            }
            _=>(),
        }
    }
    Err("PNG contains too many chunks".into())
}

fn png_color(info: &png::Info<'_>, declared_icc: bool) -> Result<SourceColor, String> {
    if declared_icc && info.icc_profile.is_none() {
        return Err("PNG ICC profile is invalid or unsupported".into());
    }
    if info.srgb.is_some() && info.icc_profile.is_some() {
        return Err("PNG declares both sRGB and an ICC profile".into());
    }
    if let Some(chroma) = info.chrm_chunk {
        let values = [chroma.white, chroma.red, chroma.green, chroma.blue]
            .into_iter()
            .flat_map(|(x, y)| [x.into_value(), y.into_value()]);
        if values
            .zip(CHROMATICITIES)
            .any(|(a, b)| (a - b).abs() > 0.0005)
        {
            return Err("PNG chromaticities are outside sRGB primaries and D65 white".into());
        }
    }
    let gamma = info.gama_chunk.map(|value| value.into_value());
    if let Some(profile) = &info.icc_profile {
        let transfer = profile::parse(profile)?;
        let expected = if transfer == Transfer::Srgb {
            0.45455
        } else {
            1.0
        };
        if gamma.is_some_and(|value| (value - expected).abs() > 0.002) {
            return Err("PNG ICC and gamma declarations disagree".into());
        }
        return Ok(SourceColor {
            transfer,
            profile: Profile::Icc,
        });
    }
    if info.srgb.is_some() {
        if gamma.is_some_and(|gamma| (gamma - 0.45455).abs() > 0.002) {
            return Err("PNG sRGB and gamma declarations disagree".into());
        }
        return Ok(SourceColor {
            transfer: Transfer::Srgb,
            profile: Profile::PngSrgb,
        });
    }
    let transfer = match gamma {
        Some(gamma) if (gamma - 1.0).abs() <= 0.0001 => Transfer::LinearSrgb,
        Some(gamma) if (gamma - 0.45455).abs() <= 0.002 => Transfer::Srgb,
        None => Transfer::Srgb,
        _ => return Err("PNG gamma is outside standard sRGB and linear sRGB".into()),
    };
    Ok(SourceColor {
        transfer,
        profile: if gamma.is_some() || info.source_chromaticities.is_some() {
            Profile::Chromaticities
        } else {
            Profile::Assumed
        },
    })
}

fn png_error(error: png::DecodingError) -> String {
    format!("invalid high-depth PNG: {error}")
}

fn write_png(
    width: u32,
    height: u32,
    pixels: &[Pixel],
    depth: u8,
    print_density: Option<crate::PrintDensity>,
) -> Result<Vec<u8>, String> {
    let opaque = pixels.iter().all(|pixel| pixel[3] == 1.0);
    let channels = if opaque { 3 } else { 4 };
    let mut raw = Vec::with_capacity(pixels.len() * channels * (depth / 8) as usize);
    for &pixel in pixels {
        let [r, g, b, a] = display_values(pixel);
        for value in [r, g, b, a].into_iter().take(channels) {
            if depth == 8 {
                raw.push(as_u8(value));
            } else {
                raw.extend(as_u16(value).to_be_bytes());
            }
        }
    }
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, width, height);
        encoder.set_color(if opaque {
            png::ColorType::Rgb
        } else {
            png::ColorType::Rgba
        });
        encoder.set_depth(if depth == 8 {
            png::BitDepth::Eight
        } else {
            png::BitDepth::Sixteen
        });
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.set_pixel_dims(print_density.map(|density| density.png(1.0)).transpose()?);
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&raw)
            .map_err(|error| error.to_string())?;
        writer.finish().map_err(|error| error.to_string())?;
    }
    Ok(output)
}

fn read_jpeg(bytes: &[u8]) -> Result<Original, String> {
    let (image, icc) = super::super::jpeg::depth_jpeg(bytes, |width, height| {
        dimensions(width, height).map(|_| ())
    })?;
    let color = if let Some(icc) = icc {
        SourceColor {
            transfer: profile::parse(&icc)?,
            profile: Profile::Icc,
        }
    } else {
        SourceColor {
            transfer: Transfer::Srgb,
            profile: Profile::Assumed,
        }
    };
    let (width, height, rgba) = super::super::decode_rgba(&image.png, true)?;
    let pixels = rgba
        .chunks_exact(4)
        .map(|pixel| {
            let [r, g, b] = color
                .decode_rgb([pixel[0], pixel[1], pixel[2]].map(|value| f32::from(value) / 255.0));
            [r, g, b, 1.0]
        })
        .collect();
    Ok(Original {
        width,
        height,
        format: DepthFormat::Jpeg,
        print_density: None,
        depth: 8,
        color,
        pixels,
    })
}

fn write_jpeg(width: u32, height: u32, pixels: &[Pixel], quality: u8) -> Result<Vec<u8>, String> {
    let rgba = pixels
        .iter()
        .flat_map(|&pixel| display_values(matte_white(pixel)).map(as_u8))
        .collect();
    let jpeg = crate::jpeg_render::encode_jpeg(
        width,
        height,
        rgba,
        quality,
        PHOTO_DEPTH_MAX_BYTES as u64,
    )?;
    let profile = profile::canonical(Transfer::Srgb);
    let mut tagged = Vec::with_capacity(jpeg.len() + profile.len() + 18);
    tagged.extend(&jpeg[..2]);
    tagged.extend([0xff, 0xe2]);
    tagged.extend((profile.len() as u16 + 16).to_be_bytes());
    tagged.extend(b"ICC_PROFILE\0\x01\x01");
    tagged.extend(profile);
    tagged.extend(&jpeg[2..]);
    Ok(tagged)
}

fn display_values([r, g, b, a]: Pixel) -> Pixel {
    [
        linear_to_srgb(r.min(1.0)),
        linear_to_srgb(g.min(1.0)),
        linear_to_srgb(b.min(1.0)),
        a,
    ]
}

fn matte_white([r, g, b, a]: Pixel) -> Pixel {
    let white = 1.0 - a;
    [r * a + white, g * a + white, b * a + white, 1.0]
}

fn as_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn as_u16(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * 65535.0).round() as u16
}
