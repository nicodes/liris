use serde_json::{Value, json};

use super::{Clip, Document, Layer, LayerSpan, Timing, project};

pub(crate) struct ThroughAudio {
    left: usize,
    right: usize,
    joined: Clip,
}

impl Document {
    pub(crate) fn plan_through_audio(
        &self,
        left: &Layer,
        right: &Layer,
        span: LayerSpan,
    ) -> Result<Option<ThroughAudio>, String> {
        let Some(audio) = &self.audio else {
            return Ok(None);
        };
        let (a, b) = match (audio.linked_index(&left.id), audio.linked_index(&right.id)) {
            (None, None) => return Ok(None),
            (Some(a), Some(b)) => (a, b),
            _ => return Err("Only one picture clip has linked sound".into()),
        };
        let (first, second) = (&audio.clips[a], &audio.clips[b]);
        first.require_unlocked()?;
        second.require_unlocked()?;
        if a.abs_diff(b) != 1
            || self.saved_audio_track_for(&first.id) != self.saved_audio_track_for(&second.id)
        {
            return Err(
                "Linked sound must be consecutive in mix order on the same audio track".into(),
            );
        }
        if first.end() != second.start || first.offset + first.length != second.offset {
            return Err(
                "Linked sound does not touch in both timeline time and source samples".into(),
            );
        }
        if first.fade_out.is_some() || second.fade_in.is_some() {
            return Err("Linked sound has a fade at the join".into());
        }

        // Compare all persisted mix and source properties, including recorder calibration.
        let mut matching = second.clone();
        matching.id.clone_from(&first.id);
        matching.linked_layer.clone_from(&first.linked_layer);
        matching.start = first.start;
        matching.offset = first.offset;
        matching.length = first.length;
        matching.fade_in = first.fade_in;
        matching.fade_out = first.fade_out;
        if serde_json::to_vec(&matching).map_err(|error| error.to_string())?
            != serde_json::to_vec(first).map_err(|error| error.to_string())?
        {
            return Err(
                "Linked sound has distinct source, gain, metadata or sync calibration".into(),
            );
        }
        let mut joined = first.clone();
        joined.length = first
            .length
            .checked_add(second.length)
            .ok_or("Joined sound exceeds the sample limit")?;
        joined.fade_out = second.fade_out;
        let timeline = self.require_timeline()?;
        let timing = project(&joined, left, span, None, timeline.fps, audio.sample_rate)?;
        if timing != Timing::of(&joined) {
            return Err(
                "Joining would re-round the linked sound clock or change sample coverage".into(),
            );
        }
        joined.validate()?;
        Ok(Some(ThroughAudio {
            left: a,
            right: b,
            joined,
        }))
    }

    pub(crate) fn through_audio_report(&self, plan: &ThroughAudio) -> Value {
        let audio = self
            .audio
            .as_ref()
            .expect("through audio plan has an audio session");
        json!({
            "sample_rate":audio.sample_rate,
            "keep":plan.joined.id,
            "remove":audio.clips[plan.right].id,
            "before":[Timing::of(&audio.clips[plan.left]),Timing::of(&audio.clips[plan.right])],
            "after":Timing::of(&plan.joined),
            "preserves_outer_fades":true,
        })
    }

    pub(crate) fn apply_through_audio(&mut self, plan: ThroughAudio) {
        let audio = self
            .audio
            .as_mut()
            .expect("through audio plan has an audio session");
        audio.clips[plan.left] = plan.joined;
        audio.clips.remove(plan.right);
    }
}
