//! Remove a cut whose two PCM windows already render continuously.
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Clip, Document};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HealAudioClip {
    pub(crate) left: String,
    pub(crate) right: String,
}

struct HealPlan {
    left: usize,
    right: usize,
    joined: Clip,
    report: Value,
}

impl Document {
    fn plan_heal_audio_clip(&self, edit: &HealAudioClip) -> Result<HealPlan, String> {
        let audio = self.audio.as_ref().ok_or("Document has no audio session")?;
        let left = audio.clip_index(&edit.left)?;
        let right = audio.clip_index(&edit.right)?;
        let (before, after) = (&audio.clips[left], &audio.clips[right]);
        for clip in [before, after] {
            clip.require_unlocked()?;
            clip.require_unlinked()?;
            clip.require_whole_fades("Heal cut")?;
            if clip.retime_source.is_some()
                || clip.gain_original_source.is_some()
                || clip.external_bounce.is_some()
            {
                return Err(
                    "Heal cut cannot combine retimed or processed source provenance".into(),
                );
            }
        }
        if left == right || before.end() != after.start {
            return Err(
                "Choose distinct earlier and later clips that touch in timeline samples".into(),
            );
        }
        if before.asset != after.asset {
            return Err("Both halves must share the same embedded PCM source".into());
        }
        if before.offset.checked_add(before.length) != Some(after.offset) {
            return Err("The source ranges do not touch at the same cut".into());
        }
        if before.fade_out.is_some() || after.fade_in.is_some() {
            return Err("A fade at the cut would change rendered samples".into());
        }
        // Compare all other saved clip properties, including editorial labels and
        // source metadata. The outer fades are transferred separately below.
        let mut comparable = after.clone();
        comparable.id.clone_from(&before.id);
        comparable.start = before.start;
        comparable.offset = before.offset;
        comparable.length = before.length;
        comparable.fade_in = before.fade_in;
        comparable.fade_out = before.fade_out;
        if serde_json::to_vec(&comparable).map_err(|error| error.to_string())?
            != serde_json::to_vec(before).map_err(|error| error.to_string())?
        {
            return Err("The halves have different gain, mute, name, label or PCM metadata".into());
        }
        if !self.audio_assets.0.contains_key(&before.asset) {
            return Err("The shared PCM source is unavailable".into());
        }

        let track = self.saved_audio_track_for(&edit.left);
        if self.tracks.is_some() {
            if track.is_none() || track != self.saved_audio_track_for(&edit.right) {
                return Err("Both halves must belong to the same saved Audio track".into());
            }
            // Saved same-track membership guarantees non-overlap at sample
            // precision and sends these samples through one unchanged processor.
        } else if self.timeline.is_some()
            || audio.sequence.is_some()
            || audio.clips.len() != 2
            || !audio.mixer.is_default()
        {
            return Err("Save both halves on the same Audio track, or heal the only two clips in an unmixed standalone session".into());
        }

        let mut joined = before.clone();
        joined.length = before
            .length
            .checked_add(after.length)
            .ok_or("Joined range exceeds the sample limit")?;
        joined.fade_out = after.fade_out;
        joined.validate()?;
        let span = |clip: &Clip| {
            json!({
                "id":clip.id,"start":clip.start,"end":clip.end(),
                "source_start":clip.offset,"source_end":clip.offset + clip.length,
            })
        };
        let report = json!({
            "before":[span(before),span(after)],"after":span(&joined),
            "cut":before.end(),"kept":before.id,"removed":after.id,"track":track,
            "sample_rate":audio.sample_rate,"source_asset":before.asset,
            "outer_fades":{"in":joined.fade_in,"out":joined.fade_out},
            "samples_unchanged":true,
        });
        Ok(HealPlan {
            left,
            right,
            joined,
            report,
        })
    }

    pub(crate) fn preview_heal_audio_clip(&self, edit: &HealAudioClip) -> Result<Value, String> {
        Ok(self.plan_heal_audio_clip(edit)?.report)
    }

    pub(crate) fn heal_audio_clip(&mut self, edit: HealAudioClip) -> Result<(), String> {
        let plan = self.plan_heal_audio_clip(&edit)?;
        let audio = self.audio_mut()?;
        audio.clips[plan.left] = plan.joined;
        audio.clips.remove(plan.right);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        EditBatch, ProjectEdit, ProjectError, ProjectFile,
        audio::{WavDepth, WavPlacement, tests::tone},
    };

    fn edit() -> Value {
        json!({"op":"heal_audio_clip","left":"lead","right":"tail"})
    }

    fn clip_pair(saved: bool) -> Document {
        let mut doc = Document::new(32, 32).unwrap();
        doc.apply_wav(WavPlacement::new(&tone(2, 48_000, 1500), "lead", 200).unwrap())
            .unwrap();
        doc.edit(&[json!({"op":"trim_clip","id":"lead","start":223,"end":1300})])
            .unwrap();
        if saved {
            doc.edit(&[json!({"op":"save_audio_tracks"})]).unwrap();
        }
        doc.edit(&[json!({"op":"split_clip","id":"lead","new_id":"tail","at":612})])
            .unwrap();
        doc
    }

