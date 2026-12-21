use serde::{Deserialize, Serialize};

use super::{LayerSpan, layer_sequence};
use crate::{Document, Layer, raster::Sequence};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "at", rename_all = "kebab-case", deny_unknown_fields)]
pub enum VideoFrameHold {
    First,
    Last,
    Timeline { frame: u32 },
    Source { frame: u32 },
    Off,
}

#[derive(Debug, Serialize)]
pub struct VideoFrameHoldReview {
    pub id: String,
    pub start: u32,
    pub end: u32,
    pub first_source_frame: u32,
    pub last_source_frame: u32,
    pub source_frames: usize,
    pub enabled: bool,
    pub previous_hold: Option<u32>,
    pub source_frame: u32,
    pub sample_asset: String,
    pub linked_audio: Option<VideoFrameHoldAudio>,
}

#[derive(Debug, Serialize)]
pub struct VideoFrameHoldAudio {
    pub id: String,
    pub start_sample: u32,
    pub end_sample: u32,
    pub source_offset: u32,
}

impl Document {
    pub fn read_frame_hold(&self, id: &str) -> Result<VideoFrameHoldReview, String> {
        self.frame_hold_review(id, None)
    }

    pub fn preview_frame_hold(
        &self,
        id: &str,
        hold: VideoFrameHold,
    ) -> Result<VideoFrameHoldReview, String> {
        self.frame_hold_review(id, Some(hold))
    }

    pub(crate) fn set_frame_hold(&mut self, id: &str, hold: VideoFrameHold) -> Result<(), String> {
        let review = self.preview_frame_hold(id, hold)?;
        let index = self.unlocked_index(&review.id)?;
        self.layers[index]
            .raster
            .as_mut()
            .and_then(|raster| raster.sequence.as_mut())
            .expect("validated frame hold sequence")
            .frame_hold = review.enabled.then_some(review.source_frame);
        Ok(())
    }

    fn frame_hold_review(
        &self,
        id: &str,
        hold: Option<VideoFrameHold>,
    ) -> Result<VideoFrameHoldReview, String> {
        let id = self.resolve_selection(id)?;
        let layer = self
            .layers
            .iter()
            .find(|layer| layer.id == id)
            .ok_or("Choose a picture layer")?;
        let timeline = self.require_timeline()?;
        let (span, sequence) = footage(layer)?;
        span.validate(timeline)?;
        if self
            .multicam
            .as_ref()
            .is_some_and(|program| program.owns_layer(id))
        {
            return Err("Frame hold cannot edit a multicam camera or program".into());
        }
        if hold.is_some() {
            self.unlocked_index(id)?;
        }
        let source_at = |frame| {
            sequence
                .index_at(frame)
                .map(|index| index as u32)
                .ok_or("Frame is outside the stored sequence")
        };
        let first = source_at(span.start)?;
        let last = source_at(span.end - 1)?;
        let selected = match hold {
            None => sequence.frame_hold,
            Some(VideoFrameHold::First) => Some(first),
            Some(VideoFrameHold::Last) => Some(last),
            Some(VideoFrameHold::Timeline { frame }) if span.contains(frame) => {
                Some(source_at(frame)?)
            }
            Some(VideoFrameHold::Timeline { .. }) => {
                return Err(
                    "Choose an absolute timeline frame within the clip's visible span".into(),
                );
            }
            Some(VideoFrameHold::Source { frame }) if (frame as usize) < sequence.frames.len() => {
                Some(frame)
            }
            Some(VideoFrameHold::Source { .. }) => {
                return Err("Choose a zero-based frame within the stored source sequence".into());
            }
            Some(VideoFrameHold::Off) => None,
        };
        if hold.is_some() && selected == sequence.frame_hold {
            return Err("The selected frame hold already matches the clip".into());
        }
        let source_frame = selected.unwrap_or(first);
        let sample_asset = sequence.frames[source_frame as usize].clone();
        self.asset_png(&sample_asset)
            .ok_or("Missing stored frame hold picture")?;
        let linked_audio = if self.has_linked_audio(id) {
            let video = self.video_lane_items()?;
            self.audio_lane_items(&video, timeline.fps)?
                .into_iter()
                .find(|clip| clip.linked_layer == Some(id))
                .map(|clip| VideoFrameHoldAudio {
                    id: clip.id.into(),
                    start_sample: clip.sample_start,
                    end_sample: clip.sample_end,
                    source_offset: clip.offset,
                })
        } else {
            None
        };
        Ok(VideoFrameHoldReview {
            id: id.into(),
            start: span.start,
            end: span.end,
            first_source_frame: first,
            last_source_frame: last,
            source_frames: sequence.frames.len(),
            enabled: selected.is_some(),
            previous_hold: sequence.frame_hold,
            source_frame,
            sample_asset,
            linked_audio,
        })
    }
}

