//! Program-frame picture shared by the caption and graphics previews.

use std::collections::BTreeMap;

use crate::{
    CodecTools, Document,
    codecs::episode::{DissolveChunk, EpisodeSource},
    recordings::{RecordingRoot, RecordingTime},
};

use super::EpisodeResolution;

pub(super) struct EpisodePicture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Document {
    pub(super) fn episode_preview_picture(
        &self,
        root: &RecordingRoot,
        program: &EpisodeResolution,
        frame: u32,
        recording: &str,
        source_time: u64,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<EpisodePicture, String> {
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
        if [self.width, self.height]
            .iter()
            .any(|side| !(2.0..=7680.0).contains(side) || side % 2.0 != 0.0)
            || self.width * self.height > 33_554_432.0
        {
            return Err("Dissolve preview requires supported even project dimensions".into());
        }
        let size = [self.width as u32, self.height as u32];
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
