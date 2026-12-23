use serde_json::{Value, json};

use crate::{
    Document, SEQUENCE_MAX_PIXELS,
    raster::{DurationPolicy, Raster, layer_footage},
    timeline::{LayerSpan, Timeline},
};

impl Document {
    pub(crate) fn retime_clip(
        &mut self,
        id: &str,
        rate: f64,
        reverse: bool,
        ripple: bool,
        preserve_pitch: bool,
        duration: Option<DurationPolicy>,
    ) -> Result<(), String> {
        let id = self.resolve_selection(id)?;
        let index = self.unlocked_index(id)?;
        self.require_timeline()?;
        let layer = &self.layers[index];
        let span = layer
            .span
            .ok_or("clip speed requires a timed picture sequence")?;
        if let Some(footage) = layer_footage(layer) {
            if preserve_pitch || duration.is_some() {
                return Err(
                    "linked footage accepts --rate, --reverse and --ripple only: it has no duration or pitch setting"
                        .into(),
                );
            }
            if footage.rate == rate && footage.reverse == reverse {
                return Ok(());
            }
            let (conformed, frames) = footage.retimed(span, rate, reverse)?;
            let new = self.retimed_span(id, span, frames, ripple)?;
            return self.apply_retime(index, new, ripple, |raster| {
                raster.footage = Some(conformed);
            });
        }
        let old = layer
            .raster
            .as_ref()
            .and_then(|raster| raster.sequence.as_ref())
            .ok_or("clip speed requires a movie or PNG image sequence")?;
        if old.frame_hold.is_some() {
            return Err("Disable the frame hold before changing clip speed".into());
        }
        if preserve_pitch && !self.has_linked_audio(id) {
            return Err("preserving pitch requires a linked soundtrack".into());
        }
        let duration = duration.unwrap_or_else(|| {
            old.retime
                .as_ref()
                .map_or(DurationPolicy::RoundUp, |playback| playback.duration)
        });
        if old.retime.as_ref().map_or(
            rate == 100.0 && !reverse && !preserve_pitch && duration == DurationPolicy::RoundUp,
            |playback| {
                playback.rate() == rate
                    && playback.reverse == reverse
                    && playback.preserve_pitch == preserve_pitch
                    && playback.duration == duration
            },
        ) {
            return Ok(());
        }
        let conformed = old.retimed(span, rate, reverse, preserve_pitch, duration)?;
        let pixels = layer
            .raster
            .as_ref()
            .expect("validated sequence layer")
            .pixels();
        if pixels * conformed.frames.len() as u64 > SEQUENCE_MAX_PIXELS {
            return Err("retimed PNG sequence exceeds the decoded-pixel limit".into());
        }
        let new = self.retimed_span(id, span, conformed.frames.len() as u32, ripple)?;
        self.apply_retime(index, new, ripple, |raster| {
            raster.asset.clone_from(&conformed.frames[0]);
            raster.sequence = Some(conformed);
        })
    }

    /// The new span, if the clip has room for it on its lane.
    fn retimed_span(
        &self,
        id: &str,
        span: LayerSpan,
        frames: u32,
        ripple: bool,
    ) -> Result<LayerSpan, String> {
        let end = span
            .start
            .checked_add(frames)
            .ok_or("retimed clip exceeds the frame range")?;
        let new = LayerSpan {
            start: span.start,
            end,
        };
        if !ripple && end > span.end && self.tracks.is_none() {
            let lanes = self.video_lane_items()?;
            let lane = lanes
                .iter()
                .find(|item| item.id == id)
                .ok_or("picture clip is missing from its lane")?
                .lane;
            if lanes.iter().any(|item| {
                item.id != id && item.lane == lane && item.start >= span.end && item.start < end
            }) {
                return Err(
                    "slower speed overlaps the next picture on this lane; move it before retiming"
                        .into(),
                );
            }
        }
        Ok(new)
    }

