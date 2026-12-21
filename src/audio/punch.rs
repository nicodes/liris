use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::timeline::saved_tracks::TrackKind;

use super::{AUDIO_MAX_CLIPS, Clip, Document, MIX_AUDITION_MAX_SECONDS};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PunchAudioRange {
    pub target: String,
    pub take: String,
    pub start: u32,
    pub end: u32,
    pub take_from: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PunchAudition {
    BeforeBeginning,
    AfterBeginning,
    BeforeEnd,
    AfterEnd,
}

struct Plan {
    position: usize,
    inserted: String,
    track: String,
    pieces: Vec<Clip>,
    rate: u32,
    beginning: [u32; 2],
    ending: [u32; 2],
}

fn eligible(clip: &Clip) -> Result<(), String> {
    clip.require_unlocked()?;
    clip.require_unlinked()?;
    if clip.retime_source.is_some()
        || clip.window_link.is_some()
        || clip.bwf.is_some()
        || clip.external_bounce.is_some()
        || clip.gain_original_source.is_some()
    {
        return Err(format!(
            "Clip {:?} has recording, link, retime or render provenance that punch cannot transfer",
            clip.id
        ));
    }
    if clip.fade_in.is_some() || clip.fade_out.is_some() {
        return Err(format!(
            "Clip {:?} has fades. Clear them before comparing and applying a punch.",
            clip.id
        ));
    }
    Ok(())
}

fn slice(clip: &Clip, from: u32, to: u32) -> Clip {
    let mut part = clip.clone();
    part.start = from;
    part.offset += from - clip.start;
    part.length = to - from;
    part
}

impl Document {
    fn plan_punch(&self, edit: &PunchAudioRange) -> Result<Plan, String> {
        if self.timeline.is_some() {
            return Err("Punch range is for Audio sessions without a Video timeline".into());
        }
        let audio = self.audio.as_ref().ok_or("Document has no Audio session")?;
        if edit.target == edit.take {
            return Err("Choose a different alternate take".into());
        }
        let position = audio.clip_index(&edit.target)?;
        let target = &audio.clips[position];
        let take = &audio.clips[audio.clip_index(&edit.take)?];
        eligible(target)?;
        eligible(take)?;
        if target.muted {
            return Err("The destination clip must be audible".into());
        }
        if take.gain_db != 0.0 && !take.gain_bypassed {
            return Err("The alternate take has clip gain. Reset or bypass its gain to use its original samples.".into());
        }
        if !(target.start <= edit.start && edit.start < edit.end && edit.end <= target.end()) {
            return Err("Punch [from,to) must be a nonempty range inside the destination clip's current trim".into());
        }
        if edit.start == target.start && edit.end == target.end() {
            return Err("Leave at least one portion of the original clip in place".into());
        }
        let length = edit.end - edit.start;
        let take_offset = edit
            .take_from
            .checked_add(length)
            .filter(|&end| end <= take.length)
            .map(|_| take.offset + edit.take_from)
            .ok_or("The matching audio range extends beyond the alternate take's current trim")?;
        let wave_format = |clip: &Clip| {
            self.audio_assets
                .0
                .get(&clip.asset)
                .map(|wave| wave.format)
                .ok_or("Missing clip WAV")
        };
        let target_format = wave_format(target)?;
        let take_format = wave_format(take)?;
        if target_format.sample_rate != take_format.sample_rate
            || target_format.channels != take_format.channels
        {
            return Err(
                "Destination and alternate take must have the same sample rate and channel count"
                    .into(),
            );
        }
        if target.asset == take.asset && target.offset + edit.start - target.start == take_offset {
            return Err(
                "The alternate range already supplies the destination's original samples".into(),
            );
        }

        audio.mixer.require_punch_mix()?;
        let routes = self.audio_mix_routes()?;
        let route_for = |clip: &Clip| {
            routes
                .iter()
                .find(|route| route.members.contains(&clip.id.as_str()))
                .ok_or("Clip has no Audio track")
        };
        let track = route_for(target)?;
        let take_track = route_for(take)?;
        if track.locked || take_track.locked {
            return Err("An affected Audio track is locked".into());
        }
        if !audio.mixer.punch_route_audible(&track.id) {
            return Err("The destination Audio track is muted or excluded by Solo".into());
        }
        let overlaps = |clip: &Clip| clip.start < edit.end && edit.start < clip.end();
        if !take.muted && audio.mixer.punch_route_audible(&take_track.id) && overlaps(take) {
            return Err("Mute the alternate take or move it outside the punch interval before replacing samples".into());
        }
        if let Some(blocker) = audio.clips.iter().find(|clip| {
            clip.id != target.id
                && track.members.contains(&clip.id.as_str())
                && !clip.muted
                && overlaps(clip)
        }) {
            return Err(format!(
                "Clip {:?} also overlaps the punch on the destination track",
                blocker.id
            ));
        }
        let both = edit.start > target.start && edit.end < target.end();
        if audio.clips.len() + 1 + usize::from(both) > AUDIO_MAX_CLIPS {
            return Err(format!(
                "Punch range would exceed the {AUDIO_MAX_CLIPS} Audio clip limit"
            ));
        }
        let mut ids = (1..=AUDIO_MAX_CLIPS)
            .map(|n| format!("punch-{n}"))
            .filter(|id| {
                audio
                    .clips
                    .iter()
                    .all(|clip| clip.id.as_str() != id.as_str())
            });
        let inserted = ids.next().ok_or("No free punch clip ID")?;
        let mut pieces = Vec::with_capacity(3);
        if target.start < edit.start {
            pieces.push(slice(target, target.start, edit.start));
        }
        let mut replacement = slice(target, edit.start, edit.end);
        replacement.id = inserted.clone();
        replacement.asset.clone_from(&take.asset);
        replacement.bit_depth = take.bit_depth;
        replacement.source_frames = take.source_frames;
        replacement.offset = take_offset;
        pieces.push(replacement);
        if edit.end < target.end() {
            let mut right = slice(target, edit.end, target.end());
            if both {
                right.id = ids.next().ok_or("No free punch remainder ID")?;
            }
            pieces.push(right);
        }
        for piece in &pieces {
            piece.validate()?;
        }
        let rate = audio.sample_rate;
        let context = rate / 10;
        let from = edit.start.saturating_sub(context).max(target.start);
        let to = edit.end.saturating_add(context).min(target.end());
        let cap = MIX_AUDITION_MAX_SECONDS * rate;
        Ok(Plan {
            position,
            inserted,
            track: track.id.clone(),
            pieces,
            rate,
            beginning: [from, to.min(from + cap)],
            ending: [from.max(to.saturating_sub(cap)), to],
        })
    }

    pub fn preview_punch_audio_range(&self, edit: &PunchAudioRange) -> Result<Value, String> {
        let plan = self.plan_punch(edit)?;
        Ok(json!({
            "target":edit.target,"take":edit.take,"track":plan.track,"inserted":plan.inserted,
            "start":edit.start,"end":edit.end,"frames":edit.end-edit.start,"take_from":edit.take_from,
            "sample_rate":plan.rate,"saves_tracks":self.tracks.is_none(),"pieces":plan.pieces,
            "audition":{"beginning":plan.beginning,"ending":plan.ending}
        }))
    }

    fn apply_punch_plan(&mut self, target: &str, plan: Plan) -> Result<(), String> {
        if self.tracks.is_none() {
            self.save_audio_tracks()?;
        }
        for piece in &plan.pieces {
            if piece.id != target {
                self.inherit_saved_track(TrackKind::Audio, target, &piece.id);
            }
        }
        self.audio_mut()?
            .clips
            .splice(plan.position..=plan.position, plan.pieces);
        Ok(())
    }

    pub(crate) fn punch_audio_range(&mut self, edit: &PunchAudioRange) -> Result<(), String> {
        let plan = self.plan_punch(edit)?;
        self.apply_punch_plan(&edit.target, plan)
    }

    pub fn audition_punch_audio_range(
        &self,
        edit: &PunchAudioRange,
        audition: PunchAudition,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let plan = self.plan_punch(edit)?;
        let [start, end] = match audition {
            PunchAudition::BeforeBeginning | PunchAudition::AfterBeginning => plan.beginning,
            PunchAudition::BeforeEnd | PunchAudition::AfterEnd => plan.ending,
        };
        if matches!(
            audition,
            PunchAudition::BeforeBeginning | PunchAudition::BeforeEnd
        ) {
            return self.render_mix_audition(start, end, cancelled);
        }
        let mut candidate = self.clone();
        candidate.apply_punch_plan(&edit.target, plan)?;
        candidate.render_mix_audition(start, end, cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{WavDepth, WavPlacement, tests::tone};

    fn fixture(rate: u32, frames: u32) -> Document {
        let mut doc = Document::new(64, 64).unwrap();
        doc.apply_wav(WavPlacement::new(&tone(2, rate, frames), "lead", 200).unwrap())
            .unwrap();
        let mut alternate = tone(2, rate, frames);
        for sample in alternate[44..].chunks_exact_mut(2) {
            let pcm = i16::from_le_bytes([sample[0], sample[1]]);
            sample.copy_from_slice(&(-pcm / 2).to_le_bytes());
        }
        doc.apply_wav(WavPlacement::new(&alternate, "take", 400).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"trim_clip","id":"lead","start":220,"end":frame_end(frames,200)}),
            json!({"op":"trim_clip","id":"take","start":440,"end":frame_end(frames,400)}),
            json!({"op":"set_clip","id":"take","muted":true}),
        ])
        .unwrap();
        doc
    }

    fn frame_end(frames: u32, offset: u32) -> u32 {
        frames + offset - 10
    }

    fn edit() -> PunchAudioRange {
        PunchAudioRange {
            target: "lead".into(),
            take: "take".into(),
            start: 351,
            end: 817,
            take_from: 54,
        }
    }

    #[test]
    fn punch_reuses_both_assets_and_changes_only_the_reviewed_samples() {
        let mut doc = fixture(48_000, 1500);
        let original = doc.inspect();
        let edit = edit();
        let describe = doc.preview_punch_audio_range(&edit).unwrap();
        let audition = doc
            .audition_punch_audio_range(&edit, PunchAudition::AfterBeginning, || false)
            .unwrap();
        let before = doc
            .bounce_wav_with_depth(Some(220), Some(1000), WavDepth::Float32)
            .unwrap();
        assert_eq!(doc.inspect(), original);
        let [a, b] = [
            describe["audition"]["beginning"][0].as_u64().unwrap(),
            describe["audition"]["beginning"][1].as_u64().unwrap(),
        ]
        .map(|x| x as u32);
        let target = &doc.audio.as_ref().unwrap().clips[0];
        let take = &doc.audio.as_ref().unwrap().clips[1];
        let target_asset = target.asset.clone();
        let take_asset = take.asset.clone();
        let raw_take = doc.audio_assets.0.get(&take_asset).unwrap().clone();
        let take_pcm = raw_take.samples(94, 466);
        doc.punch_audio_range(&edit).unwrap();
        let after = doc
            .bounce_wav_with_depth(Some(220), Some(1000), WavDepth::Float32)
            .unwrap();
        let header = WavDepth::Float32.header_bytes();
        let from = header + ((351 - 220) * 8) as usize;
        let stop = header + ((817 - 220) * 8) as usize;
        assert_eq!(after[..from], before[..from]);
        assert_eq!(after[stop..], before[stop..]);
        for (expected, actual) in take_pcm
            .chunks_exact(2)
            .zip(after[from..stop].chunks_exact(4))
        {
            assert_eq!(
                f32::from_le_bytes(actual.try_into().unwrap()),
                f32::from(i16::from_le_bytes(expected.try_into().unwrap())) / 32768.0
            );
        }
        assert_eq!(doc.render_mix_audition(a, b, || false).unwrap(), audition);
        let audio = doc.audio.as_ref().unwrap();
        assert_eq!(audio.clips[0].id, "lead");
        assert_eq!(audio.clips[2].asset, target_asset);
        assert_eq!(audio.clips[1].asset, take_asset);
        assert_eq!(audio.clips[3].id, "take");
        assert!(audio.clips[3].muted);
        assert_eq!(doc.audio_assets.0.len(), 2);
        assert_eq!(
            doc.read_mixer().unwrap()["tracks"][0]["clips"],
            json!(["lead", "punch-1", "punch-2"])
        );
    }

    #[test]
    fn long_punch_has_two_bounded_auditions_and_respects_protected_clips() {
        let mut doc = fixture(44_100, 500_000);
        let mut edit = edit();
        edit.end = 460_000;
        let plan = doc.preview_punch_audio_range(&edit).unwrap();
        assert_eq!(plan["frames"], 459_649);
        let width = |name: &str| {
            let range = &plan["audition"][name];
            range[1].as_u64().unwrap() - range[0].as_u64().unwrap()
        };
        assert_eq!(width("beginning"), 352_800);
        assert_eq!(width("ending"), 352_800);
        assert_ne!(plan["audition"]["beginning"], plan["audition"]["ending"]);
        doc.edit(&[json!({"op":"fade_clip","id":"lead","side":"in","length":64})])
            .unwrap();
        assert!(
            doc.preview_punch_audio_range(&edit)
                .unwrap_err()
                .contains("fades")
        );

        let mut doc = fixture(44_100, 1600);
        let edit = super::tests::edit();
        doc.edit(&[json!({"op":"set_clip","id":"take","muted":false})])
            .unwrap();
        assert!(
            doc.preview_punch_audio_range(&edit)
                .unwrap_err()
                .contains("Mute the alternate take")
        );
        doc.edit(&[json!({"op":"set_clip","id":"take","muted":true,"locked":true})])
            .unwrap();
        assert!(
            doc.preview_punch_audio_range(&edit)
                .unwrap_err()
                .contains("locked")
        );
    }
}