fn footage(layer: &Layer) -> Result<(LayerSpan, &Sequence), String> {
    let span = layer
        .span
        .ok_or("Frame hold requires a timed picture sequence")?;
    let sequence =
        layer_sequence(layer).ok_or("Frame hold requires stored PNG or imported movie frames")?;
    if sequence.retime.is_some() {
        return Err("Frame hold requires ordinary speed; reset the clip's retime first".into());
    }
    Ok((span, sequence))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

    fn fixture() -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":14})])
            .unwrap();
        let frames = (0..8)
            .map(|index| {
                (
                    format!("take-{index}.png"),
                    encode_png(2, 1, vec![20 + index, 40, 70, 255, 90, 110, 130, 255]).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        doc.apply_sequence(SequencePlacement::new(&frames, "shot", 2, 0.0, 0.0).unwrap())
            .unwrap();
        let samples = 16_000u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 4).to_le_bytes());
        wav.resize(44 + samples as usize * 4, 0);
        wav[16_044..16_046].copy_from_slice(&105i16.to_le_bytes());
        doc.apply_wav(WavPlacement::new(&wav, "tone", 4000).unwrap())
            .unwrap();
        doc.edit(&[json!({"op":"link","id":"shot","clip":"tone"})])
            .unwrap();
        doc.edit(&[json!({"op":"set_span","id":"shot","start":4,"end":9})])
            .unwrap();
        doc
    }

    fn sampled(doc: &Document, frame: u32) -> String {
        doc.sample_frame(frame).unwrap()["layers"][0]["raster"]["frame_asset"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn entire_hold_uses_one_exact_original_picture_and_keeps_linked_audio() {
        let mut doc = fixture();
        let original = doc.inspect();
        let sound = doc.bounce_wav(Some(0), Some(28_000)).unwrap();
        let expected = [4, 5, 6, 7, 8].map(|frame| sampled(&doc, frame));
        let review = doc
            .preview_frame_hold("shot", VideoFrameHold::Last)
            .unwrap();
        assert_eq!(review.source_frame, 6);
        assert_eq!(review.sample_asset, expected[4]);
        assert_eq!(doc.inspect(), original);
        assert_eq!(
            doc.preview_frame_hold("shot", VideoFrameHold::Timeline { frame: 7 })
                .unwrap()
                .source_frame,
            5
        );
        assert_eq!(
            doc.preview_frame_hold("shot", VideoFrameHold::Source { frame: 1 })
                .unwrap()
                .source_frame,
            1
        );
        assert!(
            doc.preview_frame_hold("shot", VideoFrameHold::Timeline { frame: 9 })
                .is_err()
        );

        doc.edit(&[json!({"op":"set_frame_hold","id":"shot","hold":{"at":"last"}})])
            .unwrap();
        for timeline in 4..9 {
            assert_eq!(sampled(&doc, timeline), expected[4]);
        }
        assert_eq!(doc.bounce_wav(Some(0), Some(28_000)).unwrap(), sound);
        assert_eq!(
            doc.inspect()["layers"][0]["span"],
            original["layers"][0]["span"]
        );
        assert_eq!(
            doc.inspect()["layers"][0]["raster"]["sequence"]["frames"],
            original["layers"][0]["raster"]["sequence"]["frames"]
        );
        let stored = serde_json::to_value(&doc).unwrap();
        let mut reopened: Document = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(sampled(&reopened, 5), expected[4]);
        let mut invalid = stored;
        invalid["layers"][0]["raster"]["sequence"]["frame_hold"] = json!(999);
        assert!(serde_json::from_value::<Document>(invalid).is_err());
        reopened
            .edit(&[json!({"op":"set_frame_hold","id":"shot","hold":{"at":"off"}})])
            .unwrap();
        assert_eq!(
            [4, 5, 6, 7, 8].map(|frame| sampled(&reopened, frame)),
            expected
        );
        assert_eq!(reopened.bounce_wav(Some(0), Some(28_000)).unwrap(), sound);
    }

    #[test]
    fn held_sources_survive_move_and_trim_and_guard_unsupported_edits() {
        let mut doc = fixture();
        doc.set_frame_hold("shot", VideoFrameHold::Source { frame: 1 })
            .unwrap();
        let fixed = sampled(&doc, 4);
        let retime = json!({"op":"retime_clip","id":"shot","rate":50});
        assert!(
            doc.edit(&[retime])
                .unwrap_err()
                .contains("Disable the frame hold")
        );
        // Exchange shape checks come after the frame-hold detection.
        assert!(
            doc.interchange_layers(doc.require_timeline().unwrap(), "OTIO")
                .err()
                .unwrap()
                .contains("frame hold")
        );
        doc.edit(&[json!({"op":"move_span","id":"shot","start":6})])
            .unwrap();
        assert_eq!(sampled(&doc, 9), fixed);
        doc.edit(&[json!({"op":"set_span","id":"shot","start":7,"end":10})])
            .unwrap();
        assert_eq!(sampled(&doc, 7), fixed);
    }
}
