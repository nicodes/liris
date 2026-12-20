//! Portable straight-cut OpenTimelineIO export.

mod import;
mod layout;
mod time;

pub(crate) use crate::interchange::MAX_INTERCHANGE_CLIPS as MAX_OTIO_CLIPS;
use crate::{
    AnimationOptions, Document,
    interchange::{
        INTERCHANGE_JPEG_QUALITY, INTERCHANGE_MAX_BYTES, PackageWriter, audio_path,
        check_cancelled, video_path,
    },
};
use layout::Layout;

/// Maximum encoded size of a portable OpenTimelineIO ZIP package.
pub const OTIO_MAX_BYTES: usize = INTERCHANGE_MAX_BYTES;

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
        self.require_no_adjustment_exchange("OTIO")?;
        self.require_no_multicam_exchange()?;
        self.require_no_motion_exchange()?;
        self.require_no_expression_exchange()?;
        check_cancelled("OTIO", &mut cancelled)?;
        let timeline = self.require_timeline()?;
        let layout = Layout::new(self, timeline)?;
        self.check_interchange_media(
            layout.video_sources.iter().copied(),
            layout.audio_sources.iter().map(|asset| asset.len()),
            "OTIO",
            &mut cancelled,
        )?;
        let mut zip = PackageWriter::new("OTIO");
        let json = serde_json::to_vec(&layout.timeline)
            .map_err(|error| format!("cannot encode OTIO timeline: {error}"))?;
        check_cancelled("OTIO", &mut cancelled)?;
        zip.file("timeline.otio", &json)?;
        for (index, source) in layout.video_sources.iter().enumerate() {
            check_cancelled("OTIO", &mut cancelled)?;
            let source = self.interchange_full_sequence(source, timeline)?;
            let mov = source
                .render_mov_cancellable(
                    AnimationOptions::default(),
                    INTERCHANGE_JPEG_QUALITY,
                    false,
                    &mut cancelled,
                )
                .map_err(|error| {
                    format!("cannot export OTIO picture source {}: {error}", index + 1)
                })?;
            check_cancelled("OTIO", &mut cancelled)?;
            zip.file(&video_path(index), &mov)?;
        }
        for (index, asset) in layout.audio_sources.iter().enumerate() {
            check_cancelled("OTIO", &mut cancelled)?;
            zip.file(&audio_path(index), asset)?;
        }
        let output = zip.finish()?;
        check_cancelled("OTIO", &mut cancelled)?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests;
