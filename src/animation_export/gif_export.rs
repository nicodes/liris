use std::borrow::Cow;

use gif::{DisposalMethod, Encoder, EncodingError, Frame, Repeat};

use super::{
    AnimationExport, AnimationOptions, AnimationPlan, Document, LimitedOutput, MAX_FILE_BYTES,
};

mod palette;
pub(crate) use palette::indexed as indexed_gif_palette;

/// Maximum encoded GIF byte size.
pub const GIF_MAX_BYTES: u64 = MAX_FILE_BYTES;
/// Maximum encoded GIF playback rate in frames per second.
pub const GIF_MAX_FPS: f64 = 50.0;
/// Largest finite number of complete GIF plays.
pub const GIF_MAX_LOOPS: u32 = u16::MAX as u32 + 1;

impl Document {
    /// Renders the requested timeline range as GIF. Zero plays loops indefinitely.
    pub fn render_gif(&self, options: AnimationOptions<'_>, loops: u32) -> Result<Vec<u8>, String> {
        self.gif_export(options, loops).map(|(bytes, _)| bytes)
    }

    /// Renders a GIF while polling for cancellation before render, quantization and encode.
    pub fn render_gif_cancellable(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.encode_gif(options, loops, is_cancelled)
            .map(|(bytes, _)| bytes)
    }

    pub(crate) fn gif_export(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        self.encode_gif(options, loops, || false)
    }

    fn encode_gif(
        &self,
        options: AnimationOptions<'_>,
        loops: u32,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        let repeats = match loops {
            0 => Some(Repeat::Infinite),
            1 => None,
            2..=GIF_MAX_LOOPS => Some(Repeat::Finite((loops - 1) as u16)),
            _ => {
                return Err(format!(
                    "GIF loop count must be between 0 and {GIF_MAX_LOOPS}"
                ));
            }
        };
        let mut plan = AnimationPlan::new(self, options)?;
        let mut summary = plan.summary;
        summary.fps = summary.fps.min(GIF_MAX_FPS);
        let width = u16::try_from(summary.width).map_err(|_| "GIF width exceeds 65535 pixels")?;
        let height =
            u16::try_from(summary.height).map_err(|_| "GIF height exceeds 65535 pixels")?;
        let transparent = options.background.is_none();
        let mut writer = LimitedOutput::new(GIF_MAX_BYTES, "GIF");
        // The screen background and the frame transparency index both use slot zero.
        let mut encoder =
            Encoder::new(&mut writer, width, height, &[0, 0, 0]).map_err(encode_error)?;
        if let Some(repeats) = repeats {
            encoder.set_repeat(repeats).map_err(encode_error)?;
        }
        let mut previous_boundary = 0;
        let mut check_cancelled = || {
            if is_cancelled() {
                Err("GIF export cancelled".to_owned())
            } else {
                Ok(())
            }
        };
        for frame in summary.from..=summary.to {
            check_cancelled()?;
            let rgba = plan.frame_pixels(self, frame)?;
            check_cancelled()?;
            let (palette, indices) = indexed_gif_palette(&rgba, transparent);
            check_cancelled()?;
            let boundary = gif_boundary(frame - summary.from + 1, summary.fps);
            let delay = (boundary - previous_boundary) as u16;
            previous_boundary = boundary;
            encoder
                .write_frame(&Frame {
                    width,
                    height,
                    delay,
                    dispose: DisposalMethod::Background,
                    transparent: transparent.then_some(0),
                    palette: Some(palette),
                    buffer: Cow::Owned(indices),
                    ..Frame::default()
                })
                .map_err(encode_error)?;
        }
        encoder.into_inner().map_err(encode_error)?;
        summary.bytes = writer.bytes.len() as u64;
        Ok((writer.bytes, summary))
    }
}

pub(super) fn gif_boundary(step: u32, fps: f64) -> u32 {
    (f64::from(step) * 100.0 / fps.min(GIF_MAX_FPS)).round() as u32
}

