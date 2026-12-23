//! One picture with labelled frames of the timeline, to judge motion at a glance.
use serde::Serialize;

use super::{
    AnimationOptions, AnimationPlan,
    draw::{Scene, draw_frames, spread},
};
use crate::{
    Document, JPEG_MAX_BYTES,
    jpeg_render::encode_jpeg,
    png_render::{PNG_MAX_PIXELS, PNG_MIN_SCALE, encode_png},
};

/// Maximum number of frames in one contact sheet.
pub const CONTACT_SHEET_MAX_FRAMES: u32 = 64;
const DEFAULT_FRAMES: u32 = 12;
/// Width of a sheet without an explicit scale. Vision models scale larger
/// pictures down, so more pixels show no more.
const WIDTH: u32 = 1536;
const GAP: u32 = 8;
const LABEL: u32 = 22;
const DOT: u32 = 2;
const PAPER: [u8; 4] = [24, 24, 27, 255];
const INK: [u8; 4] = [255, 255, 255, 255];
const MUTED: [u8; 4] = [161, 161, 170, 255];

/// Frames and layout of a contact sheet.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContactSheetOptions<'a> {
    /// Board, background, range and jobs. The scale in it has no effect.
    pub animation: AnimationOptions<'a>,
    /// Scale of each frame. By default the sheet is at most 1536 pixels wide.
    pub scale: Option<f64>,
    /// Number of frames, spread evenly over the range. The default is 12.
    pub count: Option<u32>,
    pub columns: Option<u32>,
    pub captions: Option<&'a str>,
    /// JPEG quality. PNG if `None`.
    pub quality: Option<u8>,
}

/// One frame of a contact sheet.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ContactSheetFrame {
    pub frame: u32,
    pub seconds: f64,
}

/// Layout of a finished contact sheet. The frames go from left to right, then down.
#[derive(Clone, Debug, Serialize)]
pub struct ContactSheet {
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
    pub scale: f64,
    pub frames: Vec<ContactSheetFrame>,
    pub bytes: u64,
}

impl Document {
    /// Draws evenly spread frames of the timeline into one labelled picture.
    pub fn render_contact_sheet(
        &self,
        options: ContactSheetOptions<'_>,
    ) -> Result<(Vec<u8>, ContactSheet), String> {
        let native = AnimationPlan::for_movie(
            self,
            AnimationOptions {
                scale: 1.0,
                ..options.animation
            },
        )?
        .summary;
        let count = options.count.unwrap_or(DEFAULT_FRAMES.min(native.frames));
        let most = CONTACT_SHEET_MAX_FRAMES.min(native.frames);
        if !(1..=most).contains(&count) {
            return Err(format!(
                "The contact sheet count must be from 1 to {most} for this range"
            ));
        }
        let (cell_width, cell_height) = (f64::from(native.width), f64::from(native.height));
        let columns = options.columns.unwrap_or_else(|| {
            let square = (f64::from(count) * cell_height / cell_width).sqrt();
            (square.ceil() as u32).clamp(1, count)
        });
        if !(1..=count).contains(&columns) {
            return Err(format!(
                "The contact sheet columns must be from 1 to the frame count of {count}"
            ));
        }
        let rows = count.div_ceil(columns);
        let scale = options.scale.unwrap_or_else(|| {
            let room = f64::from(WIDTH.saturating_sub(GAP * (columns + 1)).max(1));
            (room / f64::from(columns) / cell_width).clamp(PNG_MIN_SCALE, 1.0)
        });
        let animation = AnimationOptions {
            scale,
            background: Some(options.animation.background.unwrap_or("#000000")),
            ..options.animation
        };
        let cell = AnimationPlan::for_movie(self, animation)?.summary;
        let width = u64::from(columns) * u64::from(cell.width + GAP) + u64::from(GAP);
        let height = u64::from(rows) * u64::from(cell.height + LABEL + GAP) + u64::from(GAP);
        if width * height > PNG_MAX_PIXELS {
            return Err(format!(
                "A contact sheet of {width}x{height} is too large. Use a smaller scale or count"
            ));
        }
        let (width, height) = (width as u32, height as u32);
        let mut sheet = PAPER.repeat((width * height) as usize);
        let frames = spread(cell.from, cell.to, count);
        let mut listed = Vec::with_capacity(frames.len());
        draw_frames(
            Scene {
                document: self,
                options: animation,
                plan: AnimationPlan::for_movie,
                captions: options.captions,
            },
            &frames,
            &Ok,
            &|| Ok(()),
            &mut |frame, pixels| {
                let index = listed.len() as u32;
                let left = GAP + index % columns * (cell.width + GAP);
                let top = GAP + index / columns * (cell.height + LABEL + GAP);
                for (row, line) in pixels.chunks_exact(cell.width as usize * 4).enumerate() {
                    let start = ((top as usize + row) * width as usize + left as usize) * 4;
                    sheet[start..start + line.len()].copy_from_slice(line);
                }
                let seconds = f64::from(frame.number) / cell.fps;
                let mut pen = Pen {
                    sheet: &mut sheet,
                    width,
                    right: left + cell.width,
                    x: left,
                    y: top + cell.height + 5,
                };
                pen.write(&frame.number.to_string(), INK);
                pen.write(&format!("  {seconds:.2}s"), MUTED);
                listed.push(ContactSheetFrame {
                    frame: frame.number,
                    seconds: (seconds * 1000.0).round() / 1000.0,
                });
                Ok(())
            },
        )?;
        let data = match options.quality {
            Some(quality) => encode_jpeg(width, height, sheet, quality, JPEG_MAX_BYTES),
            None => encode_png(width, height, sheet),
        }?;
        let report = ContactSheet {
            width,
            height,
            columns,
            rows,
            scale: (scale * 10_000.0).round() / 10_000.0,
            frames: listed,
            bytes: data.len() as u64,
        };
        Ok((data, report))
    }
}

