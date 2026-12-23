//! Linked footage: a picture layer whose pixels stay in a recording outside the project.
//! The project keeps the recording ID and the clock. `codecs::footage` decodes the pictures.
use std::{fmt::Write, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Image, Raster, digest, encode_image};
use crate::{
    Document, Layer,
    codecs::footage::FootageMedia,
    recordings::RecordingSource,
    timeline::{LayerSpan, SourceClock},
};

const MICROS: f64 = 1_000_000.0;

/// Maps project frames to times in one linked recording.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Footage {
    pub(crate) recording: String,
    /// Project frame that shows the recording at `offset_us`. It can lie before the layer's span.
    pub(crate) start: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) offset_us: u64,
    /// Project frame rate for which `start` was saved.
    pub(crate) fps: f64,
    /// Playback speed in percent.
    #[serde(default = "normal_rate", skip_serializing_if = "is_normal_rate")]
    pub(crate) rate: f64,
    pub(crate) duration_us: u64,
}

fn normal_rate() -> f64 {
    100.0
}

fn is_normal_rate(rate: &f64) -> bool {
    *rate == 100.0
}

fn check_rate(rate: f64) -> Result<(), String> {
    if (1.0..=1000.0).contains(&rate) {
        Ok(())
    } else {
        Err("clip speed must be 1 to 1000 percent".into())
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl Footage {
    /// Recording time of one project frame, in microseconds.
    pub(crate) fn step_us(&self) -> f64 {
        MICROS / self.fps * self.rate / 100.0
    }

    /// Project frames from `start` to the end of the recording.
    pub(crate) fn frames(&self) -> u32 {
        let length = self.duration_us.saturating_sub(self.offset_us) as f64;
        // A recording of exactly N frames must not gain one from rounding to microseconds.
        ((length - 2.0) / self.step_us())
            .ceil()
            .clamp(1.0, f64::from(u32::MAX)) as u32
    }

    pub(crate) fn clock(&self) -> SourceClock {
        SourceClock {
            start: self.start,
            frames: i64::from(self.frames()),
        }
    }

    pub(crate) fn time_us(&self, index: u32) -> u64 {
        self.offset_us + (f64::from(index) * self.step_us()).round() as u64
    }

    /// Frame of the recording at a time, counted at the project frame rate and normal speed.
    fn source_frame(&self, time_us: u64) -> u32 {
        ((time_us as f64 + 2.0) * self.fps / MICROS) as u32
    }

    /// The same first picture at another speed, and the new length of a clip.
    pub(crate) fn retimed(&self, span: LayerSpan, rate: f64) -> Result<(Self, u32), String> {
        check_rate(rate)?;
        let length = f64::from(span.end - span.start) * self.rate / rate;
        let mut footage = self.clone();
        footage.change_step(span.start, |footage| footage.rate = rate);
        let before = i64::from(span.start) - footage.start;
        let available = i64::from(footage.frames()) - before;
        let length = ((length - 1e-6).ceil() as i64).clamp(1, available.max(1));
        let length = u32::try_from(length).map_err(|_| "retimed clip exceeds the frame range")?;
        Ok((footage, length))
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        check_rate(self.rate)?;
        if !crate::valid_layer_id(&self.recording)
            || !(1.0..=240.0).contains(&self.fps)
            || self.duration_us == 0
            || self.offset_us >= self.duration_us
        {
            return Err("invalid linked footage metadata".into());
        }
        Ok(())
    }

    /// Keeps the picture at the layer's first frame when the project frame rate changes.
    fn set_fps(&mut self, fps: f64, first: u32) {
        self.change_step(first, |footage| footage.fps = fps);
    }

    fn change_step(&mut self, first: u32, change: impl FnOnce(&mut Self)) {
        let index = i64::from(first) - self.start;
        let shown = self.offset_us as f64 + index as f64 * self.step_us();
        change(self);
        self.anchor(shown, first);
    }

    /// Shows recording time `shown` at project frame `first`, with all earlier pictures as a handle.
    fn anchor(&mut self, shown: f64, first: u32) {
        let step = self.step_us();
        let before = ((shown + 1.0) / step).floor();
        self.offset_us = (shown - before * step).round().max(0.0) as u64;
        self.start = i64::from(first) - before as i64;
    }
}

/// A linked recording that becomes one picture layer.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FootagePlacement {
    pub id: String,
    pub recording: String,
    /// First project frame of the layer.
    #[serde(default)]
    pub start: u32,
    /// Recording time shown at `start`, counted in project frames at normal speed.
    #[serde(default)]
    pub from: u32,
    /// Last recording frame, counted like `from`. Use this or `frames`.
    #[serde(default)]
    pub to: Option<u32>,
    /// Length on the timeline. The default ends with the recording or the timeline.
    #[serde(default)]
    pub frames: Option<u32>,
    /// Playback speed in percent. The default is 100.
    #[serde(default)]
    pub rate: Option<f64>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub height: Option<f64>,
}

impl RecordingSource {
    /// Picture size after the saved rotation.
    pub(crate) fn display_size(&self) -> (u32, u32) {
        if self.rotation.rem_euclid(180) == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

fn grade_rgb(grade: crate::timeline::multicam::Grade, rgb: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
    for pixel in rgb.chunks_exact(3) {
        rgba.extend_from_slice(pixel);
        rgba.push(255);
    }
    grade.apply(&mut rgba);
    rgba.chunks_exact(4)
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect()
}

/// One decoded picture. The renderer sees a PNG that ends after its header, and draws `pixels`.
pub(super) struct Decoded {
    pub(super) header: Image,
    pixels: Arc<Vec<u8>>,
}

impl Decoded {
    pub(super) fn new(raster: &Raster, pixels: Arc<Vec<u8>>) -> Result<Self, String> {
        let (width, height) = (raster.width, raster.height);
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .map_err(|error| format!("cannot describe a footage picture: {error}"))?;
        Ok(Self {
            header: Image {
                png: Arc::new(png),
                white_rgb: false,
                width,
                height,
            },
            pixels,
        })
    }

    pub(super) fn frame(&self) -> crate::png_render::FootageFrame<'_> {
        crate::png_render::FootageFrame {
            width: self.header.width,
            height: self.header.height,
            pixels: &self.pixels,
        }
    }

    pub(super) fn png(&self) -> Option<Arc<Vec<u8>>> {
        encode_rgb((self.header.width, self.header.height), &self.pixels, true)
            .ok()
            .map(Arc::new)
    }
}

fn encode_rgb((width, height): (u32, u32), rgb: &[u8], fast: bool) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(if fast { rgb.len() + rgb.len() / 64 } else { 0 });
    let mut encoder = png::Encoder::new(&mut data, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    if fast {
        encoder.set_compression(png::Compression::NoCompression);
        encoder.set_filter(png::Filter::NoFilter);
    }
    let write = || -> Result<(), png::EncodingError> {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgb)?;
        writer.finish()
    };
    write().map_err(|error| format!("cannot pass on a footage picture: {error}"))?;
    Ok(data)
}

fn placeholder(width: u32, height: u32) -> Result<Image, String> {
    encode_image(
        width,
        height,
        [96, 96, 96, 255].repeat(super::pixel_count(width, height) as usize),
    )
}

impl Raster {
    pub(super) fn footage_key(&self) -> Option<String> {
        let footage = self.footage.as_ref()?;
        let mut key = String::from("footage-");
        write!(
            key,
            "{}-{}-{}-{}",
            footage.recording,
            footage.offset_us,
            footage.step_us().to_bits(),
            self.sampled_frame.unwrap_or(0)
        )
        .expect("writing to a String is infallible");
        Some(key)
    }
}

impl Document {
    pub(crate) fn place_footage(&mut self, placement: FootagePlacement) -> Result<(), String> {
        let FootagePlacement {
            id,
            recording,
            start,
            from,
            to,
            frames,
            rate,
            x,
            y,
            width: w,
            height: h,
        } = placement;
        let area = [x, y, w, h];
        let rate = rate.unwrap_or(100.0);
        check_rate(rate)?;
        let timeline = self
            .require_timeline()
            .map_err(|_| "Set the project clock first: liris video set-timeline")?;
        let source = self.recording(&recording)?;
        let (width, height) = source.display_size();
        super::validate_dimensions(width, height).map_err(|_| {
            format!(
                "Recording {recording:?} is {width}x{height}. A footage layer accepts up to {} pixels in one picture",
                crate::PNG_MAX_PIXELS
            )
        })?;
        let mut footage = Footage {
            recording,
            start: 0,
            offset_us: 0,
            fps: timeline.fps,
            rate: 100.0,
            duration_us: source.duration_us,
        };
        let total = footage.frames();
        if from >= total || to.is_some_and(|to| to >= total || to < from) {
            return Err(format!(
                "Recording {:?} has {total} frames at the project rate. \"from\" and \"to\" must be 0 to {}, in this order",
                footage.recording,
                total - 1
            ));
        }
        if start >= timeline.frames {
            return Err(format!(
                "\"start\" must be 0 to {}, or make the timeline longer with set-timeline",
                timeline.frames - 1
            ));
        }
        footage.start = i64::from(start) - i64::from(from);
        footage.change_step(start, |footage| footage.rate = rate);
        let before = (i64::from(start) - footage.start) as u32;
        let available = footage.frames().saturating_sub(before).max(1);
        let room = timeline.frames - start;
        let frames = match (frames, to) {
            (Some(_), Some(_)) => return Err("Use \"to\" or \"frames\", not both".into()),
            (None, Some(to)) => Some(
                ((f64::from(to - from + 1) * 100.0 / rate - 1e-6).ceil() as u32).min(available),
            ),
            (frames, None) => frames,
        };
        let count = match frames {
            Some(0) => return Err("Footage needs one frame or more".into()),
            Some(count) if count > available => {
                return Err(format!(
                    "Recording {:?} fills {available} project frames from frame {from} at {rate}% speed, not {count}",
                    footage.recording
                ));
            }
            Some(count) if count > room => {
                return Err(format!(
                    "The timeline has {room} frames from frame {start}, not {count}. Make it longer with set-timeline"
                ));
            }
            Some(count) => count,
            None => available.min(room),
        };
        let [x, y, w, h] = self.footage_box(area, f64::from(width), f64::from(height))?;
        let image = placeholder(width, height)?;
        let asset = digest(&image.png);
        let raster = Raster {
            asset: asset.clone(),
            original: None,
            mask: None,
            sequence: None,
            footage: Some(footage),
            sampled_frame: None,
            smart: None,
            width,
            height,
        };
        let mut layer: Layer = raster.into_layer(id.clone(), x, y);
        layer.width = w;
        layer.height = h;
        layer.span = Some(LayerSpan {
            start,
            end: start + count,
        });
        self.append(layer)?;
        self.assets.insert(asset, image);
        if !self.assets.within_limits() {
            return Err("document exceeds the embedded PNG asset limit".into());
        }
        self.selection = Some(id);
        Ok(())
    }

    /// Without a box the picture fits inside the first artboard, centred.
    fn footage_box(
        &self,
        given: [Option<f64>; 4],
        width: f64,
        height: f64,
    ) -> Result<[f64; 4], String> {
        let [x, y, w, h] = given;
        if given.iter().flatten().any(|value| !value.is_finite())
            || [w, h].iter().flatten().any(|value| *value <= 0.0)
        {
            return Err("Footage needs a finite position and a positive size".into());
        }
        if given.iter().all(Option::is_none) {
            let board = &self.artboards()[0];
            let scale = (board.width / width).min(board.height / height);
            let (w, h) = (width * scale, height * scale);
            return Ok([
                board.x + (board.width - w) / 2.0,
                board.y + (board.height - h) / 2.0,
                w,
                h,
            ]);
        }
        let (w, h) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * height / width),
            (None, Some(h)) => (h * width / height, h),
            (None, None) => (width, height),
        };
        Ok([x.unwrap_or(0.0), y.unwrap_or(0.0), w, h])
    }

    pub(crate) fn has_footage(&self) -> bool {
        self.picture_layers()
            .any(|layer| layer_footage(layer).is_some())
    }

    /// Folders in which linked recordings are looked up, in order.
    pub fn set_media_folders(&mut self, folders: Vec<std::path::PathBuf>) {
        self.media = Some(Arc::new(FootageMedia::new(folders)));
    }

    /// The evaluated picture of a footage layer as RGB pixels.
    pub(super) fn footage_picture(
        &self,
        raster: &Raster,
        grade: Option<crate::timeline::multicam::Grade>,
    ) -> Result<Arc<Vec<u8>>, String> {
        let footage = raster.footage.as_ref().ok_or("layer has no footage")?;
        let media = self
            .media
            .as_ref()
            .ok_or("no media folder is set for this document")?;
        let index = raster.sampled_frame.unwrap_or(0) as u32;
        let size = (raster.width, raster.height);
        let source = self.recording(&footage.recording)?;
        let picture = media.picture(source, footage, index, size)?;
        Ok(match grade {
            Some(grade) => Arc::new(grade_rgb(grade, &picture)),
            None => picture,
        })
    }

    pub(super) fn footage_image(
        &self,
        raster: &Raster,
        grade: Option<crate::timeline::multicam::Grade>,
    ) -> Result<Image, String> {
        let pixels = self.footage_picture(raster, grade)?;
        let (width, height) = (raster.width, raster.height);
        Ok(Image {
            png: Arc::new(encode_rgb((width, height), &pixels, false)?),
            white_rgb: false,
            width,
            height,
        })
    }

    /// Where a footage layer lies on the timeline, in its recording and on the artboard.
    pub fn footage_report(&self, id: &str) -> Result<Value, String> {
        let layer = &self.layers[self.layer_index(id)?];
        let footage =
            layer_footage(layer).ok_or_else(|| format!("layer {id:?} is not linked footage"))?;
        let span = layer.span.ok_or("footage layer has no span")?;
        let clock = footage.clock();
        let index = |frame: u32| {
            clock
                .index_at(frame)
                .ok_or("footage span exceeds its recording")
        };
        let first = footage.time_us(index(span.start)?);
        let last = footage.time_us(index(span.end - 1)?);
        Ok(json!({
            "layer":id,"recording":footage.recording,
            "start":span.start,"end":span.end,"frames":span.end - span.start,
            "from":footage.source_frame(first),"to":footage.source_frame(last),
            "recording_frames":footage.source_frame(footage.duration_us).max(1),
            "rate":footage.rate,"from_seconds":first as f64 / MICROS,
            "x":layer.x,"y":layer.y,"width":layer.width,"height":layer.height,
        }))
    }

    pub(crate) fn uses_recording(&self, id: &str) -> Option<&str> {
        self.picture_layers()
            .find(|layer| layer_footage(layer).is_some_and(|footage| footage.recording == id))
            .map(|layer| layer.id.as_str())
    }

    /// Checks each footage layer against the recording that it names.
    pub(crate) fn validate_footage_links(&self) -> Result<(), String> {
        for layer in self.picture_layers() {
            let Some(footage) = layer_footage(layer) else {
                continue;
            };
            let raster = layer.raster.as_ref().expect("footage raster");
            let source = self.recording(&footage.recording).map_err(|_| {
                format!(
                    "footage layer {:?} needs the linked recording {:?}",
                    layer.id, footage.recording
                )
            })?;
            if source.duration_us != footage.duration_us
                || source.display_size() != (raster.width, raster.height)
            {
                return Err(format!(
                    "footage layer {:?} disagrees with recording {:?}",
                    layer.id, footage.recording
                ));
            }
        }
        Ok(())
    }

    /// Follows a new project frame rate. Spans keep their frame numbers.
    pub(crate) fn conform_footage(&mut self, fps: f64) {
        let nested = self
            .symbols
            .as_mut()
            .filter(|library| {
                library
                    .layers()
                    .any(|layer| layer_footage(layer).is_some_and(|footage| footage.fps != fps))
            })
            .map(|library| Arc::make_mut(library).layers_mut());
        for layer in self.layers.iter_mut().chain(nested.into_iter().flatten()) {
            let first = layer.span.map_or(0, |span| span.start);
            if let Some(footage) = layer
                .raster
                .as_mut()
                .and_then(|raster| raster.footage.as_mut())
                && footage.fps != fps
            {
                footage.set_fps(fps, first);
            }
        }
    }
}

