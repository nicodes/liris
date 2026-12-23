//! Untrimmed raster sprite sheets with a frame map.

use std::io::Write;

use serde::{Serialize, Serializer, ser::SerializeMap};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{ANIMATION_MAX_FRAMES, AnimationOptions, AnimationPlan, gif_export::gif_boundary};
use crate::{
    Document, MAX_FILE_BYTES, PNG_MAX_DIMENSION, PNG_MAX_PIXELS, bounded_output::LimitedOutput,
};

/// Maximum gap between frames in output pixels.
pub const SPRITE_SHEET_MAX_PADDING: u32 = PNG_MAX_DIMENSION;
/// Maximum encoded sprite ZIP size.
pub const SPRITE_SHEET_MAX_ZIP_BYTES: usize = 34 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default)]
pub struct SpriteSheetOptions<'a> {
    pub animation: AnimationOptions<'a>,
    pub columns: Option<u32>,
    pub padding: u32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct SpriteSheetExport {
    pub width: u32,
    pub height: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub columns: u32,
    pub rows: u32,
    pub padding: u32,
    pub from: u32,
    pub to: u32,
    pub frames: u32,
    pub fps: f64,
    pub png_bytes: u64,
    pub json_bytes: u64,
}

#[derive(Debug)]
pub struct SpriteSheet {
    pub png: Vec<u8>,
    pub json: Vec<u8>,
    pub summary: SpriteSheetExport,
}

impl Document {
    /// Renders a sprite PNG and JSON using the supplied filename stem.
    pub fn render_sprite_sheet(
        &self,
        options: SpriteSheetOptions<'_>,
        stem: &str,
    ) -> Result<SpriteSheet, String> {
        validate_stem(stem)?;
        self.render_sheet(options, stem, &format!("{stem}.png"), || false)
    }

    /// Renders an archive with fixed sheet.png and sheet.json members.
    pub fn render_sprite_sheet_zip(
        &self,
        options: SpriteSheetOptions<'_>,
    ) -> Result<Vec<u8>, String> {
        self.render_sprite_sheet_zip_cancellable(options, || false)
    }

    /// Renders a sprite archive while checking cancellation between frames and encoders.
    pub fn render_sprite_sheet_zip_cancellable(
        &self,
        options: SpriteSheetOptions<'_>,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let sheet = self.render_sheet(options, "sheet", "sheet.png", &mut is_cancelled)?;
        check_cancelled(&mut is_cancelled)?;
        let output = LimitedOutput::new(SPRITE_SHEET_MAX_ZIP_BYTES as u64, "sprite sheet ZIP");
        let mut zip = ZipWriter::new_stream(output);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        for (name, bytes) in [("sheet.png", &sheet.png), ("sheet.json", &sheet.json)] {
            check_cancelled(&mut is_cancelled)?;
            zip.start_file(name, options).map_err(zip_error)?;
            zip.write_all(bytes).map_err(zip_error)?;
        }
        let output = zip.finish().map_err(zip_error)?.into_inner().bytes;
        check_cancelled(&mut is_cancelled)?;
        Ok(output)
    }

    pub(crate) fn render_named_sprite_sheet(
        &self,
        options: SpriteSheetOptions<'_>,
        stem: &str,
        filename: &str,
    ) -> Result<SpriteSheet, String> {
        validate_stem(stem)?;
        self.render_sheet(options, stem, filename, || false)
    }

