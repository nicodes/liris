use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Document, Layer,
    raster::{Raster, Sequence},
};

/// Replace the pixels of a timed clip using an explicit saved donor layer.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PictureReplacement {
    pub source: String,
    /// Start at the first original source frame unless the caller specifies an ordinal.
    pub source_frame: Option<u32>,
}

/// One of the actual composited first or last output frames.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PictureReplacementView {
    BeforeFirst,
    BeforeLast,
    AfterFirst,
    AfterLast,
}

fn plain_raster(layer: &Layer) -> Result<&Raster, String> {
    let raster = layer.raster.as_ref().filter(|raster|
        !raster.is_smart() && raster.footage.is_none() && raster.mask.is_none() && raster.original.is_none()
    ).ok_or("Choose ordinary saved still or moving picture without Smart Object, linked footage, raster mask or developed original")?;
    if layer.instance.is_some()
        || raster
            .sequence
            .as_ref()
            .is_some_and(|source| source.retime.is_some() || source.frame_hold.is_some())
    {
        return Err(
            "Replacement requires ordinary source speed and no frame hold or composition instance"
                .into(),
        );
    }
    Ok(raster)
}

impl Document {
    /// Read a proposed picture-only replacement without changing the document.
    pub fn preview_picture_replacement(
        &self,
        id: &str,
        edit: &PictureReplacement,
    ) -> Result<Value, String> {
        let mut candidate = self.clone();
        candidate.replace_clip_picture(id, edit)
    }

    /// Read a composited output frame for a reviewed picture replacement.
    pub fn render_picture_replacement(
        &self,
        id: &str,
        edit: &PictureReplacement,
        view: PictureReplacementView,
    ) -> Result<Vec<u8>, String> {
        let id = self.resolve_selection(id)?;
        let mut candidate = self.clone();
        candidate.replace_clip_picture(id, edit)?;
        let span = self.layers[self.layer_index(id)?]
            .span
            .expect("reviewed span");
        let (document, frame) = match view {
            PictureReplacementView::BeforeFirst => (self, span.start),
            PictureReplacementView::BeforeLast => (self, span.end - 1),
            PictureReplacementView::AfterFirst => (&candidate, span.start),
            PictureReplacementView::AfterLast => (&candidate, span.end - 1),
        };
        let evaluated = document.at_frame(frame)?;
        let boards = evaluated.artboards();
        let board = &boards[0];
        let scale = 1.0_f64.min(1280.0 / board.width).min(720.0 / board.height);
        if scale == 1.0 {
            evaluated.render_png(None, 1, None)
        } else {
            evaluated.render_artwork_view_png(&board.id, scale)
        }
    }

