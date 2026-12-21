use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Document, MAX_CAPTION_CUES};

/// A signed frame edit that stops at the nearest valid boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptionGestureKind {
    Move,
    TrimStart,
    TrimEnd,
}

/// One relative timing operation for explicit cue IDs on a single track.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionGesture {
    pub track: String,
    pub cues: Vec<String>,
    pub action: CaptionGestureKind,
    pub frames: i32,
}

#[derive(Debug, Serialize)]
pub struct CaptionGesturePlan {
    track: String,
    action: CaptionGestureKind,
    requested_frames: i32,
    pub applied_frames: i32,
    minimum_frames: i32,
    maximum_frames: i32,
    cues: Vec<CueTiming>,
}

#[derive(Debug, Serialize)]
struct CueTiming {
    id: String,
    before: [u32; 2],
    after: [u32; 2],
}

impl Document {
    /// Reviews a clamped caption move or trim against the saved frame clock.
    pub fn preview_caption_gesture(
        &self,
        spec: &CaptionGesture,
    ) -> Result<CaptionGesturePlan, String> {
        let timeline = self.require_timeline()?;
        let track = self.caption_track(&spec.track)?;
        if track.locked {
            return Err(format!("caption track {:?} is locked", track.id));
        }
        if spec.cues.is_empty() || spec.cues.len() > MAX_CAPTION_CUES {
            return Err(format!(
                "Select between 1 and {MAX_CAPTION_CUES} caption cues"
            ));
        }
        let ids: HashSet<&str> = spec.cues.iter().map(String::as_str).collect();
        if ids.len() != spec.cues.len() {
            return Err("Caption cue IDs must be distinct".into());
        }
        let selected: Vec<_> = track
            .cues
            .iter()
            .map(|cue| ids.contains(cue.id.as_str()))
            .collect();
        if selected.iter().filter(|&&include| include).count() != ids.len() {
            let id = spec
                .cues
                .iter()
                .find(|id| !track.cues.iter().any(|cue| cue.id == **id))
                .expect("missing cue");
            return Err(format!("unknown caption {id:?} on {}", track.id));
        }
        let moving = spec.action == CaptionGestureKind::Move;
        let mut minimum = -(timeline.frames as i64);
        let mut maximum = i64::from(timeline.frames);
        for (index, cue) in track
            .cues
            .iter()
            .enumerate()
            .filter(|(index, _)| selected[*index])
        {
            let start = i64::from(cue.start);
            let end = i64::from(cue.end);
            let previous = index.checked_sub(1);
            let next = track.cues.get(index + 1);
            let lower = previous.map_or(0, |index| i64::from(track.cues[index].end));
            let upper = next.map_or(i64::from(timeline.frames), |cue| i64::from(cue.start));

            if spec.action != CaptionGestureKind::TrimEnd
                && (!moving || previous.is_none_or(|index| !selected[index]))
            {
                minimum = minimum.max(lower - start);
            }
            if spec.action != CaptionGestureKind::TrimStart
                && (!moving || next.is_none() || !selected[index + 1])
            {
                maximum = maximum.min(upper - end);
            }
            match spec.action {
                CaptionGestureKind::Move => {}
                CaptionGestureKind::TrimStart => maximum = maximum.min(end - start - 1),
                CaptionGestureKind::TrimEnd => minimum = minimum.max(start + 1 - end),
            }
        }
        let applied = i64::from(spec.frames).clamp(minimum, maximum) as i32;
        let cues = track
            .cues
            .iter()
            .zip(selected)
            .filter(|(_, include)| *include)
            .map(|(cue, _)| {
                let start = if spec.action == CaptionGestureKind::TrimEnd {
                    cue.start
                } else {
                    cue.start
                        .checked_add_signed(applied)
                        .expect("clamped caption start")
                };
                let end = if spec.action == CaptionGestureKind::TrimStart {
                    cue.end
                } else {
                    cue.end
                        .checked_add_signed(applied)
                        .expect("clamped caption end")
                };
                CueTiming {
                    id: cue.id.clone(),
                    before: [cue.start, cue.end],
                    after: [start, end],
                }
            })
            .collect();
        Ok(CaptionGesturePlan {
            track: spec.track.clone(),
            action: spec.action,
            requested_frames: spec.frames,
            applied_frames: applied,
            minimum_frames: minimum as i32,
            maximum_frames: maximum as i32,
            cues,
        })
    }

    pub(crate) fn edit_caption_gesture(&mut self, spec: &CaptionGesture) -> Result<(), String> {
        let plan = self.preview_caption_gesture(spec)?;
        if plan.applied_frames == 0 {
            return Ok(());
        }
        let track = self.caption_track_mut(&spec.track)?;
        let mut planned = plan.cues.iter().peekable();
        for cue in &mut track.cues {
            if planned.peek().is_some_and(|timing| timing.id == cue.id) {
                let timing = planned.next().expect("matching cue plan");
                [cue.start, cue.end] = timing.after;
            }
        }
        self.validate_captions()
    }
}
