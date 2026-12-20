//! Program-frame picture shared by the caption and graphics previews.

use std::collections::BTreeMap;

use crate::{
    CodecTools, Document,
    codecs::episode::{DissolveChunk, EpisodeSource},
    recordings::{RecordingRoot, RecordingTime},
};

use super::{
    EpisodeEdit, EpisodePictureHold, EpisodeResolution, ResolvedEpisodeClip, picture_source_phase,
};

/// A proposed held picture sampled using the same clock as the episode renderer.
pub struct PictureHoldPreview {
    pub source_recording: String,
    pub requested_source_us_numerator: i128,
    pub requested_source_us_denominator: i128,
    pub png: Vec<u8>,
}

pub(super) struct EpisodePicture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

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
        let picture = candidate.render_hold(
            root,
            &resolution,
            clip,
            clip.start_frame + hold.start_frame,
            cancelled,
        )?;
        Ok(PictureHoldPreview {
            source_recording: clip.clip.source.recording.clone(),
            requested_source_us_numerator: num,
            requested_source_us_denominator: den,
            png: picture.png,
        })
    }

    fn render_hold(
        &self,
        root: &RecordingRoot,
        program: &EpisodeResolution,
        clip: &ResolvedEpisodeClip,
        frame: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<EpisodePicture, String> {
        let size = self.checked_episode_preview_dimensions("Picture hold")?;
        let tools = CodecTools::discover()?;
        let mut source = EpisodeSource::open(
            root,
            self.recording(&clip.clip.source.recording)?,
            &tools,
            cancelled,
        )?;
        let png =
            tools.preview_episode_hold(&mut source, clip, program.clock, frame, size, cancelled)?;
        Ok(EpisodePicture {
            png,
            width: size[0],
            height: size[1],
        })
    }

    fn checked_episode_preview_dimensions(&self, treatment: &str) -> Result<[u32; 2], String> {
        if [self.width, self.height]
            .iter()
            .any(|side| !(2.0..=7680.0).contains(side) || side % 2.0 != 0.0)
            || self.width * self.height > 33_554_432.0
        {
            return Err(format!(
                "{treatment} preview requires supported even project dimensions"
            ));
        }
        Ok([self.width as u32, self.height as u32])
    }

    pub(super) fn episode_preview_picture(
        &self,
        root: &RecordingRoot,
        program: &EpisodeResolution,
        frame: u32,
        recording: &str,
        source_time: u64,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<EpisodePicture, String> {
        if let Some(clip) = program
            .clip_at_frame(frame)
            .filter(|clip| clip.has_held_picture(frame))
        {
            return self.render_hold(root, program, clip, frame, cancelled);
        }
        let Some(dissolve) = program.dissolve_at(frame) else {
            let mut reader = root.preview_reader(self.recording(recording)?)?;
            let picture =
                reader.picture_at(RecordingTime::new(source_time, 1_000_000)?, cancelled)?;
            return Ok(EpisodePicture {
                png: picture.png,
                width: picture.width,
                height: picture.height,
            });
        };
        let size = self.checked_episode_preview_dimensions("Dissolve")?;
        let tools = CodecTools::discover()?;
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
        let png = tools.preview_episode_dissolve(
            &mut sources,
            DissolveChunk {
                dissolve,
                clips: &program.clips,
                clock: program.clock,
                frames: frame..frame + 1,
                size,
            },
            cancelled,
        )?;
        Ok(EpisodePicture {
            png,
            width: size[0],
            height: size[1],
        })
    }
}
