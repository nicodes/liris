//! Half-open lift and extract operations on ordinary timed picture and sound.
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, LayerSpan, gaps::VideoGapScope, layer_sequence};
use crate::{
    audio::AudioLane,
    timeline::{frame_sample, saved_tracks::TrackKind},
};

const MAX_IMPACTS: usize = 128;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoRangeMode {
    Lift,
    Extract,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VideoRangeEdit {
    pub track: String,
    pub start: u32,
    pub end: u32,
    pub mode: VideoRangeMode,
    #[serde(default)]
    pub scope: VideoGapScope,
}

struct Impact {
    id: String,
    before: LayerSpan,
    removed: Option<LayerSpan>,
    tail_id: Option<String>,
    audio: Option<String>,
    origin: i64,
    selected: bool,
}

fn source_range(span: LayerSpan, origin: i64) -> [i64; 2] {
    [i64::from(span.start) - origin, i64::from(span.end) - origin]
}

#[derive(Clone, Serialize)]
struct AudioWindow {
    id: String,
    timeline: [u32; 2],
    source: [u32; 2],
    linked_picture: Option<String>,
}

impl AudioWindow {
    fn from_lane(lane: &AudioLane<'_>) -> Self {
        Self {
            id: lane.id.into(),
            timeline: [lane.sample_start, lane.sample_end],
            source: [
                lane.offset,
                lane.offset + (lane.sample_end - lane.sample_start),
            ],
            linked_picture: lane.linked_layer.map(str::to_owned),
        }
    }

    fn removed(&self, source: [u32; 2]) -> Result<Self, String> {
        if source[0] < self.source[0] || source[1] > self.source[1] || source[0] >= source[1] {
            return Err(format!(
                "Range edit cannot identify exact removed PCM samples for {:?}",
                self.id
            ));
        }
        let mut removed = self.clone();
        removed.source = source;
        removed.timeline = source.map(|sample| self.timeline[0] + (sample - self.source[0]));
        Ok(removed)
    }
}

impl Document {
    /// Run the same guarded native edit and reconciliation on a read-only copy.
    pub fn preview_video_range_edit(&self, edit: &VideoRangeEdit) -> Result<Value, String> {
        let mut candidate = self.clone();
        let report = candidate.edit_video_range(edit)?;
        candidate.validate()?;
        Ok(report)
    }

    pub(crate) fn edit_video_range(&mut self, edit: &VideoRangeEdit) -> Result<Value, String> {
        let timeline = self.require_timeline()?;
        let removed = LayerSpan {
            start: edit.start,
            end: edit.end,
        };
        removed.validate(timeline)?;
        let saved = self
            .tracks
            .as_ref()
            .ok_or("Save the Video track layout before reviewing a range")?;
        let tracks = saved.view(self);
        let video_tracks = tracks["video"].as_array().expect("saved video track rows");
        let audio_tracks = tracks["audio"].as_array().expect("saved audio track rows");
        let lane = video_tracks
            .iter()
            .position(|row| row["id"] == edit.track)
            .ok_or("Choose a saved picture track")?
            + 1;
        if video_tracks[lane - 1]["locked"] == true {
            return Err("The selected picture track is locked".into());
        }
        if self.episode.is_some()
            || self.multicam.is_some()
            || self.motion_scene.is_some()
            || self.motion_controllers.is_some()
            || !self.expressions.is_empty()
            || self.draw_scenes.is_some()
        {
            return Err("Range edits require an ordinary timeline without Episode, multicamera, motion-scene or expression timing".into());
        }
        let extract = edit.mode == VideoRangeMode::Extract;
        let sync = edit.scope == VideoGapScope::Sync;
        let sequenced_audio = self.has_sequence_patterns();
        if sync && sequenced_audio {
            return Err("Synchronized range edits cannot move or cut saved Beats/MIDI patterns. Use explicit track scope to keep those patterns and any placements at their saved times.".into());
        }
        let markers = self
            .timeline_markers
            .iter()
            .filter(|marker| marker.end.unwrap_or(marker.start.saturating_add(1)) > edit.start)
            .count();
        let captions = self
            .captions
            .as_ref()
            .map_or(0, |tracks| tracks.cues_count_after(edit.start));
        if extract && sync && (markers != 0 || captions != 0) {
            return Err("Synchronized extract protects markers and captions at or after the cut. Use explicit track scope to leave them at their saved times.".into());
        }
        let (picture, audio) = self.assigned_video_lanes(timeline)?;
        let anchor = picture
            .iter()
            .find(|clip| clip.lane == lane && clip.start < edit.end && clip.end > edit.start)
            .ok_or("The reviewed interval must overlap a clip on the selected picture track")?;
        let sound_by_picture: HashMap<_, _> = audio
            .iter()
            .filter_map(|row| row.linked_layer.map(|picture| (picture, row)))
            .collect();
        let ripple = self
            .ripple_tracks(anchor.id, sound_by_picture.get(anchor.id).map(|row| row.id))?
            .expect("saved tracks");
        let shift = edit.end - edit.start;
        let touching = |start, end| start < edit.end && end > edit.start;
        let affected = |start, end| touching(start, end) || (extract && start >= edit.end);
        let use_picture = |row: &super::super::lanes::VideoLane<'_>| {
            if sync {
                ripple.participates(TrackKind::Video, row.id)
            } else {
                row.lane == lane
            }
        };
        let mut fixed_picture = BTreeSet::new();
        let mut fixed_audio = BTreeSet::new();
        let mut impacts = Vec::new();
        let mut taken: BTreeSet<String> = self
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        self.collect_scene_audio_ids(&mut taken);
        let mut tail_number = 0;
        for row in &picture {
            let link = sound_by_picture.get(row.id).copied();
            if !affected(row.start, row.end) {
                continue;
            }
            if !use_picture(row) {
                fixed_picture.insert(video_tracks[row.lane - 1]["id"].as_str().expect("track ID"));
                if let Some(sound) = link {
                    if sync && ripple.participates(TrackKind::Audio, sound.id) {
                        return Err(format!(
                            "Range edit would separate linked sound {:?} from picture {:?}",
                            sound.id, row.id
                        ));
                    }
                    fixed_audio.insert(
                        audio_tracks[sound.lane - 1]["id"]
                            .as_str()
                            .expect("track ID"),
                    );
                }
                continue;
            }
            if impacts.len() == MAX_IMPACTS {
                return Err(format!(
                    "Range edit affects more than {MAX_IMPACTS} picture clips"
                ));
            }
            self.require_root_layer(row.id, "range edit")?;
            let index = self.unlocked_index(row.id)?;
            let layer = &self.layers[index];
            self.require_plain_cut_layer(layer)?;
            let source = layer_sequence(layer).filter(|source| source.retime.is_none() && source.frame_hold.is_none())
                .ok_or_else(|| format!("Range edits support ordinary image sequences, without retime or holds. Clip {:?} is unsupported.",row.id))?;
            if let Some(sound) = link {
                self.require_track_audio_unlocked(sound.id)?;
                if sync && !ripple.participates(TrackKind::Audio, sound.id) {
                    return Err(format!(
                        "Linked sound {:?} is on an excluded audio track. Use explicit track scope or enable sync on its track.",
                        sound.id
                    ));
                }
            }
            let before = LayerSpan {
                start: row.start,
                end: row.end,
            };
            let cut = touching(row.start, row.end).then(|| LayerSpan {
                start: row.start.max(edit.start),
                end: row.end.min(edit.end),
            });
            if let Some(cut) = cut {
                for boundary in [cut.start, cut.end] {
                    if boundary > before.start && boundary < before.end {
                        self.check_linked_range_boundary(index, boundary)?;
                    }
                }
            }
            let tail_id = cut
                .filter(|cut| cut.start > before.start && cut.end < before.end)
                .map(|_| {
                    loop {
                        tail_number += 1;
                        let id = format!("range-tail-{tail_number}");
                        if taken.insert(id.clone()) {
                            break id;
                        }
                    }
                });
            impacts.push(Impact {
                id: row.id.into(),
                before,
                removed: cut,
                tail_id,
                audio: link.map(|sound| sound.id.to_owned()),
                origin: source.start,
                selected: row.lane == lane,
            });
        }
        let clock = self.current_audio_rate().map(|rate| {
            let samples = |frame| frame_sample(i64::from(frame), rate, timeline.fps).floor() as u32;
            [samples(edit.start), samples(edit.end)]
        });
        for row in audio.iter().filter(|row| row.linked_layer.is_none()) {
            let Some([start, end]) = clock else { break };
            let intersects = row.sample_start < end && row.sample_end > start;
            if !(intersects || extract && row.sample_start >= end) {
                continue;
            }
            if sync && ripple.participates(TrackKind::Audio, row.id) {
                if intersects {
                    return Err(format!(
                        "Independent sound {:?} crosses the cut. Use explicit track scope to leave it unchanged.",
                        row.id
                    ));
                }
            } else {
                fixed_audio.insert(audio_tracks[row.lane - 1]["id"].as_str().expect("track ID"));
            }
        }
        let delta = if extract { -(i64::from(shift)) } else { 0 };
        let independent = if sync {
            self.plan_independent_audio_ripple(edit.end, Some(removed), delta, |id| {
                ripple.participates(TrackKind::Audio, id)
            })?
        } else {
            Vec::new()
        };
        if impacts.len() + independent.len() > MAX_IMPACTS {
            return Err(format!(
                "Range edit affects more than {MAX_IMPACTS} picture and audio clips"
            ));
        }
        let audio_before: Vec<_> = impacts
            .iter()
            .map(|impact| {
                sound_by_picture
                    .get(impact.id.as_str())
                    .map(|row| AudioWindow::from_lane(row))
            })
            .collect();
        let mut tail = picture
            .iter()
            .filter(|row| row.lane == lane && !affected(row.start, row.end))
            .map(|row| row.end)
            .max()
            .unwrap_or(0);
        let prior_tail = picture
            .iter()
            .filter(|row| row.lane == lane)
            .map(|row| row.end)
            .max()
            .unwrap_or(0);
        // Convert borrowed track IDs to owned data before any edits.
        let fixed_picture: Vec<_> = fixed_picture.into_iter().map(str::to_owned).collect();
        let fixed_audio: Vec<_> = fixed_audio.into_iter().map(str::to_owned).collect();
        let selection = self.selection.clone();
        let independent_report: Vec<_> = independent
            .iter()
            .map(|plan| self.linked_audio_preview(plan))
            .collect();
        for plan in independent {
            self.apply_linked_audio(Some(plan));
        }
        let mut retained = Vec::new();
        for impact in &impacts {
            retained.push(self.apply_video_range_impact(impact, shift, extract)?);
        }
        self.selection = selection.filter(|id| self.layer_index(id).is_ok());
        self.reconcile_saved_tracks()?;
        self.validate_audio_links()?;
        let (_, resulting_audio) = self.assigned_video_lanes(timeline)?;
        let resulting: HashMap<_, _> = resulting_audio
            .iter()
            .filter_map(|audio| audio.linked_layer.map(|picture| (picture, audio)))
            .collect();
        let audio_changed =
            audio_before.iter().any(Option::is_some) || !independent_report.is_empty();
        let mut rows = Vec::with_capacity(impacts.len());
        for ((impact, fragments), audio) in impacts.iter().zip(retained).zip(audio_before) {
            let mut retained = Vec::with_capacity(fragments.len());
            let mut removed_samples = audio.as_ref().map(|audio| audio.source);
            for (id, before, after) in fragments {
                if impact.selected {
                    tail = tail.max(after.end);
                }
                let linked = resulting
                    .get(id.as_str())
                    .map(|row| AudioWindow::from_lane(row));
                if let (Some(cut), Some(samples)) = (impact.removed, &mut removed_samples) {
                    let kept = linked
                        .as_ref()
                        .ok_or("Retained picture fragment lost its linked sound")?;
                    if before.end <= cut.start {
                        samples[0] = kept.source[1];
                    } else if before.start >= cut.end {
                        samples[1] = kept.source[0];
                    }
                }
                retained.push(json!({
                    "id": id,
                    "timeline": after,
                    "source": source_range(before, impact.origin),
                    "linked_audio": linked,
                }));
            }
            let linked_removed = match (impact.removed, audio.as_ref(), removed_samples) {
                (Some(_), Some(audio), Some(samples)) => Some(audio.removed(samples)?),
                _ => None,
            };
            rows.push(json!({
                "id": impact.id,
                "before": impact.before,
                "source_before": source_range(impact.before, impact.origin),
                "removed": impact.removed,
                "removed_source": impact.removed.map(|span| source_range(span, impact.origin)),
                "retained": retained,
                "linked_audio_before": audio,
                "linked_audio_removed": linked_removed,
            }));
        }
        Ok(json!({
            "edit":edit,"timeline_frames":timeline.frames,
            "selected_track_tail_before":[prior_tail,timeline.frames],
            "selected_track_tail_after":[tail,timeline.frames],
            "picture":rows,"independent_audio":independent_report,
            "fixed_picture_tracks":fixed_picture,"fixed_audio_tracks":fixed_audio,
            "sample_rate":self.current_audio_rate(),
            "fixed_timing":{"sequenced_audio":sequenced_audio,"markers_after_start":markers,
                "caption_cues_after_start":captions,"mixer_automation_and_effect_settings":true},
            "processed_audio_may_change":audio_changed,
        }))
    }

    fn apply_video_range_impact(
        &mut self,
        impact: &Impact,
        shift: u32,
        extract: bool,
    ) -> Result<Vec<(String, LayerSpan, LayerSpan)>, String> {
        let mut fragments = Vec::new();
        if let Some(cut) = impact.removed {
            let left = (impact.before.start < cut.start).then_some(LayerSpan {
                start: impact.before.start,
                end: cut.start,
            });
            let right = (cut.end < impact.before.end).then_some(LayerSpan {
                start: cut.end,
                end: impact.before.end,
            });
            if let Some(tail_id) = &impact.tail_id {
                self.split_layer(&impact.id, tail_id.clone(), cut.end)?;
            }
            if let Some(span) = left {
                self.set_span(&impact.id, span)?;
                fragments.push((impact.id.clone(), span, span));
            }
            if let Some(span) = right {
                let id = impact.tail_id.as_deref().unwrap_or(&impact.id);
                if impact.tail_id.is_none() {
                    self.set_span(id, span)?;
                }
                fragments.push((
                    id.to_owned(),
                    span,
                    self.shift_video_range_fragment(id, span, shift, extract)?,
                ));
            }
            if fragments.is_empty() {
                if let Some(audio) = &impact.audio {
                    self.unlink_audio(&impact.id)?;
                    self.remove_clip(audio)?;
                }
                self.delete_object(&impact.id)?;
            }
        } else {
            let after =
                self.shift_video_range_fragment(&impact.id, impact.before, shift, extract)?;
            fragments.push((impact.id.clone(), impact.before, after));
        }
        Ok(fragments)
    }

    fn shift_video_range_fragment(
        &mut self,
        id: &str,
        span: LayerSpan,
        shift: u32,
        extract: bool,
    ) -> Result<LayerSpan, String> {
        if !extract {
            return Ok(span);
        }
        let index = self.layer_index(id)?;
        let source = layer_sequence(&self.layers[index]).expect("reviewed sequence");
        let moved = LayerSpan {
            start: span
                .start
                .checked_sub(shift)
                .ok_or("Range move would precede frame zero")?,
            end: span
                .end
                .checked_sub(shift)
                .ok_or("Range move would precede frame zero")?,
        };
        let origin = source
            .start
            .checked_sub(i64::from(shift))
            .ok_or("Sequence origin overflows")?;
        let audio = self.plan_linked_audio(index, Some(moved), Some(origin))?;
        if audio.is_some_and(|movement| !movement.keeps_source_window()) {
            return Err(format!(
                "Extract would change the saved PCM source window of {id:?} on this frame clock"
            ));
        }
        self.move_span(id, moved.start)?;
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

    fn fixture() -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":14})])
            .unwrap();
        let frames: Vec<_> = (0..8)
            .map(|frame| {
                (
                    format!("f{frame}.png"),
                    encode_png(
                        2,
                        1,
                        vec![17 + frame, 85, 180, 255, 190, 70, 41 + frame, 255],
                    )
                    .unwrap(),
                )
            })
            .collect();
        doc.apply_sequence(SequencePlacement::new(&frames, "main", 0, 0., 0.).unwrap())
            .unwrap();
        doc.apply_sequence(SequencePlacement::new(&frames[..6], "next", 8, 2., 0.).unwrap())
            .unwrap();

        let samples = 16_000u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for field in [16u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&field.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 4).to_le_bytes());
        for sample in 0..samples {
            let value = (sample % 307 + 3) as i16;
            wav.extend_from_slice(&value.to_le_bytes());
            wav.extend_from_slice(&(-value).to_le_bytes());
        }
        doc.apply_wav(WavPlacement::new(&wav, "recorder", 0).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"link","id":"main","clip":"recorder"}),
            json!({"op":"save_tracks"}),
        ])
        .unwrap();
        doc
    }

    fn operation(mode: &str, scope: &str, start: u32, end: u32) -> Value {
        json!({"op":"video_range_edit","mode":mode,"scope":scope,"track":"video-1","start":start,"end":end})
    }

    fn render(doc: &Document, frame: u32) -> Vec<u8> {
        doc.at_frame(frame)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap()
    }

    #[test]
    fn lift_and_extract_keep_frame_and_sample_windows() {
        let original = fixture();
        for (mode, right, later, tail) in [("lift", 5, 8, 14), ("extract", 3, 6, 12)] {
            let mut edited = original.clone();
            let change = operation(mode, "track", 3, 5);
            let plan = edited.preview_edit(change.clone()).unwrap();
            assert_eq!(edited.inspect(), original.inspect());
            assert_eq!(plan["timeline_frames"], 14);
            assert_eq!(plan["selected_track_tail_after"], json!([tail, 14]));
            let main = &plan["picture"][0];
            assert_eq!(main["removed_source"], json!([3, 5]));
            assert_eq!(
                main["linked_audio_removed"],
                json!({
                    "id":"recorder","linked_picture":"main","timeline":[6000,10000],"source":[6000,10000]
                })
            );
            assert_eq!(plan["processed_audio_may_change"], true);
            assert_eq!(main["retained"][0]["id"], "main");
            assert_eq!(main["retained"][1]["id"], "range-tail-1");
            assert_eq!(main["retained"][1]["source"], json!([5, 8]));
            assert_eq!(
                main["retained"][1]["linked_audio"]["source"],
                json!([10_000, 16_000])
            );
            edited.edit(&[change]).unwrap();
            for (frame, before) in [
                (0, 0),
                (2, 2),
                (right, 5),
                (right + 2, 7),
                (later, 8),
                (later + 5, 13),
            ] {
                assert_eq!(render(&edited, frame), render(&original, before));
            }
            assert_eq!(
                edited
                    .bounce_wav(Some(right * 2000), Some(right * 2000 + 6000))
                    .unwrap(),
                original.bounce_wav(Some(10_000), Some(16_000)).unwrap(),
            );
            let blank = if mode == "lift" { 3 } else { 12 };
            assert_ne!(render(&edited, blank), render(&original, blank));
        }
    }

    #[test]
    fn protected_sync_and_removed_pairs_are_atomic() {
        let mut doc = fixture();
        doc.edit(&[json!({"op":"set_track","id":"audio-1","locked":true})])
            .unwrap();
        let before = doc.inspect();
        assert!(
            doc.edit(&[operation("lift", "track", 0, 8)])
                .unwrap_err()
                .contains("locked")
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"set_track","id":"audio-1","locked":false})])
            .unwrap();
        let edit = operation("lift", "track", 0, 8);
        let plan = doc.preview_edit(edit.clone()).unwrap();
        assert_eq!(
            plan["picture"][0]["linked_audio_removed"],
            json!({
                "id":"recorder","linked_picture":"main","timeline":[0,16000],"source":[0,16000]
            })
        );
        assert_eq!(plan["picture"][0]["retained"], json!([]));
        doc.edit(&[edit]).unwrap();
        let lanes = doc.video_lanes().unwrap();
        assert_eq!(lanes["audio"], json!([]));
        assert_eq!(lanes["video"].as_array().unwrap().len(), 1);
        assert_eq!(lanes["video"][0]["id"], "next");
        assert_eq!(lanes["video"][0]["start"], 8);
    }
    #[test]
    fn sync_refuses_patterns_and_track_scope_reports_absolute_material() {
        let mut doc = fixture();
        doc.edit(&[
            json!({"op":"add_pattern","id":"music"}),
            json!({"op":"add_note","pattern":"music","id":"pulse","voice":"keys","start":1}),
            json!({"op":"place_pattern","pattern":"music","id":"note-bed","start":0}),
            json!({"op":"add_caption_track","id":"captions","name":"Review text"}),
            json!({"op":"add_caption","track":"captions","id":"earlier","text":"Before","start":1,"end":3}),
            json!({"op":"add_caption","track":"captions","id":"later","text":"Later","start":5,"end":6}),
            json!({"op":"edit_timeline_marker","edit":{"action":"add","marker":{
                "id":"review","kind":"range","start":1,"end":4,"name":"Review","comment":"","color":"#2589a2"
            }}})
        ]).unwrap();
        let before = serde_json::to_value(&doc).unwrap();
        for mode in ["lift", "extract"] {
            let sync = operation(mode, "sync", 3, 5);
            assert!(
                doc.preview_edit(sync.clone())
                    .unwrap_err()
                    .contains("saved Beats/MIDI patterns")
            );
            assert!(
                doc.edit(&[sync])
                    .unwrap_err()
                    .contains("saved Beats/MIDI patterns")
            );
            assert_eq!(serde_json::to_value(&doc).unwrap(), before);
        }

        let track = operation("extract", "track", 3, 5);
        let plan = doc.preview_edit(track.clone()).unwrap();
        assert_eq!(
            plan["fixed_timing"],
            json!({
                "sequenced_audio":true,"markers_after_start":1,"caption_cues_after_start":1,
                "mixer_automation_and_effect_settings":true
            })
        );
        doc.edit(&[track]).unwrap();
        let after = serde_json::to_value(&doc).unwrap();
        assert!(before["audio"]["sequence"].is_object());
        assert_eq!(before["audio"]["sequence"], after["audio"]["sequence"]);
        assert_eq!(before["timeline_markers"], after["timeline_markers"]);
        assert_eq!(before["captions"], after["captions"]);
    }
}