pub(crate) fn layer_footage(layer: &Layer) -> Option<&Footage> {
    layer.raster.as_ref()?.footage.as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn footage(duration_us: u64, fps: f64) -> Footage {
        Footage {
            recording: "take".into(),
            start: 0,
            offset_us: 0,
            fps,
            rate: 100.0,
            duration_us,
        }
    }

    #[test]
    fn speed_keeps_the_first_picture_and_uses_the_same_range() {
        let mut clip = footage(4_000_000, 60.0);
        clip.start = 10 - 30;
        let span = LayerSpan { start: 10, end: 70 };
        let (slow, length) = clip.retimed(span, 75.0).unwrap();
        assert_eq!(length, 80);
        assert_eq!(slow.time_us((10 - slow.start) as u32), 500_000);
        let (back, length) = slow
            .retimed(LayerSpan { start: 10, end: 90 }, 100.0)
            .unwrap();
        assert_eq!((back, length), (clip.clone(), 60));
        assert!(clip.retimed(span, 0.5).is_err());
    }

    #[test]
    fn counts_whole_recordings_without_a_rounding_frame() {
        assert_eq!(footage(1_000_000, 60.0).frames(), 60);
        assert_eq!(footage(16_667, 60.0).frames(), 1);
        assert_eq!(footage(1_001_000, 30_000.0 / 1001.0).frames(), 30);
        assert_eq!(footage(1_010_000, 60.0).frames(), 61);
    }

    #[test]
    fn a_new_frame_rate_keeps_the_first_picture_and_its_handles() {
        let mut clip = footage(4_000_000, 24.0);
        clip.start = 100 - 36;
        clip.set_fps(60.0, 100);
        assert_eq!(clip.start, 100 - 90);
        assert_eq!(clip.offset_us, 0);
        clip.set_fps(25.0, 100);
        assert_eq!(clip.start, 100 - 37);
        assert_eq!(clip.offset_us, 20_000);
        assert_eq!(clip.time_us(37), 1_500_000);
    }
}
