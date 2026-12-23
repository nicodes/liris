//! Program-frame picture shared by the caption and graphics previews.

use std::collections::BTreeMap;

use crate::{
    CodecTools, Document,
    codecs::episode::{DissolveChunk, EpisodeSource},
    recordings::RecordingRoot,
};

use super::{EpisodeEdit, EpisodePictureHold, EpisodeResolution, picture_source_phase};

/// A proposed held picture sampled using the same clock as the episode renderer.
pub struct PictureHoldPreview {
    pub source_recording: String,
    pub requested_source_us_numerator: i128,
    pub requested_source_us_denominator: i128,
    pub png: Vec<u8>,
}

const MAX_SIDE: u32 = 7680;

impl Document {
    /// Checks a proposed hold and decodes its picture without saving the draft.
    pub fn preview_episode_picture_hold(
        &self,
        root: &RecordingRoot,
        revision: u64,
        id: &str,
        hold: EpisodePictureHold,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<PictureHoldPreview, String> {
        let mut candidate = self.clone();
        if self
            .episode_draft()
            .and_then(|draft| draft.choices.iter().find(|choice| choice.clip.id == id))
            .is_none_or(|choice| choice.clip.picture_hold != Some(hold))
        {
            candidate.edit_episode(
                EpisodeEdit::SetPictureHold {
                    id: id.into(),
                    hold: Some(hold),
                },
                revision,
                revision,
            )?;
        } else if self
            .episode_draft()
            .is_some_and(|draft| draft.reviewed_revision != revision)
        {
            return Err("Review the episode draft against the current revision before previewing a picture hold".into());
        }
        let resolution = candidate
            .resolve_episode_draft()?
            .ok_or("Save an episode draft first")?;
        let clip = resolution
            .clips
            .iter()
            .find(|clip| clip.clip.id == id)
            .ok_or("Include the shot before previewing its picture hold")?;
        let (num, den) = picture_source_phase(
            clip,
            resolution.clock,
            clip.start_frame + hold.picture_frame,
            0,
        )?;
        let png = candidate.episode_preview_picture(
            root,
            &resolution,
            clip.start_frame + hold.start_frame,
            candidate.episode_preview_size()?,
            cancelled,
        )?;
        Ok(PictureHoldPreview {
            source_recording: clip.clip.source.recording.clone(),
            requested_source_us_numerator: num,
            requested_source_us_denominator: den,
            png,
        })
    }

    /// The size of the project, for a preview without its own size.
    pub fn episode_preview_size(&self) -> Result<[u32; 2], String> {
        let whole = |side: f64| {
            (side.fract() == 0.0 && (2.0..=f64::from(MAX_SIDE)).contains(&side))
                .then_some(side as u32)
        };
        whole(self.width)
            .zip(whole(self.height))
            .map(|(width, height)| [width, height])
            .ok_or_else(|| "An episode preview requires a project of supported size".into())
    }

    /// Renders one picture of the movie as PNG, with the sampling, framing and
    /// pixel values of the exported movie.
    pub(super) fn episode_preview_picture(
        &self,
        root: &RecordingRoot,
        program: &EpisodeResolution,
        frame: u32,
        size: [u32; 2],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if size
            .iter()
            .any(|side| !(2..=MAX_SIDE).contains(side) || side % 2 != 0)
            || u64::from(size[0]) * u64::from(size[1]) > 33_554_432
        {
            return Err(format!(
                "A picture of the movie needs an even width and height from 2 to {MAX_SIDE}; {}x{} is not supported",
                size[0], size[1]
            ));
        }
        let tools = CodecTools::discover()?;
        let Some(dissolve) = program.dissolve_at(frame) else {
            let clip = program
                .clip_at_frame(frame)
                .ok_or("Choose a frame inside the approved episode")?;
            let mut source = EpisodeSource::open(
                root,
                self.recording(&clip.clip.source.recording)?,
                &tools,
                cancelled,
            )?;
            return tools.preview_episode_picture(
                &mut source,
                clip,
                program.clock,
                frame,
                size,
                cancelled,
            );
        };
        let mut sources = BTreeMap::new();
        for clip in &program.clips[dissolve.outgoing_index..=dissolve.outgoing_index + 1] {
            let id = &clip.clip.source.recording;
            if !sources.contains_key(id) {
                sources.insert(
                    id.clone(),
                    EpisodeSource::open(root, self.recording(id)?, &tools, cancelled)?,
                );
            }
        }
        tools.preview_episode_dissolve(
            &mut sources,
            DissolveChunk {
                dissolve,
                clips: &program.clips,
                clock: program.clock,
                frames: frame..frame + 1,
                size,
                draft: false,
            },
            cancelled,
        )
    }
}