    pub(crate) fn replace_clip_picture(
        &mut self,
        id: &str,
        edit: &PictureReplacement,
    ) -> Result<Value, String> {
        let timeline = self.require_timeline()?;
        let id = self.resolve_selection(id)?.to_owned();
        let index = self.unlocked_index(&id)?;
        if id == edit.source {
            return Err("Choose a different saved picture layer as the donor".into());
        }
        for item in [&id, &edit.source] {
            self.require_root_layer(item, "use for picture replacement")?;
            if self
                .multicam
                .as_ref()
                .is_some_and(|program| program.owns_layer(item))
            {
                return Err("Picture replacement cannot use a multicamera angle or program".into());
            }
        }
        let target = &self.layers[index];
        let span = target
            .span
            .ok_or("Choose a target with an explicit timed cut")?;
        span.validate(timeline)?;
        let before = plain_raster(target)?;
        let source = plain_raster(&self.layers[self.layer_index(&edit.source)?])?;
        if u64::from(before.width) * u64::from(source.height)
            != u64::from(before.height) * u64::from(source.width)
        {
            return Err(
                "Use a donor with the same source aspect ratio to preserve the target geometry"
                    .into(),
            );
        }
        let duration = span.end - span.start;
        let source_frame = edit.source_frame.unwrap_or(0);
        let mut replacement = source.clone();
        let (kind, first, last) = if let Some(sequence) = &mut replacement.sequence {
            sequence.start = i64::from(span.start) - i64::from(source_frame);
            sequence.contains(span).map_err(
                |_| "The moving donor has too few frames for the fixed cut at that source frame",
            )?;
            ("moving", source_frame, source_frame + duration - 1)
        } else {
            if source_frame != 0 {
                return Err("A saved still has only source frame zero".into());
            }
            // Keep the old source extent where present, so a linked recorder or
            // subsequent trim still uses the clip's existing source origin.
            let (start, frames) = before.sequence.as_ref().map_or(
                (i64::from(span.start), duration.max(2) as usize),
                |sequence| (sequence.start, sequence.frames.len()),
            );
            if frames > crate::raster::SEQUENCE_MAX_FRAMES
                || replacement.pixels() * frames as u64 > crate::raster::SEQUENCE_MAX_PIXELS
            {
                return Err(
                    "Still replacement exceeds the saved sequence frame or pixel budget".into(),
                );
            }
            replacement.sequence = Some(Sequence {
                start,
                frames: Arc::new(vec![replacement.asset.clone(); frames]),
                retime: None,
                frame_hold: None,
            });
            ("still", 0, 0)
        };
        replacement.sampled_frame = None;
        replacement.validate()?;
        if before.asset == replacement.asset
            && match (&before.sequence, &replacement.sequence) {
                (Some(before), Some(after)) => {
                    before.start == after.start && before.frames == after.frames
                }
                (None, None) => true,
                _ => false,
            }
        {
            return Err("The selected source matches the current saved picture mapping".into());
        }
        let visible = target.visible
            && !self
                .tracks
                .iter()
                .any(|tracks| tracks.disabled_picture_ids().any(|member| member == id));
        let old_window = before.sequence.as_ref().map(|sequence| {
            [
                sequence.index_at(span.start),
                sequence.index_at(span.end - 1),
            ]
        });
        self.layers[index].raster = Some(replacement);
        let audio = self.keep_replaced_picture_audio(&id)?;
        Ok(json!({
            "clip":id,"source":edit.source,"kind":kind,"timeline":[span.start,span.end],
            "before_source_frames":old_window,"source_frames":[first,last],"target_output_enabled":visible,
            "linked_audio":audio,"scope":"Picture only. No source audio is copied. The preview includes all composited layers.",
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::WavPlacement,
        png_render::encode_png,
        raster::{Placement, SequencePlacement},
    };

    fn still(red: u8) -> Vec<u8> {
        encode_png(2, 1, [red, 70, 100, 255].repeat(2)).unwrap()
    }

    fn footage(doc: &mut Document, id: &str, base: u8, start: u32, x: f64) {
        let frames = (0..8)
            .map(|i| (format!("frame-{i}.png"), still(base + i)))
            .collect::<Vec<_>>();
        doc.apply_sequence(SequencePlacement::new(&frames, id, start, x, 0.0).unwrap())
            .unwrap();
    }

    fn fixture() -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":16})])
            .unwrap();
        footage(&mut doc, "shot", 16, 2, 0.0);
        footage(&mut doc, "motion", 64, 6, 4.0);
        doc.apply_raster(Placement::new(&still(251), "card", 4.0, 2.0).unwrap())
            .unwrap();
        let samples = 16_000u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48000, 192000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 4).to_le_bytes());
        for i in 0..samples {
            wav.extend_from_slice(&((i % 257) as i16).to_le_bytes());
            wav.extend_from_slice(&(-((i % 503) as i16)).to_le_bytes());
        }
        doc.apply_wav(WavPlacement::new(&wav, "voice", 4000).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"link","id":"shot","clip":"voice"}),
            json!({"op":"set_span","id":"shot","start":4,"end":9}),
            json!({"op":"set","id":"card","visible":false}),
        ])
        .unwrap();
        doc
    }

    #[test]
    fn still_and_moving_donors_preserve_the_cut_and_exact_sound() {
        let original = fixture();
        let pcm = original.bounce_wav(Some(0), Some(30_000)).unwrap();
        let before = original.inspect();
        let mut saved = original.clone();
        for (source, source_frame, expected, calibrated) in [
            ("card", None, [0, 0], false),
            ("motion", Some(1), [1, 5], true),
        ] {
            let edit = PictureReplacement {
                source: source.into(),
                source_frame,
            };
            let baseline = saved.inspect();
            let review = saved.preview_picture_replacement("shot", &edit).unwrap();
            assert_eq!(review["timeline"], json!([4, 9]));
            assert_eq!(review["source_frames"], json!(expected));
            assert_eq!(
                review["linked_audio"]["source_samples"],
                json!([4000, 14000])
            );
            assert_eq!(review["linked_audio"]["window_recalibrated"], calibrated);
            let first = saved
                .render_picture_replacement("shot", &edit, PictureReplacementView::AfterFirst)
                .unwrap();
            let last = saved
                .render_picture_replacement("shot", &edit, PictureReplacementView::AfterLast)
                .unwrap();
            assert_eq!(baseline, saved.inspect());
            saved
                .edit(&[json!({"op":"replace_clip_picture","id":"shot","replacement":edit})])
                .unwrap();
            assert_eq!(
                saved
                    .at_frame(4)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap(),
                first
            );
            assert_eq!(
                saved
                    .at_frame(8)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap(),
                last
            );
            assert_eq!(
                saved
                    .at_frame(9)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap(),
                original
                    .at_frame(9)
                    .unwrap()
                    .render_png(None, 1, None)
                    .unwrap()
            );
            assert_eq!(before["layers"][1], saved.inspect()["layers"][1]);
            assert_eq!(pcm, saved.bounce_wav(Some(0), Some(30_000)).unwrap());
        }
    }

    #[test]
    fn short_source_and_protected_picture_are_rejected_atomically() {
        let mut doc = fixture();
        let original = doc.inspect();
        let invalid = json!({"op":"replace_clip_picture","id":"shot","replacement":{"source":"motion","source_frame":6}});
        assert!(
            doc.edit(&[invalid])
                .unwrap_err()
                .to_string()
                .contains("too few frames")
        );
        assert_eq!(original, doc.inspect());
        let target = doc.layer_index("shot").unwrap();
        doc.layers[target].locked = true;
        assert!(
            doc.preview_picture_replacement(
                "shot",
                &PictureReplacement {
                    source: "card".into(),
                    source_frame: None
                }
            )
            .unwrap_err()
            .contains("locked")
        );
    }
}
