use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AUDIO_MAX_END, Clip, Document, Layer, LayerSpan, Timing};
use crate::timeline::{MAX_TIMELINE_FRAMES, frame_sample};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::audio) struct WindowLink {
    picture_frame: u32,
    audio_sample: u32,
    phase_frame: u32,
}

impl WindowLink {
    pub(in crate::audio) fn validate_clip(self, clip: &Clip) -> Result<(), String> {
        if clip.linked_layer.is_none()
            || clip.retime_source.is_some()
            || self.audio_sample >= clip.source_frames
            || self.phase_frame >= MAX_TIMELINE_FRAMES
        {
            return Err("Invalid linked audio window anchor".into());
        }
        Ok(())
    }

    pub(super) fn project(
        self,
        clip: &Clip,
        layer: &Layer,
        span: LayerSpan,
        origin: Option<i64>,
        fps: f64,
        rate: u32,
    ) -> Result<Timing, String> {
        let sequence = layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .ok_or("Linking windows requires a timed picture sequence")?;
        if sequence.retime.is_some() {
            return Err("Unlink the recorder window before retiming the picture".into());
        }
        let origin = origin.unwrap_or(sequence.start);
        let limit = origin
            .checked_add(sequence.frames.len() as i64)
            .ok_or("Linked picture source range overflows")?;
        if span.start >= span.end
            || i64::from(span.start) < origin
            || i64::from(span.end) > limit
            || self.picture_frame as usize >= sequence.frames.len()
        {
            return Err("Linked picture window exceeds the sequence source".into());
        }

        let picture_anchor = i64::from(self.picture_frame);
        let phase = i64::from(self.phase_frame);
        let at = |frame| frame_sample(frame, rate, fps).floor() as i64;
        let anchor_time = origin + picture_anchor;
        // Keep the calibration phase for source intervals. Re-rounding each
        // moved span at its new phase would add or drop samples at some rates.
        let relative = |frame| at(phase + i64::from(frame) - anchor_time) - at(phase);
        let start_delta = relative(span.start);
        let end_delta = relative(span.end);
        let start = at(anchor_time) + start_delta;
        let offset = i64::from(self.audio_sample) + start_delta;
        let length = end_delta - start_delta;
        if offset < 0 || offset + length > i64::from(clip.source_frames) {
            return Err("Linked edit exceeds the available recorder source window".into());
        }
        if start < 0 || length <= 0 || start + length > i64::from(AUDIO_MAX_END) {
            return Err("Linked edit exceeds valid timeline sample bounds".into());
        }
        Ok(Timing {
            start: start as u32,
            offset: offset as u32,
            length: length as u32,
        })
    }
}

struct WindowPlan {
    clip: Clip,
    index: usize,
    report: Value,
}

impl Document {
    fn plan_audio_window_link(&self, id: &str, clip_id: &str) -> Result<WindowPlan, String> {
        self.require_root_layer(id, "link recorder windows to")?;
        let layer = &self.layers[self.unlocked_index(id)?];
        let span = layer
            .span
            .ok_or("Linking windows requires a timed picture sequence")?;
        let sequence = layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .ok_or("Linking windows requires a timed picture sequence")?;
        let timeline = self.require_timeline()?;
        let audio = self
            .audio
            .as_ref()
            .ok_or("The project has no audio clips")?;
        let index = audio.clip_index(clip_id)?;
        let clip = &audio.clips[index];
        clip.require_unlocked()?;
        if clip.linked_layer.is_some() || audio.linked_index(id).is_some() {
            return Err("The picture or recorder already has a link. Unlink it first.".into());
        }
        if clip.retime_source.is_some() {
            return Err("Use an original recorder source to link aligned windows".into());
        }
        let source_frame = sequence
            .index_at(span.start)
            .ok_or("Picture start is outside the source")? as u32;
        let anchor = WindowLink {
            picture_frame: source_frame,
            audio_sample: clip.offset,
            phase_frame: span.start,
        };
        let timing = anchor.project(clip, layer, span, None, timeline.fps, audio.sample_rate)?;
        if timing != Timing::of(clip) {
            return Err(format!(
                "Align the active recorder to samples {}..{} on the timeline before linking. Its source offset can differ from picture.",
                timing.start,
                timing.start + timing.length,
            ));
        }
        let mut linked_clip = clip.clone();
        linked_clip.linked_layer = Some(id.to_owned());
        linked_clip.window_link = Some(anchor);
        linked_clip.validate()?;
        Ok(WindowPlan {
            clip: linked_clip,
            index,
            report: json!({
                "picture":id, "audio":clip_id, "timeline_frames":[span.start,span.end],
                "picture_source_frames":[source_frame,source_frame+span.end-span.start],
                "picture_total_frames":sequence.frames.len(),
                "timeline_samples":[clip.start,clip.end()],
                "recorder_source_samples":[clip.offset,clip.offset+clip.length],
                "recorder_total_samples":clip.source_frames,
                "sample_rate":audio.sample_rate,"fps":timeline.fps,
                "fractional_phase":"A fixed calibration phase preserves exact source samples; moved frame boundaries can differ by at most one sample.",
            }),
        })
    }

    /// Reviews an exact active-window link without changing either clip.
    pub fn preview_audio_window_link(&self, id: &str, clip_id: &str) -> Result<Value, String> {
        Ok(self.plan_audio_window_link(id, clip_id)?.report)
    }

    pub(crate) fn link_audio_windows(&mut self, id: &str, clip_id: &str) -> Result<(), String> {
        let plan = self.plan_audio_window_link(id, clip_id)?;
        self.audio_mut()?.clips[plan.index] = plan.clip;
        Ok(())
    }

    pub(crate) fn has_window_audio_links(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| audio.clips.iter().any(|clip| clip.window_link.is_some()))
    }
}

impl Document {
    /// Preserve the complete stored PCM window after changing only the picture raster.
    pub(crate) fn keep_replaced_picture_audio(
        &mut self,
        id: &str,
    ) -> Result<Option<Value>, String> {
        let Some(audio) = &self.audio else {
            return Ok(None);
        };
        let Some(index) = audio.linked_index(id) else {
            return Ok(None);
        };
        let clip = &audio.clips[index];
        let layer = &self.layers[self.layer_index(id)?];
        let span = layer.span.ok_or("Replacement picture needs a timed span")?;
        let sequence = layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .ok_or("Linked replacement needs a timed source")?;
        let fps = self.require_timeline()?.fps;
        let rate = audio.sample_rate;
        let stored = Timing::of(clip);
        let calibrated = if super::project(clip, layer, span, None, fps, rate)
            .is_ok_and(|value| value == stored)
        {
            None
        } else {
            clip.require_unlocked()?;
            let picture_frame = sequence
                .index_at(span.start)
                .ok_or("Replacement picture start is outside its source")?
                as u32;
            let anchor = WindowLink {
                picture_frame,
                audio_sample: clip.offset,
                phase_frame: span.start,
            };
            anchor.validate_clip(clip)?;
            if !anchor
                .project(clip, layer, span, None, fps, rate)
                .is_ok_and(|value| value == stored)
            {
                return Err("Replacement cannot keep the exact linked audio window. Choose a compatible source window or unlink the recorder first.".into());
            }
            Some(anchor)
        };
        let review = json!({"id":clip.id,"timeline_samples":[stored.start,stored.start + stored.length],
            "source_samples":[stored.offset,stored.offset + stored.length],"sample_rate":rate,
            "window_recalibrated":calibrated.is_some()});
        if let Some(anchor) = calibrated {
            self.audio_mut()?.clips[index].window_link = Some(anchor);
        }
        Ok(Some(review))
    }
}
