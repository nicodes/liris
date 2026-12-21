use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use super::{CutPlan, Delta, TimelineEdit, ripple::shift_layer};
use crate::{
    Change, Document,
    groups::Hierarchy,
    timeline::{LayerSpan, Timeline, saved_tracks::TrackKind},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum VideoGapScope {
    #[default]
    Sync,
    Track,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloseVideoGap {
    pub track: String,
    pub start: u32,
    pub end: u32,
    pub scope: VideoGapScope,
}

#[derive(Clone, Debug, Serialize)]
pub struct VideoGap {
    pub track: String,
    pub lane: usize,
    pub start: u32,
    pub end: u32,
    pub left: Option<String>,
    pub right: Option<String>,
    pub can_review_close: bool,
}

#[derive(Debug, Serialize)]
pub struct VideoGaps {
    pub frames: u32,
    pub fps: f64,
    pub current: Option<VideoGap>,
    pub previous: Option<VideoGap>,
    pub next: Option<VideoGap>,
    pub gaps: Vec<VideoGap>,
}

#[derive(Debug, Serialize)]
pub struct VideoGapMove {
    pub id: String,
    pub before: [u32; 2],
    pub after: [u32; 2],
    pub source_in: Option<u32>,
    pub source_out: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct VideoGapPlan {
    pub gap: CloseVideoGap,
    pub frames_before: u32,
    pub frames_after: u32,
    pub picture: Vec<VideoGapMove>,
    pub audio_samples: Vec<VideoGapMove>,
    pub fixed_picture: Vec<String>,
    pub fixed_audio: Vec<String>,
}

impl Document {
    /// Enumerates leading, internal and trailing holes on nonempty picture tracks.
    pub fn find_video_gaps(&self, track: Option<&str>, frame: u32) -> Result<VideoGaps, String> {
        let timeline = self.require_timeline()?;
        if frame > timeline.frames {
            return Err("Gap navigation frame is outside the timeline".into());
        }
        let (picture, _) = self.assigned_video_lanes(timeline)?;
        let mut row: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for clip in picture {
            row.entry(clip.lane).or_default().push(clip);
        }
        let tracks = self.tracks.as_ref().map(|tracks| tracks.view(self));
        let mut matched = track.is_none();
        let mut gaps = Vec::new();
        let saved = tracks
            .as_ref()
            .and_then(|tracks| tracks["video"].as_array());
        if let Some(tracks) = saved {
            matched |= tracks.iter().any(|item| item["id"].as_str() == track);
        }
        for (lane, clips) in row {
            let saved = saved.and_then(|items| items.get(lane - 1));
            let id = saved
                .and_then(|item| item["id"].as_str())
                .map_or_else(|| format!("V{lane}"), str::to_owned);
            if track.is_some_and(|track| track != id) {
                continue;
            }
            matched = true;
            let locked = saved
                .and_then(|item| item["locked"].as_bool())
                .unwrap_or(false);
            let mut start = 0;
            let mut left = None;
            for clip in clips {
                if start < clip.start {
                    gaps.push(VideoGap {
                        track: id.clone(),
                        lane,
                        start,
                        end: clip.start,
                        left: left.clone(),
                        right: Some(clip.id.into()),
                        can_review_close: saved.is_some() && !locked && !clip.locked,
                    });
                }
                if clip.end > start {
                    start = clip.end;
                    left = Some(clip.id.into());
                }
            }
            if start < timeline.frames {
                gaps.push(VideoGap {
                    track: id,
                    lane,
                    start,
                    end: timeline.frames,
                    left,
                    right: None,
                    can_review_close: false,
                });
            }
        }
        if !matched {
            return Err("Unknown picture track for gap navigation".into());
        }
        gaps.sort_by_key(|gap| (gap.start, gap.lane));
        let current = gaps
            .iter()
            .find(|gap| gap.start <= frame && frame < gap.end)
            .cloned();
        // Trailing padding remains visible in the list, but has no following edit.
        let previous = gaps
            .iter()
            .rev()
            .find(|gap| gap.right.is_some() && gap.start < frame)
            .cloned();
        let next = gaps
            .iter()
            .find(|gap| gap.right.is_some() && gap.start > frame)
            .cloned();
        Ok(VideoGaps {
            frames: timeline.frames,
            fps: timeline.fps,
            current,
            previous,
            next,
            gaps,
        })
    }

    /// Returns the exact validated edit without changing the saved timeline.
    pub fn preview_close_video_gap(&self, edit: &CloseVideoGap) -> Result<VideoGapPlan, String> {
        let before = self.require_timeline()?;
        let candidate = self.edited_ordinary_changes([Ok(Change::CloseVideoGap(edit.clone()))])?;
        let after = candidate.require_timeline()?;
        let (picture, audio) = self.assigned_video_lanes(before)?;
        let (next_picture, next_audio) = candidate.assigned_video_lanes(after)?;
        let next_picture: HashMap<_, _> = next_picture
            .into_iter()
            .map(|clip| (clip.id, clip))
            .collect();
        let next_audio: HashMap<_, _> =
            next_audio.into_iter().map(|clip| (clip.id, clip)).collect();
        let mut moved_picture = Vec::new();
        let mut moved_audio = Vec::new();
        let mut fixed_picture = Vec::new();
        let mut fixed_audio = Vec::new();
        for clip in picture {
            let next = &next_picture[clip.id];
            if clip.start != next.start {
                moved_picture.push(VideoGapMove {
                    id: clip.id.into(),
                    before: [clip.start, clip.end],
                    after: [next.start, next.end],
                    source_in: clip.source_in,
                    source_out: clip.source_out,
                });
            } else if clip.end > edit.start {
                fixed_picture.push(clip.id.into());
            }
        }
        for clip in audio {
            let next = &next_audio[clip.id];
            if clip.sample_start != next.sample_start {
                moved_audio.push(VideoGapMove {
                    id: clip.id.into(),
                    before: [clip.sample_start, clip.sample_end],
                    after: [next.sample_start, next.sample_end],
                    source_in: Some(clip.offset),
                    source_out: Some(clip.offset + (clip.sample_end - clip.sample_start)),
                });
            } else if clip.end > edit.start {
                fixed_audio.push(clip.id.into());
            }
        }
        Ok(VideoGapPlan {
            gap: edit.clone(),
            frames_before: before.frames,
            frames_after: after.frames,
            picture: moved_picture,
            audio_samples: moved_audio,
            fixed_picture,
            fixed_audio,
        })
    }

    pub(crate) fn close_video_gap(&mut self, edit: &CloseVideoGap) -> Result<(), String> {
        let plan = self.plan_gap_close(edit)?;
        self.apply_cut_plan(plan)
    }

    fn plan_gap_close(&self, edit: &CloseVideoGap) -> Result<CutPlan, String> {
        if self.tracks.is_none() {
            return Err("Save explicit video tracks before closing a gap".into());
        }
        let before = self.require_timeline()?;
        let gap = self
            .find_video_gaps(Some(&edit.track), edit.start)?
            .current
            .filter(|gap| gap.start == edit.start && gap.end == edit.end)
            .ok_or("The requested range is not the exact saved track gap")?;
        let right = gap
            .right
            .as_deref()
            .ok_or("Trailing padding has no following clip to move")?;
        if !gap.can_review_close {
            return Err("The selected track or following clip is locked".into());
        }
        if self.episode.is_some()
            || self.multicam.is_some()
            || self.motion_scene.is_some()
            || self.motion_controllers.is_some()
            || !self.expressions.is_empty()
        {
            return Err("Gap closing requires an ordinary timeline without Episode, multicam, motion or expression timing".into());
        }
        let (picture, audio) = self.assigned_video_lanes(before)?;
        let pause = LayerSpan {
            start: edit.start,
            end: edit.end,
        };
        let shift = i64::from(edit.start) - i64::from(edit.end);
        let sync = edit.scope == VideoGapScope::Sync;
        if sync
            && (self
                .timeline_markers
                .iter()
                .any(|marker| marker.end.unwrap_or(marker.start.saturating_add(1)) > edit.start)
                || self
                    .captions
                    .as_ref()
                    .is_some_and(|tracks| tracks.has_cues_after(edit.start)))
        {
            return Err("Markers or captions at or after the gap have absolute timing; use explicit track scope to keep them fixed".into());
        }
        let links: HashMap<_, _> = audio
            .iter()
            .filter_map(|clip| Some((clip.linked_layer?, clip)))
            .collect();
        let tracks = self
            .ripple_tracks(right, links.get(right).map(|clip| clip.id))?
            .expect("saved tracks");
        let hierarchy = Hierarchy::new(self)?;
        let mut shifted = Vec::new();
        let layers: HashMap<_, _> = self
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| (layer.id.as_str(), index))
            .collect();
        let mut frames = if sync {
            (i64::from(before.frames) + shift) as u32
        } else {
            before.frames
        };
        for clip in &picture {
            let selected = gap.lane == clip.lane;
            let participates = if sync {
                tracks.participates(TrackKind::Video, clip.id)
            } else {
                selected
            };
            let pair_follows = sync
                && links
                    .get(clip.id)
                    .is_some_and(|clip| tracks.participates(TrackKind::Audio, clip.id));
            if (participates || pair_follows) && clip.start < pause.end && clip.end > pause.start {
                return Err(format!(
                    "Participating clip {:?} overlaps the gap; no content can be deleted",
                    clip.id
                ));
            }
            let index = layers[clip.id];
            let layer = &self.layers[index];
            if clip.start >= pause.end && participates {
                if hierarchy.parents.contains_key(clip.id)
                    || layer.instance.is_some()
                    || clip.playback.is_some()
                {
                    return Err(format!(
                        "Gap closing does not support grouped, composition or retimed clip {:?}",
                        clip.id
                    ));
                }
                if sync && links.contains_key(clip.id) && !pair_follows {
                    return Err(format!(
                        "Gap close would move only one half of linked clip {:?}",
                        clip.id
                    ));
                }
                // The original duration bounds every left-shifted position, including keys.
                let span = LayerSpan {
                    start: clip.start,
                    end: clip.end,
                };
                let movement = shift_layer(index, layer, span, shift, before)?;
                frames = frames.max(movement.after.end);
                if let Some((_, last)) = layer.keyframe_extent() {
                    frames = frames.max((i64::from(last) + shift + 1) as u32);
                }
                shifted.push(movement);
            } else {
                if clip.start >= pause.end && pair_follows {
                    return Err(format!(
                        "Gap close would move only one half of linked clip {:?}",
                        clip.id
                    ));
                }
                frames = frames.max(clip.end);
                if let Some((_, last)) = layer.keyframe_extent() {
                    frames = frames.max(last + 1);
                }
            }
        }
        for layer in self.layers.iter().filter(|layer| layer.span.is_none()) {
            if let Some((_, last)) = layer.keyframe_extent() {
                if sync && last >= edit.start {
                    return Err(
                        "An unbounded animated layer has absolute timing at or after this gap"
                            .into(),
                    );
                }
                frames = frames.max(last + 1);
            }
        }
        let mut audio_edits = self.plan_cut_audio(&shifted)?;
        if sync {
            audio_edits.extend(self.plan_independent_audio_ripple(
                edit.end,
                Some(pause),
                shift,
                |id| tracks.participates(TrackKind::Audio, id),
            )?);
        }
        if audio_edits.iter().any(|edit| !edit.keeps_source_window()) {
            return Err(
                "The gap crosses an audio clock boundary that would change linked PCM trimming"
                    .into(),
            );
        }
        if sync {
            frames = frames.max(self.gap_audio_extent(before.frames, before.fps, &audio_edits));
        }
        let timeline = Timeline { frames, ..before };
        timeline.validate()?;
        let delta = shift as i32;
        let mut plan = Delta::new(delta, shift, 0)?.plan(shifted);
        if frames != before.frames {
            plan.timeline = Some(TimelineEdit {
                before: before.frames,
                after: frames,
            });
        }
        plan.audio = audio_edits;
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

    fn fixture() -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":28})])
            .unwrap();
        let samples: Vec<_> = (0..4)
            .map(|frame| {
                (
                    format!("f{frame}.png"),
                    encode_png(1, 1, vec![93 + frame, 51, 210, 255]).unwrap(),
                )
            })
            .collect();
        doc.apply_sequence(SequencePlacement::new(&samples, "second", 13, 0.0, 0.0).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"create","id":"first","kind":"rectangle","x":2,"y":2,"width":2,"height":3,"fill":"#db502f"}),
            json!({"op":"set_span","id":"first","start":3,"end":8}),
            json!({"op":"create","id":"crossing","kind":"rectangle","x":1,"y":1,"width":2,"height":2}),
            json!({"op":"set_span","id":"crossing","start":10,"end":14}),
        ]).unwrap();
        let count = 8_000u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + count * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(count * 4).to_le_bytes());
        wav.resize(44 + count as usize * 4, 0);
        wav[44..46].copy_from_slice(&9i16.to_le_bytes());
        doc.apply_wav(WavPlacement::new(&wav, "sound", 26_000).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"link","id":"second","clip":"sound"}),
            json!({"op":"save_tracks"}),
        ])
        .unwrap();
        doc
    }

    fn edit(scope: VideoGapScope) -> CloseVideoGap {
        CloseVideoGap {
            track: "video-1".into(),
            start: 8,
            end: 13,
            scope,
        }
    }

    #[test]
    fn exact_gap_moves_linked_samples_and_preserves_explicit_track_scope() {
        let mut doc = fixture();
        let report = doc.find_video_gaps(Some("video-1"), 8).unwrap();
        assert_eq!(report.current.as_ref().unwrap().end, 13);
        assert_eq!(report.previous.as_ref().unwrap().start, 0);
        assert!(report.next.is_none());
        let state = doc.inspect();
        assert!(
            doc.preview_close_video_gap(&edit(VideoGapScope::Sync))
                .unwrap_err()
                .contains("overlaps")
        );
        let plan = doc
            .preview_close_video_gap(&edit(VideoGapScope::Track))
            .unwrap();
        assert_eq!(doc.inspect(), state);
        assert_eq!(plan.frames_after, 28);
        assert_eq!(plan.picture[0].before, [13, 17]);
        assert_eq!(plan.picture[0].after, [8, 12]);
        assert_eq!(plan.picture[0].source_in, Some(0));
        assert_eq!(plan.audio_samples[0].before, [26_000, 34_000]);
        assert_eq!(plan.audio_samples[0].after, [16_000, 24_000]);
        assert_eq!(plan.fixed_picture, ["crossing"]);
        let expected = doc
            .video_lane_items()
            .unwrap()
            .into_iter()
            .find(|clip| clip.id == "second")
            .unwrap()
            .source_out;
        doc.edit(&[
            json!({"op":"close_video_gap","track":"video-1","start":8,"end":13,"scope":"track"}),
        ])
        .unwrap();
        let moved = doc
            .video_lane_items()
            .unwrap()
            .into_iter()
            .find(|clip| clip.id == "second")
            .unwrap();
        assert_eq!(moved.source_out, expected);
        assert_eq!(moved.start, 8);
    }

    #[test]
    fn sync_scope_holds_locked_tracks_and_does_not_close_trailing_padding() {
        let mut doc = fixture();
        doc.edit(&[json!({"op":"set_track","id":"video-2","locked":true})])
            .unwrap();
        let plan = doc
            .preview_close_video_gap(&edit(VideoGapScope::Sync))
            .unwrap();
        assert_eq!(plan.frames_after, 23);
        assert_eq!(plan.fixed_picture, ["crossing"]);
        let trailing = CloseVideoGap {
            start: 17,
            end: 28,
            ..edit(VideoGapScope::Sync)
        };
        assert!(
            doc.preview_close_video_gap(&trailing)
                .unwrap_err()
                .contains("Trailing")
        );
        doc.edit(&[json!({"op":"set_track","id":"audio-1","locked":true})])
            .unwrap();
        assert!(
            doc.preview_close_video_gap(&edit(VideoGapScope::Sync))
                .unwrap_err()
                .contains("linked")
        );
        assert!(
            doc.preview_close_video_gap(&edit(VideoGapScope::Track))
                .unwrap_err()
                .contains("locked")
        );
    }
}
