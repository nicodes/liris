pub(crate) mod decode;
pub(crate) mod nested;
pub(crate) mod package;

use std::{collections::HashSet, io::Write};

use zip::{
    CompressionMethod, ZipWriter,
    write::{SimpleFileOptions, StreamWriter},
};

use crate::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, Document, Layer,
    audio::AudioLane,
    bounded_output::LimitedOutput,
    raster::png_is_opaque,
    timeline::{Timeline, VideoLane},
};

/// Maximum encoded size of a portable video interchange ZIP.
pub const INTERCHANGE_MAX_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_INTERCHANGE_CLIPS: usize = 4096;
pub(crate) const INTERCHANGE_JPEG_QUALITY: u8 = 95;

type StraightCut<'a> = ((u32, u32), Vec<VideoLane<'a>>, Vec<AudioLane<'a>>);

impl Document {
    pub(crate) fn interchange_layers(
        &self,
        timeline: Timeline,
        format: &str,
    ) -> Result<StraightCut<'_>, String> {
        self.validate()?;
        self.require_picture_track_exchange(format)?;
        if self
            .tracks
            .as_ref()
            .is_some_and(|tracks| tracks.has_audio_output_settings(self))
        {
            return Err(format!(
                "{format} cannot preserve Audio track Mute, Solo or Solo Safe settings. Bounce the saved mix to WAV or render a video."
            ));
        }
        if self.has_window_audio_links() {
            return Err(format!(
                "{format} cannot preserve independently anchored sound-window links. Unlink them before editable exchange."
            ));
        }
        if self.has_sequence_patterns() {
            return Err(format!(
                "{format} cannot preserve editable audio patterns; bounce them to WAV first"
            ));
        }
        if self.layers.len() > MAX_INTERCHANGE_CLIPS {
            return Err(format!(
                "{format} exceeds {MAX_INTERCHANGE_CLIPS} picture clips"
            ));
        }
        let dimensions = viewport(self, format)?;
        if !self.groups.is_empty() {
            return Err(format!(
                "{format} cannot preserve picture groups or clipping"
            ));
        }
        if self.layers.is_empty() {
            return Err(format!(
                "{format} requires at least one timed image sequence"
            ));
        }
        for layer in &self.layers {
            check_layer(layer, dimensions, format)?;
        }
        let video = self.video_lane_items()?;
        let audio = self.audio_lane_items(&video, timeline.fps)?;
        if video.len() + audio.len() > MAX_INTERCHANGE_CLIPS {
            return Err(format!(
                "{format} exceeds {MAX_INTERCHANGE_CLIPS} timeline clips"
            ));
        }
        for item in &audio {
            if item.muted || item.has_mix_effects {
                return Err(format!(
                    "{format} cannot preserve mute, gain or fades on audio clip {:?}",
                    item.id
                ));
            }
        }
        Ok((dimensions, video, audio))
    }

    pub(crate) fn check_interchange_media<'a>(
        &self,
        sources: impl Iterator<Item = &'a Layer> + Clone,
        wav_sizes: impl Iterator<Item = usize>,
        format: &str,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let mut frames = 0;
        let mut pixels = 0;
        for layer in sources.clone() {
            let raster = layer.raster.as_ref().expect("validated interchange source");
            let count = raster
                .sequence
                .as_ref()
                .expect("validated interchange sequence")
                .frames
                .len() as u64;
            frames += count;
            pixels += count * raster.pixels();
            if frames > u64::from(ANIMATION_MAX_FRAMES) || pixels > ANIMATION_MAX_PIXELS {
                return Err(format!(
                    "{format} full sources exceed {ANIMATION_MAX_FRAMES} frames or {ANIMATION_MAX_PIXELS} output pixels"
                ));
            }
        }
        if wav_sizes.sum::<usize>() >= INTERCHANGE_MAX_BYTES {
            return Err(format!(
                "{format} audio alone exceeds the 64 MiB package limit"
            ));
        }
        let mut checked = HashSet::new();
        for layer in sources {
            let sequence = layer
                .raster
                .as_ref()
                .and_then(|raster| raster.sequence.as_ref())
                .expect("validated interchange sequence");
            for digest in sequence.frames.iter() {
                if !checked.insert(digest.as_str()) {
                    continue;
                }
                check_cancelled(format, cancelled)?;
                let png = self
                    .asset_png(digest)
                    .ok_or("missing interchange image source")?;
                if !png_is_opaque(png)? {
                    return Err(format!(
                        "{format} picture source for layer {:?} contains transparency, which Motion JPEG cannot preserve",
                        layer.id
                    ));
                }
            }
        }
        Ok(())
    }
    pub(crate) fn interchange_full_sequence(
        &self,
        source: &Layer,
        timeline: Timeline,
    ) -> Result<Self, String> {
        let mut layer = source.clone();
        let raster = layer.raster.as_mut().expect("validated interchange source");
        let sequence = raster
            .sequence
            .as_mut()
            .expect("validated interchange sequence");
        let frames = sequence.frames.len() as u32;
        sequence.start = 0;
        layer.span = Some(crate::timeline::LayerSpan {
            start: 0,
            end: frames,
        });
        let mut full = Self::new(raster.width, raster.height)?;
        full.set_timeline(Timeline { frames, ..timeline })?;
        full.append(layer)?;
        full.assets = self
            .assets
            .referenced_by(&full.layers, None, &full.photo_library)?;
        Ok(full)
    }
}

pub(crate) fn check_cancelled(
    format: &str,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    if cancelled() {
        Err(format!("{format} export cancelled"))
    } else {
        Ok(())
    }
}