    fn render_sheet(
        &self,
        options: SpriteSheetOptions<'_>,
        stem: &str,
        filename: &str,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<SpriteSheet, String> {
        check_cancelled(&mut is_cancelled)?;
        if options.padding > SPRITE_SHEET_MAX_PADDING {
            return Err(format!(
                "sprite sheet padding must be 0–{SPRITE_SHEET_MAX_PADDING} pixels"
            ));
        }
        let requested = options.columns;
        if requested.is_some_and(|columns| !(1..=ANIMATION_MAX_FRAMES).contains(&columns)) {
            return Err(format!(
                "sprite sheet columns must be 1–{ANIMATION_MAX_FRAMES}"
            ));
        }
        let mut plan = AnimationPlan::new(self, options.animation)?;
        let frame = plan.summary;
        let root = frame.frames.isqrt();
        let default_columns = root + u32::from(root * root < frame.frames);
        let columns = requested.unwrap_or(default_columns).min(frame.frames);
        let rows = frame.frames.div_ceil(columns);
        let width = extent(frame.width, columns, options.padding)?;
        let height = extent(frame.height, rows, options.padding)?;
        let pixels = u64::from(width) * u64::from(height);
        if pixels > PNG_MAX_PIXELS {
            return Err(format!("sprite sheet area exceeds {PNG_MAX_PIXELS} pixels"));
        }
        let mut atlas = vec![0; pixels as usize * 4];
        let mut frames = Vec::with_capacity(frame.frames as usize);
        for (index, number) in (frame.from..=frame.to).enumerate() {
            check_cancelled(&mut is_cancelled)?;
            let rgba = plan.frame_pixels(self, number)?;
            check_cancelled(&mut is_cancelled)?;
            let step = index as u32;
            let x = (step % columns) * (frame.width + options.padding);
            let y = (step / columns) * (frame.height + options.padding);
            for (dy, row) in rgba.chunks_exact(frame.width as usize * 4).enumerate() {
                let start = ((y as usize + dy) * width as usize + x as usize) * 4;
                atlas[start..start + row.len()].copy_from_slice(row);
            }
            frames.push(FrameEntry {
                duration: 10 * (gif_boundary(step + 1, frame.fps) - gif_boundary(step, frame.fps)),
                frame: Rect {
                    x,
                    y,
                    w: frame.width,
                    h: frame.height,
                },
                rotated: false,
                source_size: Size {
                    w: frame.width,
                    h: frame.height,
                },
                sprite_source_size: Rect {
                    x: 0,
                    y: 0,
                    w: frame.width,
                    h: frame.height,
                },
                trimmed: false,
            });
        }
        check_cancelled(&mut is_cancelled)?;
        let png = encode_sheet_png(width, height, &atlas)?;
        drop(atlas);
        check_cancelled(&mut is_cancelled)?;
        let json = serde_json::to_vec(&FrameMap {
            frames: Frames {
                stem,
                from: frame.from,
                entries: &frames,
            },
            meta: Metadata {
                app: "Liris",
                version: env!("CARGO_PKG_VERSION"),
                frame_rate: frame.fps,
                image: filename,
                format: "RGBA8888",
                scale: options.animation.scale.to_string(),
                size: Size {
                    w: width,
                    h: height,
                },
            },
        })
        .map_err(|error| format!("cannot encode sprite frame map: {error}"))?;
        Ok(SpriteSheet {
            summary: SpriteSheetExport {
                width,
                height,
                frame_width: frame.width,
                frame_height: frame.height,
                columns,
                rows,
                padding: options.padding,
                from: frame.from,
                to: frame.to,
                frames: frame.frames,
                fps: frame.fps,
                png_bytes: png.len() as u64,
                json_bytes: json.len() as u64,
            },
            png,
            json,
        })
    }
}

fn validate_stem(stem: &str) -> Result<(), String> {
    if stem.trim().is_empty()
        || stem.len() > 128
        || matches!(stem, "." | "..")
        || stem.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
    {
        return Err(
            "sprite sheet stem must be a safe filename component of at most 128 UTF-8 bytes".into(),
        );
    }
    Ok(())
}

fn extent(frame: u32, count: u32, padding: u32) -> Result<u32, String> {
    let pixels = u64::from(frame) * u64::from(count) + u64::from(padding) * u64::from(count - 1);
    if pixels > u64::from(PNG_MAX_DIMENSION) {
        return Err(format!(
            "sprite sheet dimensions cannot exceed {PNG_MAX_DIMENSION} pixels"
        ));
    }
    Ok(pixels as u32)
}

fn check_cancelled(check: &mut impl FnMut() -> bool) -> Result<(), String> {
    if check() {
        Err("sprite sheet export cancelled".into())
    } else {
        Ok(())
    }
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("cannot encode sprite sheet ZIP: {error}")
}

fn encode_sheet_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = LimitedOutput::new(MAX_FILE_BYTES, "PNG");
    let mut encoder = png::Encoder::new(&mut output, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let write = || -> Result<(), png::EncodingError> {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgba)?;
        writer.finish()
    };
    write().map_err(|error| format!("cannot encode sprite sheet PNG: {error}"))?;
    Ok(output.bytes)
}

