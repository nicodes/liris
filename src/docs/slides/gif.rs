use std::borrow::Cow;

use gif::{DisposalMethod, Encoder, EncodingError, Frame, Repeat};

use super::{Document, Slide, SlideTheme, artwork::WIDTH, render::SlideRenderPlan};
use crate::{
    ANIMATION_MAX_PIXELS, GIF_MAX_BYTES, animation_export::indexed_gif_palette,
    bounded_output::LimitedOutput,
};

pub const SLIDE_GIF_MIN_WIDTH: u32 = 16;
pub const SLIDE_GIF_MAX_WIDTH: u32 = 3840;
pub const SLIDE_GIF_MIN_SECONDS: f64 = 0.1;
pub const SLIDE_GIF_MAX_SECONDS: f64 = 600.0;

#[derive(Clone, Copy, Debug)]
pub struct SlideGifOptions<'a> {
    pub width: u32,
    pub seconds_per_slide: f64,
    pub once: bool,
    pub slides: Option<&'a str>,
    pub include_hidden: bool,
}

impl Default for SlideGifOptions<'_> {
    fn default() -> Self {
        Self {
            width: WIDTH,
            seconds_per_slide: 5.0,
            once: false,
            slides: None,
            include_hidden: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct SlideGifInfo {
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    pub delay_centiseconds: u16,
}

struct Plan<'a> {
    info: SlideGifInfo,
    theme: SlideTheme,
    slides: Vec<&'a Slide>,
}

impl Document {
    /// Validates slide selection, timing, and dimensions without rasterizing frames.
    pub fn slide_gif_info(&self, options: SlideGifOptions<'_>) -> Result<SlideGifInfo, String> {
        Ok(self.slide_gif_plan(options)?.info)
    }

    fn slide_gif_plan(&self, options: SlideGifOptions<'_>) -> Result<Plan<'_>, String> {
        if !(SLIDE_GIF_MIN_WIDTH..=SLIDE_GIF_MAX_WIDTH).contains(&options.width) {
            return Err(format!(
                "slide GIF width must be between {SLIDE_GIF_MIN_WIDTH} and {SLIDE_GIF_MAX_WIDTH} pixels"
            ));
        }
        if !(SLIDE_GIF_MIN_SECONDS..=SLIDE_GIF_MAX_SECONDS).contains(&options.seconds_per_slide) {
            return Err(format!(
                "seconds per slide must be between {SLIDE_GIF_MIN_SECONDS} and {SLIDE_GIF_MAX_SECONDS}"
            ));
        }
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slides = deck.selected_slides(options.slides, options.include_hidden)?;
        let width = options.width;
        let height = (width * 9 + 8) / 16;
        if u64::from(width) * u64::from(height) * slides.len() as u64 > ANIMATION_MAX_PIXELS {
            return Err(format!(
                "slide GIF exceeds {ANIMATION_MAX_PIXELS} total rendered pixels"
            ));
        }
        let delay = (options.seconds_per_slide * 100.0).round() as u16;
        Ok(Plan {
            info: SlideGifInfo {
                width,
                height,
                frames: slides.len(),
                delay_centiseconds: delay,
            },
            theme: deck.theme,
            slides,
        })
    }

    /// Exports ordered slides as a silent GIF, using one full opaque frame per selected slide.
    pub fn export_slides_gif(&self, options: SlideGifOptions<'_>) -> Result<Vec<u8>, String> {
        let Plan {
            info,
            theme,
            slides,
        } = self.slide_gif_plan(options)?;
        let SlideGifInfo {
            width,
            height,
            delay_centiseconds: delay,
            ..
        } = info;
        let mut output = LimitedOutput::new(GIF_MAX_BYTES, "slide GIF");
        let mut encoder =
            Encoder::new(&mut output, width as u16, height as u16, &[]).map_err(encode_error)?;
        if !options.once {
            encoder.set_repeat(Repeat::Infinite).map_err(encode_error)?;
        }
        for slide in slides {
            let bitmap = SlideRenderPlan::new(slide, theme)
                .and_then(|plan| plan.render_sized(width, height, false))
                .map_err(|error| format!("slide {:?}: {error}", slide.id))?;
            let (palette, indices) = indexed_gif_palette(bitmap.data(), false);
            encoder
                .write_frame(&Frame {
                    width: width as u16,
                    height: height as u16,
                    delay,
                    dispose: DisposalMethod::Keep,
                    palette: Some(palette),
                    buffer: Cow::Owned(indices),
                    ..Frame::default()
                })
                .map_err(encode_error)?;
        }
        encoder.into_inner().map_err(encode_error)?;
        Ok(output.bytes)
    }
}

fn encode_error(error: EncodingError) -> String {
    format!("cannot encode slide GIF: {error}")
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use gif::{ColorOutput, DecodeOptions};
    use serde_json::json;

    use super::*;

    fn deck() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"set_slide_theme","theme":"citrus"}),
            json!({"op":"add_slide","id":"first","layout":"blank","notes":"\u{10ffff}"}),
            json!({"op":"add_slide","id":"hidden","layout":"title-only","hidden":true}),
            json!({"op":"add_slide","id":"third","layout":"section"}),
            json!({"op":"add_slide","id":"last","layout":"blank"}),
        ])
        .unwrap();
        doc
    }

    fn pixels(bytes: &[u8], delay: u16) -> Vec<[u8; 4]> {
        let mut settings = DecodeOptions::new();
        settings.set_color_output(ColorOutput::RGBA);
        let mut gif = settings.read_info(Cursor::new(bytes)).unwrap();
        assert_eq!((gif.width(), gif.height()), (24, 14));
        let mut colors = Vec::new();
        while let Some(frame) = gif.read_next_frame().unwrap() {
            assert_eq!((frame.width, frame.height, frame.delay), (24, 14, delay));
            assert_eq!(frame.transparent, None);
            colors.push(frame.buffer[..4].try_into().unwrap());
        }
        colors
    }

    #[test]
    fn gif_keeps_first_occurrences_filters_hidden_and_uses_centisecond_delays() {
        let doc = deck();
        let options = SlideGifOptions {
            width: 24,
            seconds_per_slide: 1.236,
            slides: Some(" 3, 4-2, 1,3 "),
            ..Default::default()
        };
        assert_eq!(
            doc.slide_gif_info(options).unwrap(),
            SlideGifInfo {
                width: 24,
                height: 14,
                frames: 3,
                delay_centiseconds: 124,
            }
        );
        let bytes = doc.export_slides_gif(options).unwrap();
        assert_eq!(bytes, doc.export_slides_gif(options).unwrap());
        assert!(bytes.windows(11).any(|window| window == b"NETSCAPE2.0"));
        let paper = [241, 245, 169, 255];
        let ink = [31, 48, 34, 255];
        assert_eq!(pixels(&bytes, 124), [ink, paper, paper]);
        let once = doc
            .export_slides_gif(SlideGifOptions {
                once: true,
                include_hidden: true,
                seconds_per_slide: 600.0,
                ..options
            })
            .unwrap();
        assert!(!once.windows(11).any(|window| window == b"NETSCAPE2.0"));
        assert_eq!(pixels(&once, 60_000), [ink, ink, paper, paper]);
    }

    #[test]
    fn slide_selection_rejects_invalid_tokens_and_preserves_range_order() {
        let doc = deck();
        let deck = doc.docs.as_ref().unwrap().deck.as_ref().unwrap();
        let plan = deck.selected_slides(Some("4,3-1,2"), true).unwrap();
        let ids: Vec<_> = plan.iter().map(|slide| slide.id.as_str()).collect();
        assert_eq!(ids, ["last", "first", "hidden", "third"]);
        for invalid in ["", "0", "5", "+1", "1-", "1--2", "1.5", "1,", "1,,2"] {
            assert!(
                deck.selected_slides(Some(invalid), true).is_err(),
                "{invalid}"
            );
        }
        assert!(deck.selected_slides(Some("2"), false).is_err());
    }

    #[test]
    fn gif_preflights_sizes_timing_and_combined_work() {
        let mut doc = deck();
        for options in [
            SlideGifOptions {
                width: 15,
                ..Default::default()
            },
            SlideGifOptions {
                width: 3841,
                ..Default::default()
            },
            SlideGifOptions {
                seconds_per_slide: 0.09,
                ..Default::default()
            },
            SlideGifOptions {
                seconds_per_slide: f64::NAN,
                ..Default::default()
            },
            SlideGifOptions {
                seconds_per_slide: 600.01,
                ..Default::default()
            },
        ] {
            assert!(doc.export_slides_gif(options).is_err());
        }
        let more: Vec<_> = (0..26)
            .map(|i| json!({"op":"add_slide","id":format!("slide-{i}"),"layout":"blank"}))
            .collect();
        doc.edit(&more).unwrap();
        let options = SlideGifOptions {
            width: SLIDE_GIF_MAX_WIDTH,
            ..Default::default()
        };
        assert!(
            doc.export_slides_gif(options)
                .unwrap_err()
                .contains("total rendered pixels")
        );
    }
}
