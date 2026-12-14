//! Portable straight-cut OpenTimelineIO export.

mod import;
mod layout;
mod time;

use std::{collections::HashSet, io::Write};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, AnimationOptions, Document, Layer,
    bounded_output::LimitedOutput, raster::png_is_opaque, timeline::Timeline,
};
use layout::Layout;

/// Maximum encoded size of a portable OpenTimelineIO ZIP package.
pub const OTIO_MAX_BYTES: usize = 64 * 1024 * 1024;
const OTIO_JPEG_QUALITY: u8 = 95;
const MAX_OTIO_CLIPS: usize = 4096;

impl Document {
    /// Exports the supported timeline and its complete referenced source media.
    pub fn export_otio(&self) -> Result<Vec<u8>, String> {
        self.export_otio_cancellable(|| false)
    }

    /// Exports a portable OpenTimelineIO package, checking cancellation between source operations.
    pub fn export_otio_cancellable(
        &self,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        check_cancelled(&mut cancelled)?;
        let timeline = self.require_timeline()?;
        self.validate()?;
        if self.layers.len() > MAX_OTIO_CLIPS {
            return Err(format!("OTIO exceeds {MAX_OTIO_CLIPS} picture clips"));
        }
        let layout = Layout::new(self, timeline)?;
        self.check_otio_media(&layout, &mut cancelled)?;
        let mut zip =
            ZipWriter::new_stream(LimitedOutput::new(OTIO_MAX_BYTES as u64, "OTIO package"));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        check_cancelled(&mut cancelled)?;
        zip.start_file("timeline.otio", options)
            .map_err(zip_error)?;
        serde_json::to_writer(&mut zip, &layout.timeline)
            .map_err(|error| format!("cannot encode OTIO timeline: {error}"))?;
        for (index, source) in layout.video_sources.iter().enumerate() {
            check_cancelled(&mut cancelled)?;
            let source = self.otio_full_sequence(source, timeline)?;
            let mov = source
                .render_mov_cancellable(
                    AnimationOptions::default(),
                    OTIO_JPEG_QUALITY,
                    false,
                    &mut cancelled,
                )
                .map_err(|error| {
                    format!("cannot export OTIO picture source {}: {error}", index + 1)
                })?;
            check_cancelled(&mut cancelled)?;
            zip.start_file(layout::video_path(index), options)
                .map_err(zip_error)?;
            zip.write_all(&mov).map_err(zip_error)?;
        }
        for (index, asset) in layout.audio_sources.iter().enumerate() {
            check_cancelled(&mut cancelled)?;
            zip.start_file(layout::audio_path(index), options)
                .map_err(zip_error)?;
            zip.write_all(asset).map_err(zip_error)?;
        }
        let output = zip.finish().map_err(zip_error)?.into_inner().bytes;
        check_cancelled(&mut cancelled)?;
        Ok(output)
    }

    fn check_otio_media(
        &self,
        layout: &Layout<'_>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let mut frames = 0;
        let mut pixels = 0;
        for layer in &layout.video_sources {
            let raster = layer.raster.as_ref().expect("validated OTIO source");
            let sequence = raster.sequence.as_ref().expect("validated OTIO sequence");
            let count = sequence.frames.len() as u64;
            frames += count;
            pixels += count * raster.pixels();
            if frames > u64::from(ANIMATION_MAX_FRAMES) || pixels > ANIMATION_MAX_PIXELS {
                return Err(format!(
                    "OTIO full sources exceed {ANIMATION_MAX_FRAMES} frames or {ANIMATION_MAX_PIXELS} output pixels"
                ));
            }
        }
        if layout
            .audio_sources
            .iter()
            .map(|asset| asset.len())
            .sum::<usize>()
            >= OTIO_MAX_BYTES
        {
            return Err("OTIO audio alone exceeds the 64 MiB package limit".into());
        }

        let mut checked = HashSet::new();
        for layer in &layout.video_sources {
            let sequence = layer
                .raster
                .as_ref()
                .and_then(|raster| raster.sequence.as_ref())
                .expect("validated OTIO sequence");
            for digest in sequence.frames.iter() {
                if !checked.insert(digest.as_str()) {
                    continue;
                }
                check_cancelled(cancelled)?;
                let png = self.asset_png(digest).ok_or("missing OTIO image source")?;
                if !png_is_opaque(png)? {
                    return Err(format!(
                        "OTIO picture source for layer {:?} contains transparency, which Motion JPEG cannot preserve",
                        layer.id
                    ));
                }
            }
        }
        Ok(())
    }

    fn otio_full_sequence(&self, source: &Layer, timeline: Timeline) -> Result<Self, String> {
        let mut layer = source.clone();
        let raster = layer.raster.as_mut().expect("validated OTIO source");
        let sequence = raster.sequence.as_mut().expect("validated OTIO sequence");
        let frames = sequence.frames.len() as u32;
        sequence.start = 0;
        layer.span = Some(crate::timeline::LayerSpan {
            start: 0,
            end: frames,
        });
        let mut full = Self::new(raster.width, raster.height)?;
        full.set_timeline(Timeline { frames, ..timeline })?;
        full.append(layer)?;
        full.assets = self.assets.referenced_by(&full.layers, None)?;
        Ok(full)
    }
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("OTIO export cancelled".into())
    } else {
        Ok(())
    }
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("cannot write OTIO package: {error}")
}

#[cfg(test)]
mod tests;
