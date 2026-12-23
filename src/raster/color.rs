//! Brings pictures from the color space that they declare into sRGB.

use moxcms::{
    Chromaticity, CicpColorPrimaries, CicpProfile, ColorPrimaries, ColorProfile, DataColorSpace,
    Layout, MatrixCoefficients, ToneReprCurve, TransferCharacteristics, TransformOptions, XyY,
};
use png::Info;

/// Pixels that one step converts.
const STEP: usize = 4096;
/// Profiles that differ from sRGB by rounding only leave the pixels as they are.
const SAME: u8 = 3;

/// The color space that a PNG declares, or `None` for sRGB.
pub(super) fn png_profile(info: &Info<'_>) -> Result<Option<ColorProfile>, String> {
    if let Some(points) = &info.coding_independent_code_points {
        return video_profile(points.color_primaries, points.transfer_function);
    }
    if let Some(profile) = &info.icc_profile {
        return icc_profile(profile);
    }
    if info.srgb.is_some() {
        return Ok(None);
    }
    let mut profile = ColorProfile::new_srgb();
    let mut declared = false;
    if let Some(chrm) = info.chrm_chunk {
        let point = |(x, y): (png::ScaledFloat, png::ScaledFloat)| Chromaticity {
            x: x.into_value(),
            y: y.into_value(),
        };
        let white = point(chrm.white);
        profile.update_rgb_colorimetry(
            XyY {
                x: f64::from(white.x),
                y: f64::from(white.y),
                yb: 1.0,
            },
            ColorPrimaries {
                red: point(chrm.red),
                green: point(chrm.green),
                blue: point(chrm.blue),
            },
        );
        declared = true;
    }
    // Encoders write 0.45 to 0.52 for sRGB and for video. A screen shows both alike.
    if let Some(gamma) = info
        .gama_chunk
        .map(png::ScaledFloat::into_value)
        .filter(|gamma| (0.1..=10.0).contains(gamma) && !(0.42..=0.56).contains(gamma))
    {
        let curve = Some(ToneReprCurve::Parametric(vec![1.0 / gamma]));
        profile.cicp = None;
        profile.red_trc.clone_from(&curve);
        profile.green_trc.clone_from(&curve);
        profile.blue_trc = curve;
        declared = true;
    }
    let colorants = [
        profile.red_colorant,
        profile.green_colorant,
        profile.blue_colorant,
    ];
    let usable = colorants
        .iter()
        .all(|color| [color.x, color.y, color.z].iter().all(|v| v.is_finite()));
    Ok((declared && usable).then_some(profile))
}

/// The color space of an ICC profile. A gray profile leaves the pixels as they are.
pub(super) fn icc_profile(bytes: &[u8]) -> Result<Option<ColorProfile>, String> {
    let profile = ColorProfile::new_from_slice(bytes).map_err(|error| {
        format!("cannot read the color profile of the picture: {error}. Save the picture as sRGB")
    })?;
    Ok((profile.color_space == DataColorSpace::Rgb).then_some(profile))
}

/// The color space of the code points that video files use.
fn video_profile(primaries: u8, transfer: u8) -> Result<Option<ColorProfile>, String> {
    let transfer_characteristics = match transfer {
        16 | 18 => {
            return Err("the picture has HDR color (PQ or HLG). Convert it to sRGB first, for example with the filters zscale and tonemap of FFmpeg".into());
        }
        8 => TransferCharacteristics::Linear,
        // A screen shows the other transfers of video like sRGB.
        _ => TransferCharacteristics::Srgb,
    };
    let color_primaries = match primaries {
        // Value 2 means that nobody specified them.
        1 | 2 if transfer != 8 => return Ok(None),
        1 | 2 => CicpColorPrimaries::Bt709,
        other => match CicpColorPrimaries::try_from(other) {
            Ok(CicpColorPrimaries::Reserved) | Err(_) => {
                return Err(format!(
                    "the color primaries {other} of the picture are unknown"
                ));
            }
            Ok(primaries) => primaries,
        },
    };
    Ok(Some(ColorProfile::new_from_cicp(CicpProfile {
        color_primaries,
        transfer_characteristics,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    })))
}