/// Writes labels with a small built-in dot font. It needs no font file.
struct Pen<'a> {
    sheet: &'a mut [u8],
    width: u32,
    right: u32,
    x: u32,
    y: u32,
}

impl Pen<'_> {
    fn write(&mut self, text: &str, color: [u8; 4]) {
        for character in text.chars() {
            let rows = glyph(character);
            for (row, bits) in (0..).zip(rows) {
                for column in 0..5 {
                    if bits & (16 >> column) != 0 {
                        self.dot(self.x + column * DOT, self.y + row * DOT, color);
                    }
                }
            }
            self.x += 6 * DOT;
        }
    }

    fn dot(&mut self, x: u32, y: u32, color: [u8; 4]) {
        for (x, y) in (0..DOT).flat_map(|row| (0..DOT).map(move |column| (x + column, y + row))) {
            if x < self.right {
                let start = ((y * self.width + x) * 4) as usize;
                self.sheet[start..start + 4].copy_from_slice(&color);
            }
        }
    }
}

/// Seven rows of five dots. The highest of the five bits is on the left.
fn glyph(character: char) -> [u8; 7] {
    match character {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        's' => [0, 0, 15, 16, 14, 1, 30],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_sheet_has_labelled_frames_from_the_first_to_the_last() {
        let mut document = Document::new(1920, 1080).unwrap();
        document
            .edit(&[
                json!({"op":"create","id":"bar","kind":"rectangle","x":0,"y":0,"width":100,"height":1080,"fill":"#ff0000"}),
                json!({"op":"set_timeline","fps":60,"frames":120}),
                json!({"op":"set_key","id":"bar","frame":0,"x":0}),
                json!({"op":"set_key","id":"bar","frame":119,"x":1820}),
            ])
            .unwrap();
        let (png, sheet) = document
            .render_contact_sheet(ContactSheetOptions::default())
            .unwrap();
        assert_eq!((sheet.columns, sheet.rows), (3, 4));
        assert!(sheet.width <= WIDTH && sheet.width > WIDTH - 8);
        assert_eq!(sheet.frames.len(), 12);
        assert_eq!((sheet.frames[0].frame, sheet.frames[11].frame), (0, 119));
        assert_eq!(sheet.frames[11].seconds, 1.983);
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        let at = |x: u32, y: u32| {
            let start = ((y * sheet.width + x) * 4) as usize;
            <[u8; 4]>::try_from(&pixels[start..start + 4]).unwrap()
        };
        let red = [255, 0, 0, 255];
        assert_eq!(at(2, 2), PAPER);
        assert_eq!(at(GAP + 4, GAP + 20), red);
        assert_eq!(at(GAP + 200, GAP + 20), [0, 0, 0, 255]);
        assert_eq!(
            at(sheet.width - GAP - 4, sheet.height - GAP - LABEL - 20),
            red
        );
        let cell = (1080.0 * sheet.scale).round() as u32;
        let label = (0..LABEL)
            .flat_map(|row| (0..40).map(move |column| (GAP + column, GAP + cell + row)))
            .filter(|&(x, y)| at(x, y) == INK)
            .count();
        assert!(label > 40, "{label} label pixels");

        let small = document
            .render_contact_sheet(ContactSheetOptions {
                count: Some(5),
                columns: Some(5),
                scale: Some(0.1),
                quality: Some(80),
                ..Default::default()
            })
            .unwrap();
        assert_eq!((small.1.width, small.1.rows), (5 * 200 + 8, 1));
        assert_eq!(&small.0[..2], [0xff, 0xd8]);
        for (count, columns) in [(0, None), (65, None), (4, Some(5)), (4, Some(0))] {
            assert!(
                document
                    .render_contact_sheet(ContactSheetOptions {
                        count: Some(count),
                        columns,
                        ..Default::default()
                    })
                    .is_err()
            );
        }
    }
}
