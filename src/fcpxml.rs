//! Portable FCPXML straight cuts and source media.

mod import;
mod layout;

use crate::{
    AnimationOptions, Document,
    interchange::{
        INTERCHANGE_JPEG_QUALITY, PackageWriter, audio_path, check_cancelled, video_path,
    },
};

const FORMAT: &str = "FCPXML";

impl Document {
    /// Exports the supported cuts and complete source media as a portable FCPXML ZIP.
    pub fn export_fcpxml(&self) -> Result<Vec<u8>, String> {
        self.export_fcpxml_cancellable(|| false)
    }

    /// Exports a portable FCPXML ZIP, polling for cancellation between media blocks.
    pub fn export_fcpxml_cancellable(
        &self,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.require_no_adjustment_exchange("FCPXML")?;
        self.require_no_multicam_exchange()?;
        self.require_no_motion_exchange()?;
        self.require_no_expression_exchange()?;
        check_cancelled(FORMAT, &mut cancelled)?;
        let timeline = self.require_timeline()?;
        let layout = layout::Layout::new(self, timeline)?;
        self.check_interchange_media(
            layout.movies.iter().map(|source| source.layer),
            layout
                .movies
                .iter()
                .filter_map(|source| source.audio.map(|audio| audio.samples as usize * 4))
                .chain(layout.wavs.iter().map(|source| source.bytes.len())),
            FORMAT,
            &mut cancelled,
        )?;
        let mut zip = PackageWriter::new(FORMAT);
        zip.file("timeline.fcpxml", layout.xml()?.as_bytes())?;
        for (index, source) in layout.movies.iter().enumerate() {
            check_cancelled(FORMAT, &mut cancelled)?;
            let full = self.interchange_full_sequence(source.layer, timeline)?;
            let movie = if let Some(sound) = source.audio {
                let wav = self.full_audio_source_pcm(sound.digest, || {
                    check_cancelled(FORMAT, &mut cancelled)
                })?;
                let pcm = wav
                    .get(44..)
                    .filter(|bytes| bytes.len() == sound.samples as usize * 4)
                    .ok_or("FCPXML paired soundtrack has an unexpected PCM16 size")?;
                full.render_mov_with_full_audio(
                    INTERCHANGE_JPEG_QUALITY,
                    layout.sample_rate,
                    pcm,
                    &mut cancelled,
                )
            } else {
                full.render_mov_cancellable(
                    AnimationOptions::default(),
                    INTERCHANGE_JPEG_QUALITY,
                    false,
                    &mut cancelled,
                )
            }
            .map_err(|error| {
                format!("cannot export FCPXML picture source {}: {error}", index + 1)
            })?;
            check_cancelled(FORMAT, &mut cancelled)?;
            zip.file(&video_path(index), &movie)?;
        }
        for (index, source) in layout.wavs.iter().enumerate() {
            check_cancelled(FORMAT, &mut cancelled)?;
            zip.file(&audio_path(index), source.bytes)?;
        }
        let bytes = zip.finish()?;
        check_cancelled(FORMAT, &mut cancelled)?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