/// Converts RGBA pixels to sRGB. Alpha does not change.
pub(super) fn to_srgb(profile: &ColorProfile, rgba: &mut [u8]) -> Result<(), String> {
    let failed = |error| format!("cannot convert the colors of the picture to sRGB: {error}");
    let transform = profile
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            TransformOptions::default(),
        )
        .map_err(failed)?;
    let mut source: Vec<u8> = (0..729_u32)
        .flat_map(|color| {
            let level = |step: u32| (step % 9 * 255 / 8) as u8;
            [level(color), level(color / 9), level(color / 81), 255]
        })
        .collect();
    let mut shown = vec![0; source.len()];
    transform.transform(&source, &mut shown).map_err(failed)?;
    if source
        .iter()
        .zip(&shown)
        .all(|(a, b)| a.abs_diff(*b) <= SAME)
    {
        return Ok(());
    }
    for pixels in rgba.chunks_mut(4 * STEP) {
        source.clear();
        source.extend_from_slice(pixels);
        transform.transform(&source, pixels).map_err(failed)?;
        for (after, before) in pixels.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
            after[3] = before[3];
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converted(profile: Option<ColorProfile>, pixel: [u8; 4]) -> [u8; 4] {
        let mut rgba = pixel;
        if let Some(profile) = profile {
            to_srgb(&profile, &mut rgba).unwrap();
        }
        rgba
    }

    fn near(actual: [u8; 4], expected: [u8; 4]) {
        assert!(
            actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2),
            "{actual:?} is not {expected:?}"
        );
    }

    #[test]
    fn video_pictures_keep_their_pixels_and_other_spaces_become_srgb() {
        let pixel = [200, 100, 50, 128];
        // FFmpeg writes these for BT.709 and for a film without a declared space.
        for (primaries, transfer) in [(1, 1), (1, 13), (2, 2), (1, 2)] {
            let profile = video_profile(primaries, transfer).unwrap();
            assert_eq!(converted(profile, pixel), pixel);
        }
        // Display P3 has a stronger red than sRGB.
        near(
            converted(video_profile(12, 13).unwrap(), pixel),
            [215, 93, 31, 128],
        );
        // Linear light of one half is 188 in sRGB.
        near(
            converted(video_profile(1, 8).unwrap(), [128, 128, 128, 255]),
            [188, 188, 188, 255],
        );
        for transfer in [16, 18] {
            assert!(video_profile(9, transfer).unwrap_err().contains("HDR"));
        }
        assert!(video_profile(77, 13).is_err());
    }

    #[test]
    fn png_gamma_and_primaries_are_read_and_a_damaged_profile_is_refused() {
        let scaled = |value: f32| png::ScaledFloat::new(value);
        let mut info = Info::with_size(1, 1);
        assert!(png_profile(&info).unwrap().is_none());
        let pixel = [200, 100, 50, 255];
        info.gama_chunk = Some(scaled(0.51));
        info.chrm_chunk = Some(png::SourceChromaticities::new(
            (0.3127, 0.329),
            (0.64, 0.33),
            (0.3, 0.6),
            (0.15, 0.06),
        ));
        assert_eq!(converted(png_profile(&info).unwrap(), pixel), pixel);
        info.gama_chunk = Some(scaled(1.0));
        near(
            converted(png_profile(&info).unwrap(), [128, 128, 128, 255]),
            [188, 188, 188, 255],
        );
        assert!(icc_profile(b"not a profile").is_err());
        let srgb = ColorProfile::new_srgb().encode().unwrap();
        assert_eq!(converted(icc_profile(&srgb).unwrap(), pixel), pixel);
    }
}