    #[test]
    fn heal_pcm_keeps_every_sample_with_outer_fades_and_saved_mixer_automation() {
        let mut doc = clip_pair(true);
        doc.edit(&[
            json!({"op":"set_clip","id":"lead","gain_db":-3}),
            json!({"op":"set_clip","id":"tail","gain_db":-3}),
            json!({"op":"fade_clip","id":"lead","side":"in","length":200,"shape":"linear"}),
            json!({"op":"fade_clip","id":"tail","side":"out","length":200,"shape":"linear"}),
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"gain_db":-4.0,"pan":0.3,"low_pass_hz":1500,"gain_keys":[{"frame":550,"value":-8},{"frame":720,"value":-2}]}}),
        ]).unwrap();
        let original = doc.inspect();
        let before = doc
            .bounce_wav_with_depth(Some(0), Some(1450), WavDepth::Float32)
            .unwrap();
        let range = doc.bounce_wav(Some(605), Some(630)).unwrap();
        let plan = doc.preview_edit(edit()).unwrap();
        assert_eq!(doc.inspect(), original);
        assert_eq!(plan["cut"], 612);
        assert_eq!(
            plan["after"],
            json!({"id":"lead","start":223,"end":1300,"source_start":23,"source_end":1100})
        );
        assert_eq!(plan["removed"], "tail");
        assert_eq!(plan["track"], "audio-1");
        let mixer = doc.read_mixer().unwrap()["tracks"][0]["mix"].clone();
        doc.edit(&[edit()]).unwrap();
        assert_eq!(
            doc.bounce_wav_with_depth(Some(0), Some(1450), WavDepth::Float32)
                .unwrap(),
            before
        );
        assert_eq!(doc.bounce_wav(Some(605), Some(630)).unwrap(), range);
        assert_eq!(doc.read_mixer().unwrap()["tracks"][0]["mix"], mixer);
        assert_eq!(
            doc.read_mixer().unwrap()["tracks"][0]["clips"],
            json!(["lead"])
        );
    }

    #[test]
    fn heal_refuses_unsafe_source_gain_fade_lock_or_track_changes_atomically() {
        let baseline = clip_pair(true);
        for (change, reason) in [
            (
                json!({"op":"move_clip","id":"tail","start":619}),
                "timeline",
            ),
            (
                json!({"op":"trim_clip","id":"lead","start":240,"end":606}),
                "timeline",
            ),
            (
                json!({"op":"set_clip","id":"tail","gain_db":-1}),
                "different gain",
            ),
            (json!({"op":"set_clip","id":"tail","muted":true}), "mute"),
            (
                json!({"op":"fade_clip","id":"tail","side":"in","length":2}),
                "fade at the cut",
            ),
            (json!({"op":"set_clip","id":"tail","locked":true}), "locked"),
            (
                json!({"op":"set_track","id":"audio-1","locked":true}),
                "locked track",
            ),
        ] {
            let mut doc = baseline.clone();
            doc.edit(&[change]).unwrap();
            let state = doc.inspect();
            assert!(
                doc.preview_edit(edit()).unwrap_err().contains(reason),
                "{reason}"
            );
            assert!(
                doc.edit(&[edit()]).unwrap_err().contains(reason),
                "{reason}"
            );
            assert_eq!(doc.inspect(), state);
        }
        let mut doc = baseline;
        // A timeline move restores adjacency after skipping part of the source.
        doc.edit(&[
            json!({"op":"trim_clip","id":"tail","start":619,"end":1300}),
            json!({"op":"move_clip","id":"tail","start":612}),
        ])
        .unwrap();
        assert!(
            doc.preview_edit(edit())
                .unwrap_err()
                .contains("source ranges")
        );
        let mut different = clip_pair(true);
        different
            .edit(&[
                json!({"op":"add_track","id":"other","kind":"audio","name":"Other"}),
                json!({"op":"move_to_track","id":"tail","track":"other"}),
            ])
            .unwrap();
        assert!(
            different
                .preview_edit(edit())
                .unwrap_err()
                .contains("same saved Audio track")
        );
        let mut three = clip_pair(false);
        three
            .apply_wav(WavPlacement::new(&tone(2, 48_000, 32), "third", 1600).unwrap())
            .unwrap();
        assert!(
            three
                .preview_edit(edit())
                .unwrap_err()
                .contains("same Audio track")
        );
        let mut unrelated = clip_pair(false);
        unrelated
            .edit(&[json!({"op":"remove_clip","id":"tail"})])
            .unwrap();
        unrelated
            .apply_wav(WavPlacement::new(&tone(1, 48_000, 1000), "tail", 612).unwrap())
            .unwrap();
        assert!(
            unrelated
                .preview_edit(edit())
                .unwrap_err()
                .contains("same embedded PCM source")
        );
    }

    #[test]
    fn heal_automatic_pair_requires_guard_and_reopens_with_undo_redo() {
        let doc = clip_pair(false);
        let before = doc.inspect();
        let rendered = doc.bounce_wav(Some(0), Some(1300)).unwrap();
        let path = std::env::temp_dir().join(format!("liris-heal-{}.json", uuid::Uuid::new_v4()));
        let project = ProjectFile::new(&path);
        let initial = project.create(doc).unwrap();
        let batch = || ProjectEdit::Batch(EditBatch::try_from(vec![edit()]).unwrap());
        assert!(project.update(None, batch()).is_err());
        let after = project.update(Some(initial.revision), batch()).unwrap();
        assert!(matches!(
            project.update(Some(initial.revision), batch()),
            Err(ProjectError::Conflict { .. })
        ));
        assert_eq!(
            project
                .read()
                .unwrap()
                .document
                .bounce_wav(Some(0), Some(1300))
                .unwrap(),
            rendered
        );
        assert_eq!(
            after.document.inspect()["audio"]["clips"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let undo = project
            .update(Some(after.revision), ProjectEdit::Undo)
            .unwrap();
        assert_eq!(undo.document.inspect(), before);
        let redo = project
            .update(Some(undo.revision), ProjectEdit::Redo)
            .unwrap();
        assert_eq!(redo.document.inspect(), after.document.inspect());
        std::fs::remove_file(path).unwrap();
    }
}
