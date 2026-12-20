use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::timeline::saved_tracks::TrackKind;

use super::{AUDIO_MAX_CLIPS, AUDIO_MAX_END, Clip, Document};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepeatAudioClip {
    pub(crate) id: String,
    length: u32,
}

struct RepeatPlan<'a> {
    source: &'a Clip,
    track: String,
    saves_tracks: bool,
    end: u32,
    copies: Vec<Clip>,
}

impl Document {
    fn plan_repeat_audio_clip(&self, edit: &RepeatAudioClip) -> Result<RepeatPlan<'_>, String> {
        if self.timeline.is_some() {
            return Err(
                "Clip repetition requires an Audio session without a video timeline".into(),
            );
        }
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let source = &audio.clips[audio.clip_index(&edit.id)?];
        source.require_unlocked()?;
        source.require_unlinked()?;
        source.require_whole_fades("Repeat")?;
        if source.retime_source.is_some()
            || source.bwf.is_some()
            || source.external_bounce.is_some()
        {
            return Err("Clip repetition does not support retimed clips or recording and plug-in return provenance".into());
        }
        if edit.length <= source.length {
            return Err(format!(
                "Repeat length must exceed the original {} samples. Use Trim to shorten a clip.",
                source.length
            ));
        }
        let end = source
            .start
            .checked_add(edit.length)
            .filter(|&end| end <= AUDIO_MAX_END)
            .ok_or("Repeated range exceeds the Audio session sample limit")?;
        let additional = (edit.length.div_ceil(source.length) - 1) as usize;
        if audio.clips.len() + additional > AUDIO_MAX_CLIPS {
            return Err(format!(
                "Repetition would exceed the {AUDIO_MAX_CLIPS} Audio clip limit"
            ));
        }
        let track = self
            .audio_mix_routes()?
            .into_iter()
            .find(|track| track.members.contains(&source.id.as_str()))
            .ok_or("Clip has no Audio track")?;
        if let Some(blocker) = audio
            .clips
            .iter()
            .filter(|clip| {
                clip.id != source.id
                    && track.members.contains(&clip.id.as_str())
                    && clip.start < end
                    && clip.end() > source.end()
            })
            .min_by_key(|clip| clip.start)
        {
            return Err(format!(
                "Repeated range would overlap clip {:?} at sample {} on the same track",
                blocker.id, blocker.start
            ));
        }
        let occupied: HashSet<&str> = audio.clips.iter().map(|clip| clip.id.as_str()).collect();
        let mut ids = (1..=AUDIO_MAX_CLIPS)
            .map(|number| format!("repeat-{number}"))
            .filter(|id| !occupied.contains(id.as_str()));
        let mut copies = Vec::with_capacity(additional);
        for start in (source.end()..end).step_by(source.length as usize) {
            let mut copy = source.clone();
            copy.id = ids.next().ok_or("No free repeated clip ID")?;
            copy.start = start;
            copy.length = (end - start).min(source.length);
            copy.clamp_fades();
            copy.validate()?;
            copies.push(copy);
        }
        Ok(RepeatPlan {
            source,
            track: track.id,
            saves_tracks: self.tracks.is_none(),
            end,
            copies,
        })
    }

    pub(crate) fn preview_repeat_audio_clip(
        &self,
        edit: &RepeatAudioClip,
    ) -> Result<Value, String> {
        let plan = self.plan_repeat_audio_clip(edit)?;
        let pieces = std::iter::once(plan.source)
            .chain(&plan.copies)
            .collect::<Vec<_>>();
        Ok(json!({
            "id":plan.source.id,"track":plan.track,"saves_tracks":plan.saves_tracks,
            "start":plan.source.start,"end":plan.end,"length":edit.length,
            "period":plan.source.length,"pieces":pieces
        }))
    }

    pub(crate) fn repeat_audio_clip(&mut self, edit: RepeatAudioClip) -> Result<(), String> {
        let plan = self.plan_repeat_audio_clip(&edit)?;
        let copies = plan.copies;
        if self.tracks.is_none() {
            self.save_audio_tracks()?;
        }
        for copy in &copies {
            self.inherit_saved_track(TrackKind::Audio, &edit.id, &copy.id);
        }
        let audio = self.audio_mut()?;
        let at = audio.clip_index(&edit.id)? + 1;
        audio.clips.splice(at..at, copies);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::audio::{WavDepth, WavPlacement, tests::tone};

    fn fixture(channels: u16, rate: u32) -> Document {
        let data = tone(channels, rate, 960);
        let mut doc = Document::new(64, 64).unwrap();
        doc.apply_wav(WavPlacement::new(&data, "cue", 100).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"trim_clip","id":"cue","start":200,"end":800}),
            json!({"op":"set_clip","id":"cue","gain_db":-6}),
            json!({"op":"fade_clip","id":"cue","side":"in","length":64,"shape":"equal-power"}),
            json!({"op":"fade_clip","id":"cue","side":"out","length":88,"shape":"s-curve"}),
        ])
        .unwrap();
        doc
    }

    fn change(length: u32) -> Value {
        json!({"op":"repeat_audio_clip","id":"cue","length":length})
    }

    #[test]
    fn repeats_source_offset_gain_and_fades_with_a_small_final_piece() {
        for (channels, rate) in [(1, 44_100), (2, 48_000)] {
            let mut doc = fixture(channels, rate);
            let original = doc.inspect();
            let plan = doc.preview_edit(change(1280)).unwrap();
            assert_eq!(plan["period"], 600);
            assert_eq!(plan["start"], 200);
            assert_eq!(plan["end"], 1480);
            assert_eq!(plan["saves_tracks"], true);
            let pieces = plan["pieces"].as_array().unwrap();
            assert_eq!(pieces.len(), 3);
            for (index, clip) in pieces.iter().enumerate() {
                assert_eq!(clip["start"], 200 + index * 600);
                assert_eq!(clip["offset"], 100);
                assert_eq!(clip["asset"], pieces[0]["asset"]);
                assert_eq!(clip["gain_db"], -6.0);
            }
            assert_eq!(pieces[2]["length"], 80);
            assert_eq!(pieces[2]["fade_in"]["length"], 64);
            assert_eq!(pieces[2]["fade_out"]["length"], 80);
            assert_eq!(pieces[2]["fade_out"]["shape"], "s-curve");
            assert_eq!(doc.inspect(), original);
            doc.edit(&[change(1280)]).unwrap();
            assert_eq!(
                doc.read_mixer().unwrap()["tracks"][0]["clips"],
                json!(["cue", "repeat-1", "repeat-2"])
            );
            let sample = |doc: &Document, start, end| {
                doc.bounce_wav_with_depth(Some(start), Some(end), WavDepth::Float32)
                    .unwrap()
            };
            assert_eq!(sample(&doc, 200, 800), sample(&doc, 800, 1400));
            let mut expected = fixture(channels, rate);
            expected
                .edit(&[
                    json!({"op":"trim_clip","id":"cue","start":200,"end":280}),
                    json!({"op":"move_clip","id":"cue","start":1400}),
                ])
                .unwrap();
            assert_eq!(sample(&expected, 1400, 1480), sample(&doc, 1400, 1480));
        }
    }

    #[test]
    fn repeat_leaves_other_tracks_untouched_and_refuses_same_lane_overlap_atomically() {
        let mut doc = fixture(2, 48_000);
        let bytes = tone(2, 48_000, 100);
        doc.apply_wav(WavPlacement::new(&bytes, "repeat-1", 900).unwrap())
            .unwrap();
        doc.apply_wav(WavPlacement::new(&bytes, "adjacent", 1400).unwrap())
            .unwrap();
        doc.save_audio_tracks().unwrap();
        doc.edit(&[json!({"op":"move_to_track","id":"adjacent","track":"audio-1"})])
            .unwrap();
        let original = doc.inspect();
        for length in [600, 1201, AUDIO_MAX_END] {
            assert!(doc.preview_edit(change(length)).is_err());
            assert!(doc.edit(&[change(length)]).is_err());
            assert_eq!(doc.inspect(), original);
        }
        let plan = doc.preview_edit(change(1200)).unwrap();
        assert_eq!(plan["pieces"][1]["id"], "repeat-2");
        doc.edit(&[change(1200)]).unwrap();
        let state = doc.read_mixer().unwrap();
        assert_eq!(
            state["tracks"][0]["clips"],
            json!(["cue", "adjacent", "repeat-2"])
        );
        assert_eq!(state["tracks"][1]["clips"], json!(["repeat-1"]));
    }
}