    fn apply_retime(
        &mut self,
        index: usize,
        new: LayerSpan,
        ripple: bool,
        conform: impl FnOnce(&mut Raster),
    ) -> Result<(), String> {
        let timeline = self.require_timeline()?;
        let span = self.layers[index].span.ok_or("clip has no span")?;
        let id = self.layers[index].id.clone();
        let plan = if ripple && span.end != new.end {
            let primary = self.cut_track(&id, timeline)?;
            let padding = timeline.frames - self.retime_content_end(timeline)?;
            Some((
                self.plan_retime_ripple(&primary, new.end, timeline)?,
                padding,
            ))
        } else {
            None
        };
        let layer = &mut self.layers[index];
        conform(layer.raster.as_mut().expect("timed picture layer"));
        layer.span = Some(new);
        self.conform_linked_clip_audio(index)?;
        if let Some((plan, padding)) = plan {
            self.apply_cut_plan(plan)?;
            let provisional = self.require_timeline()?;
            let frames = self.retime_content_end(provisional)? + padding;
            self.set_timeline(Timeline { frames, ..timeline })?;
        } else if new.end > timeline.frames {
            self.set_timeline(Timeline {
                frames: new.end,
                ..timeline
            })?;
        }
        Ok(())
    }

    fn retime_content_end(&self, timeline: Timeline) -> Result<u32, String> {
        let picture = self
            .layers
            .iter()
            .map(|layer| {
                let span = layer.span.map_or(0, |span| span.end);
                let key = layer.keyframe_extent().map_or(0, |(_, last)| last + 1);
                span.max(key)
            })
            .max()
            .unwrap_or(0);
        let sound = if self.audio.is_some() {
            self.audio_lane_items(&self.video_lane_items()?, timeline.fps)?
                .into_iter()
                .filter(|clip| clip.start < timeline.frames)
                .map(|clip| clip.end.min(timeline.frames))
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        Ok(picture.max(sound).min(timeline.frames))
    }

    pub(super) fn preview_retime(
        &self,
        id: &str,
        rate: f64,
        reverse: bool,
        ripple: bool,
        preserve_pitch: bool,
        duration: Option<DurationPolicy>,
    ) -> Result<Value, String> {
        let id = self.resolve_selection(id)?;
        let mut candidate = self.clone();
        candidate.retime_clip(id, rate, reverse, ripple, preserve_pitch, duration)?;
        candidate.reconcile_saved_tracks()?;
        candidate.validate_document(true)?;
        let before = self.video_lanes()?;
        let after = candidate.video_lanes()?;
        let mut picture = timeline_changes(
            &before["video"],
            &after["video"],
            |clip| json!({"start":clip["start"],"end":clip["end"],"playback":clip["playback"]}),
            |_| false,
        );
        picture.sort_by_key(|item| item["id"].as_str() != Some(id));
        let primary_changed = picture
            .first()
            .is_some_and(|item| item["id"].as_str() == Some(id));
        let audio = timeline_changes(
            &before["audio"],
            &after["audio"],
            |clip| {
                json!({
                    "start":clip["sample_start"],"end":clip["sample_end"],"offset":clip["offset"],
                    "linked_layer":clip["linked_layer"]
                })
            },
            |clip| primary_changed && clip["linked_layer"].as_str() == Some(id),
        );
        let mut preview = json!({
            "op":"retime_clip","id":id,"rate":rate,"reverse":reverse,"ripple":ripple,
            "preserve_pitch":preserve_pitch,
            "timeline":{"before":before["frames"],"after":after["frames"]},
            "layers":picture,"audio":audio
        });
        let clip = after["video"]
            .as_array()
            .and_then(|items| items.iter().find(|clip| clip["id"] == id));
        if let Some(timing) = clip.and_then(|clip| clip["playback"].get("timing")) {
            preview["duration"] = json!(DurationPolicy::WholeFrames);
            preview["timing"] = timing.clone();
            if let Some(sound) = after["audio"]
                .as_array()
                .and_then(|items| items.iter().find(|clip| clip["linked_layer"] == id))
            {
                let first = sound["sample_start"].as_u64().expect("audio sample start");
                let end = sound["sample_end"].as_u64().expect("audio sample end");
                preview["timing"]["audio_samples"] = json!(end - first);
            }
        }
        Ok(preview)
    }
}

fn timeline_changes(
    before: &Value,
    after: &Value,
    position: impl Fn(&Value) -> Value,
    include: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    // Both projections are of the same clip IDs. A ripple only changes timing.
    let by_id = before
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| (item["id"].as_str().expect("timeline clip ID"), item))
        .collect::<std::collections::HashMap<_, _>>();
    after
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item["id"].as_str()?;
            let prior = position(by_id.get(id)?);
            let current = position(item);
            (prior != current || include(item))
                .then(|| json!({"id":id,"before":prior,"after":current}))
        })
        .collect()
}
