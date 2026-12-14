use crate::{MAX_FILE_BYTES, bounded_output::LimitedOutput, raster::MaskDeposit};

pub(super) fn unpack(pixel: &[u8]) -> (u16, u16) {
    (
        u16::from_be_bytes([pixel[0], pixel[1]]),
        u16::from_be_bytes([pixel[2], pixel[3]]),
    )
}

pub(super) fn pack(pixel: &mut [u8], value: u16, coverage: u16) {
    pixel[..2].copy_from_slice(&value.to_be_bytes());
    pixel[2..].copy_from_slice(&coverage.to_be_bytes());
}

pub(super) fn sample(value: f64) -> u16 {
    (value.clamp(0.0, 1.0) * 65535.0).round() as u16
}

pub(super) fn apply_deposit(pixels: &mut [u8], deposit: &MaskDeposit) -> bool {
    let mut changed = false;
    for (pixel, &strength) in pixels.chunks_exact_mut(4).zip(&deposit.coverage) {
        let alpha = f64::from(strength) * deposit.opacity;
        if alpha == 0.0 {
            continue;
        }
        let (old_value, old_coverage) = unpack(pixel);
        let prior = f64::from(old_coverage) / 65535.0 * (1.0 - alpha);
        let (value, coverage) = if deposit.erase {
            (old_value, sample(prior))
        } else {
            let next = prior + alpha;
            let value = (f64::from(old_value) / 65535.0 * prior + deposit.value * alpha) / next;
            (sample(value), sample(next))
        };
        let value = if coverage == 0 { 0 } else { value };
        if (value, coverage) != (old_value, old_coverage) {
            pack(pixel, value, coverage);
            changed = true;
        }
    }
    changed
}

pub(super) fn grayscale_png(width: u32, height: u32, samples: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = LimitedOutput::new(MAX_FILE_BYTES, "texture scalar PNG");
    {
        let mut encoder = png::Encoder::new(&mut output, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().map_err(png_error)?;
        writer.write_image_data(samples).map_err(png_error)?;
        writer.finish().map_err(png_error)?;
    }
    Ok(output.bytes)
}

fn png_error(error: png::EncodingError) -> String {
    format!("cannot encode texture scalar PNG: {error}")
}
