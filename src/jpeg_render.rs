use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};

use crate::{Document, MAX_FILE_BYTES, bounded_output::LimitedOutput, png_render::PngPlan};

/// Default quality for JPEG artboard export.
pub const JPEG_DEFAULT_QUALITY: u8 = 90;
/// Maximum compressed size of a JPEG artboard export.
pub const JPEG_MAX_BYTES: u64 = MAX_FILE_BYTES;

impl Document {
    /// Renders the named artboard, or the first artboard, as an opaque JPEG.
    ///
    /// Scale is a number from 0.1 through 8. The background defaults to white.
    /// An optional `#RRGGBB` background is composited before encoding.
    pub fn render_jpeg(
        &self,
        board: Option<&str>,
        scale: impl Into<f64>,
        background: Option<&str>,
        quality: u8,
    ) -> Result<Vec<u8>, String> {
        if !(1..=100).contains(&quality) {
            return Err("JPEG quality must be an integer from 1 to 100".into());
        }
        let scale = scale.into();
        if let Some(document) = self.publication_projection(board)? {
            return document.render_jpeg(board, scale, background, quality);
        }
        let plan = PngPlan::new(self, board, scale, Some(background.unwrap_or("#ffffff")))?;
        let rgba = plan.render_pixels(self, None)?;
        encode_jpeg(plan.width, plan.height, rgba, quality, JPEG_MAX_BYTES)
    }
}

pub(super) fn encode_jpeg(
    width: u32,
    height: u32,
    mut rgba: Vec<u8>,
    quality: u8,
    limit: u64,
) -> Result<Vec<u8>, String> {
    // The renderer already composited to an opaque background. Compact RGB
    // in the same allocation before encoding and avoid a second pixel surface.
    let count = rgba.len() / 4;
    for index in 0..count {
        rgba.copy_within(index * 4..index * 4 + 3, index * 3);
    }
    rgba.truncate(count * 3);
    let mut output = LimitedOutput::new(limit, "JPEG");
    JpegEncoder::new_with_quality(&mut output, quality)
        .encode(&rgba, width, height, ExtendedColorType::Rgb8)
        .map_err(|error| format!("cannot encode JPEG: {error}"))?;
    Ok(output.bytes)
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::Pixmap;
    use serde_json::json;

    use super::*;

    fn sample() -> Document {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"veil","kind":"rectangle","x":8,"y":8,"width":16,"height":16,"fill":"#e04020","opacity":0.5}),
            json!({"op":"add_board","id":"detail","name":"Detail","x":8,"y":8,"width":24.25,"height":16}),
        ]).unwrap();
        doc
    }

    fn pixels(jpeg: &[u8]) -> Pixmap {
        let doc = Document::from_jpeg(jpeg, "still").unwrap();
        let state = doc.inspect();
        let asset = state["layers"][0]["raster"]["asset"].as_str().unwrap();
        Pixmap::decode_png(doc.asset_png(asset).unwrap()).unwrap()
    }

    #[test]
    fn jpeg_composites_white_or_custom_background_and_reopens() {
        let doc = sample();
        for (background, expected) in [(None, [255, 255, 255]), (Some("#203060"), [32, 48, 96])] {
            let jpeg = doc.render_jpeg(None, 1, background, 100).unwrap();
            assert_eq!(jpeg, doc.render_jpeg(None, 1, background, 100).unwrap());
            assert!(jpeg.starts_with(b"\xff\xd8"));
            assert!(jpeg.ends_with(b"\xff\xd9"));
            assert!(!jpeg.windows(6).any(|window| window == b"Exif\0\0"));
            assert!(!jpeg.windows(12).any(|window| window == b"ICC_PROFILE\0"));
            let pixmap = pixels(&jpeg);
            let corner = pixmap.pixel(0, 0).unwrap();
            let center = pixmap.pixel(16, 16).unwrap();
            for (decoded, expected) in [corner.red(), corner.green(), corner.blue()]
                .into_iter()
                .zip(expected)
            {
                assert!(decoded.abs_diff(expected) <= 2);
            }
            for ((decoded, background), foreground) in [center.red(), center.green(), center.blue()]
                .into_iter()
                .zip(expected)
                .zip([224, 64, 32])
            {
                let mixed = (u16::from(background) + foreground).div_ceil(2) as u8;
                assert!(decoded.abs_diff(mixed) <= 3, "{decoded} vs {mixed}");
            }
            assert_eq!(center.alpha(), 255);
        }
    }

    #[test]
    fn jpeg_uses_shared_artboard_crop_scale_and_input_limits() {
        let doc = sample();
        for quality in [1, JPEG_DEFAULT_QUALITY, 100] {
            let pixmap = pixels(&doc.render_jpeg(Some("detail"), 2, None, quality).unwrap());
            assert_eq!((pixmap.width(), pixmap.height()), (49, 32));
        }
        for quality in [0, 101, 255] {
            assert!(
                doc.render_jpeg(None, 1, None, quality)
                    .unwrap_err()
                    .contains("quality")
            );
        }
        assert!(doc.render_jpeg(Some("missing"), 1, None, 90).is_err());
        assert!(doc.render_jpeg(None, 0, None, 90).is_err());
        assert!(doc.render_jpeg(None, 1, Some("transparent"), 90).is_err());
        assert!(
            Document::new(4000, 3000)
                .unwrap()
                .render_jpeg(None, 1, None, 90)
                .is_err()
        );
    }

    #[test]
    fn refuses_encoder_output_above_the_byte_budget() {
        let error = encode_jpeg(8, 8, vec![255; 8 * 8 * 4], 100, 64).unwrap_err();
        assert!(error.contains("encoded JPEG exceeds 64 bytes"), "{error}");
    }
}