#[derive(Serialize)]
struct Size {
    w: u32,
    h: u32,
}
#[derive(Serialize)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameEntry {
    duration: u32,
    frame: Rect,
    rotated: bool,
    source_size: Size,
    sprite_source_size: Rect,
    trimmed: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata<'a> {
    app: &'static str,
    version: &'static str,
    frame_rate: f64,
    image: &'a str,
    format: &'static str,
    scale: String,
    size: Size,
}

#[derive(Serialize)]
struct FrameMap<'a> {
    frames: Frames<'a>,
    meta: Metadata<'a>,
}

struct Frames<'a> {
    stem: &'a str,
    from: u32,
    entries: &'a [FrameEntry],
}

impl Serialize for Frames<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (index, frame) in self.entries.iter().enumerate() {
            map.serialize_entry(
                &format!("{}_{:04}", self.stem, self.from + index as u32 + 1),
                frame,
            )?;
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use serde_json::{Value, json};
    use zip::ZipArchive;

    use super::*;

    fn scene(fps: f64, frames: u32) -> Document {
        let mut doc = Document::new(3, 2).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":fps,"frames":frames}),
            json!({"op":"create","kind":"rectangle","id":"mark","x":0,"y":0,"width":1,"height":1,"fill":"#ff0000"}),
            json!({"op":"set_key","id":"mark","frame":3,"x":0}),
            json!({"op":"set_key","id":"mark","frame":4,"x":1}),
        ]).unwrap();
        doc
    }

    fn frame_map(sheet: &SpriteSheet) -> Value {
        serde_json::from_slice(&sheet.json).unwrap()
    }

    #[test]
    fn sprite_sheet_packs_every_held_frame_and_keeps_all_gaps_transparent() {
        let doc = scene(12.0, 8);
        let animation = AnimationOptions {
            from: Some(3),
            to: Some(5),
            scale: 2.0,
            background: Some("#112233"),
            ..Default::default()
        };
        let options = SpriteSheetOptions {
            animation,
            padding: 1,
            ..Default::default()
        };
        let sheet = doc.render_sprite_sheet(options, "Lake walk.2").unwrap();
        assert_eq!(
            (
                sheet.summary.width,
                sheet.summary.height,
                sheet.summary.columns,
                sheet.summary.rows
            ),
            (13, 9, 2, 2)
        );
        let map = frame_map(&sheet);
        let frames = &map["frames"];
        assert_eq!(
            frames["Lake walk.2_0004"],
            json!({
                "duration":80,"frame":{"x":0,"y":0,"w":6,"h":4},"rotated":false,
                "sourceSize":{"w":6,"h":4},"spriteSourceSize":{"x":0,"y":0,"w":6,"h":4},"trimmed":false
            })
        );
        assert_eq!(frames["Lake walk.2_0005"]["duration"], 90);
        assert_eq!(
            frames["Lake walk.2_0006"]["frame"],
            json!({"x":0,"y":5,"w":6,"h":4})
        );
        assert_eq!(map["meta"]["frameRate"], 12.0);
        assert_eq!(map["meta"]["scale"], "2");
        assert_eq!(map["meta"]["image"], "Lake walk.2.png");
        assert_eq!(map["meta"]["format"], "RGBA8888");
        let mut reader = png::Decoder::new(Cursor::new(&sheet.png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        let pixel = |x: usize, y: usize| &pixels[(y * 13 + x) * 4..][..4];
        assert_eq!(pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(9, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(2, 5), [255, 0, 0, 255]);
        assert_eq!(pixel(0, 2), [17, 34, 51, 255]);
        for (x, y) in [(6, 0), (0, 4), (7, 5), (12, 8)] {
            assert_eq!(pixel(x, y), [0; 4]);
        }
    }

    #[test]
    fn sprite_archive_is_deterministic_and_uses_fixed_names_and_exact_timing() {
        let doc = scene(240.0, 10_010);
        let options = SpriteSheetOptions {
            animation: AnimationOptions {
                from: Some(9998),
                to: Some(10_000),
                ..Default::default()
            },
            columns: Some(600),
            padding: 2,
        };
        let packed = doc.render_sprite_sheet_zip(options).unwrap();
        assert_eq!(packed, doc.render_sprite_sheet_zip(options).unwrap());
        let mut archive = ZipArchive::new(Cursor::new(packed)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut png = Vec::new();
        let mut json = String::new();
        archive.by_index(0).unwrap().read_to_end(&mut png).unwrap();
        archive
            .by_index(1)
            .unwrap()
            .read_to_string(&mut json)
            .unwrap();
        assert_eq!(archive.by_index(0).unwrap().name().unwrap(), "sheet.png");
        assert_eq!(archive.by_index(1).unwrap().name().unwrap(), "sheet.json");
        assert!(json.find("sheet_9999").unwrap() < json.find("sheet_10000").unwrap());
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["frames"]["sheet_10000"]["duration"], 20);
        assert_eq!(value["frames"]["sheet_10001"]["frame"]["x"], 10);
        assert_eq!(value["meta"]["frameRate"], 240.0);
        assert_eq!(value["meta"]["size"], json!({"w":13,"h":2}));
        assert_eq!(png, doc.render_sprite_sheet(options, "sheet").unwrap().png);
        let mut polls = 0;
        assert!(
            doc.render_sprite_sheet_zip_cancellable(options, || {
                polls += 1;
                polls == 4
            })
            .unwrap_err()
            .contains("cancelled")
        );
    }

    #[test]
    fn sprite_sheet_rejects_unsafe_names_ranges_and_bounds_before_render() {
        let doc = scene(12.0, 8);
        for invalid in ["", "..", "../image", "sub\\image", "a\nfile"] {
            assert!(
                doc.render_sprite_sheet(SpriteSheetOptions::default(), invalid)
                    .is_err()
            );
        }
        for options in [
            SpriteSheetOptions {
                columns: Some(0),
                ..Default::default()
            },
            SpriteSheetOptions {
                columns: Some(601),
                ..Default::default()
            },
            SpriteSheetOptions {
                padding: 16385,
                ..Default::default()
            },
            SpriteSheetOptions {
                padding: 16384,
                ..Default::default()
            },
        ] {
            assert!(doc.render_sprite_sheet(options, "good").is_err());
        }
        let mut large = Document::new(2400, 1900).unwrap();
        large
            .edit(&[json!({"op":"set_timeline","fps":12,"frames":2})])
            .unwrap();
        assert!(
            large
                .render_sprite_sheet(SpriteSheetOptions::default(), "large")
                .unwrap_err()
                .contains("area")
        );
        let single = SpriteSheetOptions {
            animation: AnimationOptions {
                from: Some(0),
                to: Some(0),
                ..Default::default()
            },
            padding: 16384,
            columns: Some(600),
        };
        let result = doc.render_sprite_sheet(single, "木").unwrap();
        assert_eq!(
            (
                result.summary.width,
                result.summary.height,
                result.summary.columns
            ),
            (3, 2, 1)
        );
    }
}
