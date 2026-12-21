use serde::Deserialize;
use serde_json::{Value, json};

use super::{Document, LayerSpan, layer_sequence};
use crate::{Layer, audio::ThroughAudio, timeline::saved_tracks::TrackKind};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JoinThroughEdit {
    pub left: String,
    pub right: String,
}

struct JoinPlan {
    left: usize,
    span: LayerSpan,
    audio: Option<ThroughAudio>,
    report: Value,
}

fn touching<'a>(
    first: &'a Layer,
    second: &Layer,
) -> Option<(&'a crate::raster::Sequence, LayerSpan, LayerSpan)> {
    let (a, b) = (first.span?, second.span?);
    let (source, next) = (layer_sequence(first)?, layer_sequence(second)?);
    (a.end == b.start && source.start == next.start && source.frames == next.frames)
        .then_some((source, a, b))
}

impl Document {
    /// Finds stack-adjacent, continuous footage cuts and explains any join blockers.
    pub fn read_through_edits(&self) -> Result<Value, String> {
        self.require_timeline()?;
        let mut candidates = Vec::new();
        for pair in self.layers.windows(2) {
            for (first, second) in [(&pair[0], &pair[1]), (&pair[1], &pair[0])] {
                let Some((_, a, _)) = touching(first, second) else {
                    continue;
                };
                let result = self.plan_join_through(&first.id, &second.id);
                candidates.push(match result {
                    Ok(plan) => json!({"left":first.id,"right":second.id,"frame":a.end,"joinable":true,"plan":plan.report}),
                    Err(reason) => json!({"left":first.id,"right":second.id,"frame":a.end,"joinable":false,"reason":reason}),
                });
            }
        }
        candidates.sort_by_key(|row| row["frame"].as_u64());
        Ok(json!({"candidates":candidates}))
    }

    /// Previews one lossless join without editing the document.
    pub fn preview_join_through_edit(&self, left: &str, right: &str) -> Result<Value, String> {
        Ok(self.plan_join_through(left, right)?.report)
    }

    fn plan_join_through(&self, left: &str, right: &str) -> Result<JoinPlan, String> {
        let timeline = self.require_timeline()?;
        self.require_root_layer(left, "join")?;
        self.require_root_layer(right, "join")?;
        let left_index = self.unlocked_index(left)?;
        let right_index = self.unlocked_index(right)?;
        if left_index.abs_diff(right_index) != 1 {
            return Err("Choose two distinct clips that are consecutive in paint order".into());
        }
        let (first, second) = (&self.layers[left_index], &self.layers[right_index]);
        if [first, second]
            .into_iter()
            .any(|layer| layer_sequence(layer).is_some_and(|source| source.frame_hold.is_some()))
        {
            return Err("Disable frame holds before joining a through edit".into());
        }
        let (source, a, b) = touching(first, second).ok_or(
            "Choose earlier and later clips that touch in timeline and continuous source time",
        )?;
        if source.retime.is_some()
            || layer_sequence(second).is_some_and(|source| source.retime.is_some())
        {
            return Err(
                "Through edits support ordinary playback. Retimed footage must stay separate"
                    .into(),
            );
        }
        for layer in [first, second] {
            if layer.adjustment.is_some()
                || layer.instance.is_some()
                || layer.envelope.is_some()
                || layer.typography.is_some()
                || layer.guide
                || !layer.effects.is_empty()
                || self.expressions.contains_key(&layer.id)
                || self.motion_controlled_layer(&layer.id)
                || self.has_motion_through_dependency(&layer.id)
                || self.has_draw_attachment(&layer.id)
                || self
                    .multicam
                    .as_ref()
                    .is_some_and(|rig| rig.owns_layer(&layer.id))
            {
                return Err(
                    "This clip has an external motion, effect, symbol or multicamera dependency"
                        .into(),
                );
            }
            if self.publication.is_some()
                || self.draw_scenes.is_some()
                || self.components.clipboard_member(&layer.id)
                || self.component_incompatible_compound_node(&layer.id)
                || self.layer_comps.mentions_layer(&layer.id)
                || self.draw_selection_sets.mentions_layer(&layer.id)
                || self
                    .interactions
                    .iter()
                    .any(|interaction| interaction.id == layer.id)
            {
                return Err(
                    "This clip is referenced by other document artwork or saved state".into(),
                );
            }
        }

        let track = if let Some(tracks) = &self.tracks {
            let membership = tracks.membership(TrackKind::Video)?;
            let (left, right) = (
                membership.get(left).copied(),
                membership.get(right).copied(),
            );
            if left != right {
                return Err("The picture clips are assigned to different saved tracks".into());
            }
            left
        } else {
            None
        };
        if track.is_none() {
            let lanes = self.video_lane_items()?;
            let lane = |id| {
                lanes
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.lane)
            };
            if lane(left) != lane(right) {
                return Err("The picture clips are in different automatic lanes".into());
            }
        }

        // The span is the only saved picture state that changes during an ordinary split.
        // Compare the complete serialized state, including global keyframes and visual metadata.
        let mut matching = second.clone();
        matching.id.clone_from(&first.id);
        matching.span = first.span;
        if serde_json::to_vec(&matching).map_err(|error| error.to_string())?
            != serde_json::to_vec(first).map_err(|error| error.to_string())?
        {
            return Err("The picture halves have distinct appearance, animation, visibility or editorial metadata".into());
        }
        let span = LayerSpan {
            start: a.start,
            end: b.end,
        };
        span.validate(timeline)?;
        source.contains(span)?;
        let audio = self.plan_through_audio(first, second, span)?;
        let sound = audio.as_ref().map(|plan| self.through_audio_report(plan));
        Ok(JoinPlan {
            left: left_index,
            span,
            audio,
            report: json!({
                "left":left,"right":right,"frame":a.end,
                "before":[a,b],"after":span,
                "source":{"in":source.index_at(span.start),"out":source.index_at(span.end-1).map(|index|index+1)},
                "kept":left,"removed":right,"linked_audio":sound,
            }),
        })
    }

    pub(crate) fn join_through_edit(&mut self, edit: JoinThroughEdit) -> Result<(), String> {
        let plan = self.plan_join_through(&edit.left, &edit.right)?;
        self.layers[plan.left].span = Some(plan.span);
        if let Some(audio) = plan.audio {
            self.apply_through_audio(audio);
        }
        self.delete_layer(&edit.right)?;
        self.selection = Some(edit.left);
        Ok(())
    }
}