pub(crate) struct PackageWriter(ZipWriter<StreamWriter<LimitedOutput>>, &'static str);

impl PackageWriter {
    pub(crate) fn new(format: &'static str) -> Self {
        Self(
            ZipWriter::new_stream(LimitedOutput::new(
                INTERCHANGE_MAX_BYTES as u64,
                "interchange package",
            )),
            format,
        )
    }

    pub(crate) fn file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        self.0
            .start_file(path, options)
            .map_err(|error| format!("cannot write {} package: {error}", self.1))?;
        self.0
            .write_all(bytes)
            .map_err(|error| format!("cannot write {} package: {error}", self.1))
    }

    pub(crate) fn finish(self) -> Result<Vec<u8>, String> {
        self.0
            .finish()
            .map(|output| output.into_inner().bytes)
            .map_err(|error| format!("cannot write {} package: {error}", self.1))
    }
}
pub(crate) fn video_path(index: usize) -> String {
    format!("media/clip-{}.mov", index + 1)
}
pub(crate) fn audio_path(index: usize) -> String {
    format!("media/audio-{}.wav", index + 1)
}

fn viewport(document: &Document, format: &str) -> Result<(u32, u32), String> {
    let artboards = document.artboards();
    let board = &artboards[0];
    if document.width.fract() != 0.0 || document.height.fract() != 0.0 {
        return Err(format!("{format} requires integer timeline dimensions"));
    }
    if board.x != 0.0
        || board.y != 0.0
        || board.width != document.width
        || board.height != document.height
    {
        return Err(format!(
            "{format} cannot preserve a cropped or offset default artboard"
        ));
    }
    Ok((document.width as u32, document.height as u32))
}

fn check_layer(layer: &Layer, viewport: (u32, u32), format: &str) -> Result<(), String> {
    let raster = layer
        .raster
        .as_ref()
        .filter(|raster| raster.sequence.is_some() && layer.span.is_some())
        .ok_or_else(|| {
            format!(
                "{format} layer {:?} must be a timed image sequence",
                layer.id
            )
        })?;
    if raster
        .sequence
        .as_ref()
        .is_some_and(|sequence| sequence.frame_hold.is_some())
    {
        return Err(format!(
            "{format} cannot represent the editable frame hold on layer {:?}; disable it before exchange",
            layer.id
        ));
    }
    if (raster.width, raster.height) != viewport {
        return Err(format!(
            "{format} layer {:?} must match the project viewport dimensions",
            layer.id
        ));
    }
    if layer.transform.is_some()
        || layer.x != 0.0
        || layer.y != 0.0
        || layer.width != f64::from(raster.width)
        || layer.height != f64::from(raster.height)
    {
        return Err(format!(
            "{format} layer {:?} must be at the origin and native size without transforms",
            layer.id
        ));
    }
    if !layer.keyframes.is_empty()
        || !layer.visible
        || layer.opacity != 1.0
        || !layer.blend.is_normal()
    {
        return Err(format!(
            "{format} cannot preserve animation, visibility, opacity or blending on layer {:?}",
            layer.id
        ));
    }
    Ok(())
}

/// Validated media and editable cuts from a portable timeline package.
pub struct PreparedTimeline {
    document: Document,
    report: serde_json::Value,
    nests: usize,
}

impl PreparedTimeline {
    pub(crate) fn assemble(
        sources: decode::Sources<'_>,
        edit: &decode::Edit,
        format: &str,
    ) -> Result<Self, String> {
        let document = sources.assemble(edit)?;
        let picture = edit
            .clips
            .iter()
            .filter(|clip| clip.kind == decode::Kind::Video)
            .count();
        let losses = if edit.nests == 0 {
            vec![]
        } else {
            vec![
                "Nested timelines become editable individual cuts. Nest hierarchy and outer container links are omitted.",
            ]
        };
        let report = serde_json::json!({
            "format":format,"width":edit.dimensions.0,"height":edit.dimensions.1,"fps":edit.timeline.fps,
            "frames":edit.timeline.frames,"picture_clips":picture,"audio_clips":edit.clips.len()-picture,
            "flattened_nest_placements":edit.nests,"losses":losses,
        });
        Ok(Self {
            document,
            report,
            nests: edit.nests,
        })
    }

    pub fn report(&self) -> &serde_json::Value {
        &self.report
    }

    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        if self.nests != 0 && !allow_loss {
            return Err("Nested timelines require approval to open as individual editable cuts. Inspect the timeline and approve flattening before import.".into());
        }
        Ok(self.document)
    }
}

impl Document {
    /// Opens a portable timeline ZIP with its straight-cut editing structure intact.
    pub fn from_timeline_zip(bytes: &[u8]) -> Result<Self, String> {
        Self::prepare_timeline_zip(bytes, None)?.into_document(false)
    }

    /// Validates the timeline and its supplied media for inspection or approved import.
    pub fn prepare_timeline_zip(
        bytes: &[u8],
        expected: Option<&str>,
    ) -> Result<PreparedTimeline, String> {
        let package = package::Package::open(bytes)?;
        match (package.format, expected) {
            (package::Format::Otio, None | Some("otio")) => Self::otio_zip(package),
            (package::Format::Fcpxml, None | Some("fcpxml")) => Self::fcpxml_zip(package),
            (_, Some("otio")) => Err("ZIP does not contain a root timeline.otio".into()),
            (_, Some("fcpxml")) => Err("ZIP does not contain a root timeline.fcpxml".into()),
            _ => Err("ZIP does not contain the requested root timeline format".into()),
        }
    }
}