fn encode_error(error: EncodingError) -> String {
    format!("cannot encode GIF: {error}")
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use gif::{ColorOutput, DecodeOptions};
    use serde_json::json;

    use super::*;

    fn scene(fps: f64) -> Document {
        let mut doc = Document::new(16, 8).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"badge","x":0,"y":1,"width":2,"height":2,"fill":"#ff6535"}),
            json!({"op":"set_timeline","fps":fps,"frames":8}),
            json!({"op":"set_key","id":"badge","frame":2,"x":0}),
            json!({"op":"set_key","id":"badge","frame":7,"x":10}),
        ]).unwrap();
        doc
    }

    #[test]
    fn full_frames_use_range_relative_boundary_rounding_and_transparent_disposal() {
        let doc = scene(12.0);
        let options = AnimationOptions {
            from: Some(2),
            to: Some(7),
            ..Default::default()
        };
        let (data, summary) = doc.gif_export(options, 0).unwrap();
        assert_eq!((summary.width, summary.height, summary.frames), (16, 8, 6));
        assert_eq!(data.len() as u64, summary.bytes);
        assert_eq!(&data[..6], b"GIF89a");
        assert_eq!(data, doc.render_gif(options, 0).unwrap());
        let mut settings = DecodeOptions::new();
        settings.set_color_output(ColorOutput::RGBA);
        let mut reader = settings.read_info(Cursor::new(&data)).unwrap();
        assert_eq!(reader.bg_color(), Some(0));
        for (index, delay) in [8, 9, 8, 8, 9, 8].into_iter().enumerate() {
            let frame = reader.read_next_frame().unwrap().unwrap();
            assert_eq!(
                (frame.left, frame.top, frame.width, frame.height),
                (0, 0, 16, 8)
            );
            assert_eq!(frame.delay, delay);
            assert_eq!(frame.dispose, DisposalMethod::Background);
            assert_eq!(frame.transparent, Some(0));
            let visible: Vec<_> = frame
                .buffer
                .chunks_exact(4)
                .enumerate()
                .filter_map(|(pixel, rgba)| (rgba[3] != 0).then_some((pixel, rgba)))
                .collect();
            let x = index * 2;
            assert_eq!(
                visible.iter().map(|(pixel, _)| *pixel).collect::<Vec<_>>(),
                [16 + x, 17 + x, 32 + x, 33 + x]
            );
            assert!(visible.iter().all(|(_, rgba)| *rgba == [255, 101, 53, 255]));
        }
        assert!(reader.read_next_frame().unwrap().is_none());
        assert_eq!(reader.repeat(), Repeat::Infinite);
    }

    #[test]
    fn loops_and_solid_background_have_standard_encoding() {
        let doc = scene(29.97);
        let options = AnimationOptions {
            background: Some("#eeee00"),
            to: Some(0),
            ..Default::default()
        };
        for (loops, encoded_repeat) in [(1, None), (2, Some(1)), (65536, Some(65535))] {
            let data = doc.render_gif(options, loops).unwrap();
            let extension = data.windows(11).position(|bytes| bytes == b"NETSCAPE2.0");
            assert_eq!(
                extension.map(|index| u16::from_le_bytes([data[index + 13], data[index + 14]])),
                encoded_repeat
            );
            let mut settings = DecodeOptions::new();
            settings.set_color_output(ColorOutput::RGBA);
            let mut reader = settings.read_info(Cursor::new(data)).unwrap();
            let frame = reader.read_next_frame().unwrap().unwrap();
            assert_eq!(frame.transparent, None);
            assert_eq!(frame.delay, 3);
            assert_eq!(&frame.buffer[..4], &[238, 238, 0, 255]);
        }
        assert!(
            doc.render_gif(options, 65537)
                .unwrap_err()
                .contains("65536")
        );
        let (bytes, summary) = scene(240.0)
            .gif_export(AnimationOptions::default(), 1)
            .unwrap();
        assert_eq!(summary.fps, 50.0);
        let mut reader = DecodeOptions::new().read_info(Cursor::new(bytes)).unwrap();
        for _ in 0..8 {
            assert_eq!(reader.read_next_frame().unwrap().unwrap().delay, 2);
        }
        assert!(reader.read_next_frame().unwrap().is_none());
    }

    #[test]
    fn respects_shared_animation_limits_and_cancellation_between_frames() {
        let doc = scene(100.0);
        let mut polls = 0;
        let error = doc
            .render_gif_cancellable(AnimationOptions::default(), 1, || {
                polls += 1;
                polls == 4
            })
            .unwrap_err();
        assert_eq!(error, "GIF export cancelled");
        assert_eq!(polls, 4);
        assert!(
            doc.render_gif(
                AnimationOptions {
                    from: Some(8),
                    ..Default::default()
                },
                1
            )
            .is_err()
        );

        let mut large = Document::new(1600, 1600).unwrap();
        large
            .edit(&[json!({"op":"set_timeline","fps":12,"frames":100})])
            .unwrap();
        assert!(
            large
                .render_gif(AnimationOptions::default(), 1)
                .unwrap_err()
                .contains("The limit is 93 frames at this size")
        );
    }
}
