use std::io::Write;

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    Document, SLIDE_IMAGE_MAX_SCALE, SlideImageFormat,
    artwork::{HEIGHT, WIDTH},
    render::render_image,
};
use crate::bounded_output::LimitedOutput;

pub const SLIDE_IMAGES_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const SLIDE_IMAGES_MAX_PIXELS: u64 = 128_000_000;

/// Selects slides and an image format for an ordered ZIP export.
#[derive(Clone, Copy, Debug)]
pub struct SlideImagesOptions<'a> {
    pub slides: Option<&'a str>,
    pub include_hidden: bool,
    pub format: SlideImageFormat,
    pub scale: u32,
}

impl Default for SlideImagesOptions<'_> {
    fn default() -> Self {
        Self {
            slides: None,
            include_hidden: false,
            format: SlideImageFormat::Png,
            scale: 1,
        }
    }
}

impl Document {
    /// Exports the selected slides as images in a flat ZIP, using original slide numbers.
    pub fn export_slides_images(&self, options: SlideImagesOptions<'_>) -> Result<Vec<u8>, String> {
        self.export_slides_images_cancellable(options, || false)
    }

    /// Exports slide images and allows cancellation between slides.
    pub fn export_slides_images_cancellable(
        &self,
        options: SlideImagesOptions<'_>,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if !(1..=SLIDE_IMAGE_MAX_SCALE).contains(&options.scale) {
            return Err(format!(
                "slide image scale must be from 1 to {SLIDE_IMAGE_MAX_SCALE}"
            ));
        }
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let indices = deck.selected_slide_indices(options.slides, options.include_hidden)?;
        let pixels = u64::from(WIDTH * options.scale) * u64::from(HEIGHT * options.scale);
        if pixels * indices.len() as u64 > SLIDE_IMAGES_MAX_PIXELS {
            return Err(format!(
                "slide image export exceeds {SLIDE_IMAGES_MAX_PIXELS} total rendered pixels"
            ));
        }
        let extension = match options.format {
            SlideImageFormat::Png | SlideImageFormat::TransparentPng => "png",
            SlideImageFormat::Jpeg => "jpg",
        };
        let entry = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        let output = LimitedOutput::new(SLIDE_IMAGES_MAX_BYTES as u64, "slide image ZIP");
        let mut zip = ZipWriter::new_stream(output);
        for index in indices {
            if is_cancelled() {
                return Err("slide image export cancelled".into());
            }
            let number = index + 1;
            let bytes = render_image(
                &deck.slides[index],
                deck.theme,
                options.scale,
                options.format,
            )
            .map_err(|err| format!("slide {number}: {err}"))?;
            if is_cancelled() {
                return Err("slide image export cancelled".into());
            }
            zip.start_file(format!("slide-{number:02}.{extension}"), entry)
                .map_err(|err| format!("cannot write slide image ZIP: {err}"))?;
            zip.write_all(&bytes)
                .map_err(|err| format!("cannot write slide image ZIP: {err}"))?;
        }
        Ok(zip
            .finish()
            .map_err(|err| format!("cannot finish slide image ZIP: {err}"))?
            .into_inner()
            .bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::*;
    use serde_json::json;

    #[test]
    fn archives_selected_images_in_order_with_original_numbers_and_exact_pixels() {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"private","title":"Harbor","notes":"\u{10ffff}"}),
            json!({"op":"add_slide","id":"hidden","hidden":true,"title":"Secret"}),
            json!({"op":"add_slide","id":"blank","layout":"blank"}),
        ])
        .unwrap();
        let before = doc.inspect();
        let options = SlideImagesOptions {
            slides: Some("3,2,1,3"),
            format: SlideImageFormat::TransparentPng,
            ..Default::default()
        };
        let bytes = doc.export_slides_images(options).unwrap();
        assert_eq!(bytes, doc.export_slides_images(options).unwrap());
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(zip.len(), 2);
        for (index, (filename, id)) in [("slide-03.png", "blank"), ("slide-01.png", "private")]
            .into_iter()
            .enumerate()
        {
            let mut entry = zip.by_index(index).unwrap();
            assert_eq!(entry.name().unwrap(), filename);
            assert_eq!(entry.compression(), CompressionMethod::Stored);
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, doc.render_slide(id, 1, options.format).unwrap());
        }
        let options = SlideImagesOptions {
            slides: Some("2"),
            format: SlideImageFormat::Jpeg,
            include_hidden: true,
            ..Default::default()
        };
        let bytes = doc.export_slides_images(options).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut entry = zip.by_name("slide-02.jpg").unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        assert_eq!(
            bytes,
            doc.render_slide("hidden", 1, options.format).unwrap()
        );
        assert_eq!(before, doc.inspect());
    }

    #[test]
    fn rejects_empty_bad_excessive_and_cancelled_requests() {
        let mut doc = Document::new_docs().unwrap();
        assert!(
            doc.export_slides_images(SlideImagesOptions::default())
                .is_err()
        );
        let edits: Vec<_> = (1..=16)
            .map(|n| json!({"op":"add_slide","id":format!("slide-{n}"),"title":"\u{10ffff}"}))
            .collect();
        doc.edit(&edits).unwrap();
        assert!(
            doc.export_slides_images(SlideImagesOptions {
                scale: 4,
                ..Default::default()
            })
            .unwrap_err()
            .contains("total rendered pixels")
        );
        assert!(
            doc.export_slides_images(SlideImagesOptions {
                scale: 0,
                ..Default::default()
            })
            .unwrap_err()
            .contains("scale")
        );
        assert!(
            doc.export_slides_images(SlideImagesOptions {
                slides: Some("17"),
                ..Default::default()
            })
            .unwrap_err()
            .contains("outside")
        );
        assert!(
            doc.export_slides_images_cancellable(SlideImagesOptions::default(), || true)
                .unwrap_err()
                .contains("cancelled")
        );
    }
}
