use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Address, Channel};
use crate::{
    Document,
    audio::{AUDIO_MAX_CLIPS, Clip, WavPlacement, Wave, digest, validate_id, wav::Format},
};

const MAX_NEW_WAV_BYTES: usize = 32 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SplitAudioTrackMono {
    source: String,
    left: String,
    right: String,
    left_name: Option<String>,
    right_name: Option<String>,
}

struct SplitPlan<'a> {
    source: &'a Channel,
    names: [&'a str; 2],
    position: usize,
    clips: Vec<(&'a Clip, [String; 2])>,
    new_wav_bytes: usize,
    rate: u32,
    excluded_by_solo: bool,
}

impl Document {
    fn plan_split_audio_track_mono<'a>(
        &'a self,
        edit: &'a SplitAudioTrackMono,
    ) -> Result<SplitPlan<'a>, String> {
        if self.timeline.is_some() {
            return Err("Split to mono requires an Audio project without a video timeline".into());
        }
        let names = [
            edit.left_name.as_deref().unwrap_or("Left channel"),
            edit.right_name.as_deref().unwrap_or("Right channel"),
        ];
        let position = self.check_audio_split_tracks(
            &edit.source,
            [(&edit.left, names[0]), (&edit.right, names[1])],
        )?;
        let audio = self
            .audio
            .as_ref()
            .ok_or("The project has no Audio tracks")?;
        let route = self
            .audio_mix_routes()?
            .into_iter()
            .find(|route| route.id == edit.source)
            .ok_or("Unknown source Audio track")?;
        let source_address = Address::Audio(&edit.source);
        let source = audio.mixer.channel(source_address);
        if source.mute {
            return Err(
                "The source Audio track is muted. Unmute it before a replacement split".into(),
            );
        }
        if source.pan != 0.0
            || !source.pan_keys.is_empty()
            || !source.pan_holds.is_empty()
            || source.low_pass_hz != 0
            || source.echo.is_some()
            || !source.inserts.is_empty()
            || !source.sends.is_empty()
            || source.output.is_some()
            || source.sidechain.is_some()
            || audio
                .mixer
                .sidechains()
                .any(|sidechain| sidechain.key == source_address.id())
        {
            return Err("Split to mono requires a centered, direct-master track without pan automation, inserts, effects, sends or sidechain routing".into());
        }
        if route.members.is_empty() {
            return Err("Choose a track containing stereo WAV clips".into());
        }
        if audio.clips.len() + route.members.len() * 2 > AUDIO_MAX_CLIPS {
            return Err(format!(
                "Splitting would exceed the {AUDIO_MAX_CLIPS} audio clip limit"
            ));
        }

        let mut clips = Vec::with_capacity(route.members.len());
        let mut unique = BTreeSet::new();
        let mut new_wav_bytes = 0;
        let taken: BTreeSet<_> = audio.clips.iter().map(|clip| clip.id.as_str()).collect();
        for (ordinal, clip) in audio
            .clips
            .iter()
            .filter(|clip| route.members.contains(&clip.id.as_str()))
            .enumerate()
        {
            clip.require_unlocked()?;
            clip.require_unlinked()?;
            if clip.channels != 2 {
                return Err(format!(
                    "Clip {:?} is not stereo. Split only whole stereo tracks",
                    clip.id
                ));
            }
            if clip.window_link.is_some()
                || clip.retime_source.is_some()
                || clip.external_bounce.is_some()
                || clip.bwf.is_some()
                || clip.gain_original_source.is_some()
            {
                return Err(format!(
                    "Clip {:?} has link, timecode, retime or rendered-source metadata that cannot travel to two mono sources",
                    clip.id
                ));
            }
            let out = [&edit.left, &edit.right].map(|id| format!("{id}-clip-{}", ordinal + 1));
            for id in &out {
                validate_id(id)?;
                if taken.contains(id.as_str()) {
                    return Err(format!("Output audio clip ID {id:?} already exists"));
                }
            }
            if unique.insert(&clip.asset) {
                let wave = self
                    .audio_assets
                    .0
                    .get(&clip.asset)
                    .ok_or("Missing original WAV source")?;
                let channel_bytes = wave.format.frames as usize * wave.format.depth.sample_bytes();
                new_wav_bytes +=
                    2 * (wave.format.depth.header_bytes() + channel_bytes + channel_bytes % 2);
                if new_wav_bytes > MAX_NEW_WAV_BYTES {
                    return Err(
                        "Split WAV sources would exceed the 32 MiB preparation limit".into(),
                    );
                }
            }
            clips.push((clip, out));
        }
        Ok(SplitPlan {
            source,
            names,
            position,
            clips,
            new_wav_bytes,
            rate: audio.sample_rate,
            excluded_by_solo: !source.audible(audio.mixer.any_solo()),
        })
    }

    pub(crate) fn preview_split_audio_track_mono(
        &self,
        edit: &SplitAudioTrackMono,
    ) -> Result<Value, String> {
        let plan = self.plan_split_audio_track_mono(edit)?;
        Ok(json!({
            "source":edit.source,"sample_rate":plan.rate,
            "original":{"muted_before":plan.source.mute,"muted_after":true,"solo_before":plan.source.solo,"solo_after":false,"excluded_by_solo_before":plan.excluded_by_solo},
            "outputs":[
                {"track":edit.left,"name":plan.names[0],"pan":-1,"muted":false,"solo":plan.source.solo,"solo_safe":plan.source.solo_safe,"channels":1,"gain_db":plan.source.gain_db,
                 "gain_keys":plan.source.gain_keys.len(),"gain_ranges":plan.source.gain_holds.len()},
                {"track":edit.right,"name":plan.names[1],"pan":1,"muted":false,"solo":plan.source.solo,"solo_safe":plan.source.solo_safe,"channels":1,"gain_db":plan.source.gain_db,
                 "gain_keys":plan.source.gain_keys.len(),"gain_ranges":plan.source.gain_holds.len()}
            ],
            "clips":plan.clips.iter().map(|(clip,ids)| json!({
                "source":clip.id,"left":ids[0],"right":ids[1],"start":clip.start,"end":clip.end(),
                "offset":clip.offset,"source_frames":clip.source_frames,"depth":clip.bit_depth.as_str(),
                "muted":clip.muted,
            })).collect::<Vec<_>>(),
            "maximum_new_wav_bytes":plan.new_wav_bytes,
            "saves_track_layout":self.tracks.is_none()
        }))
    }

    pub(crate) fn split_audio_track_mono(
        &mut self,
        edit: SplitAudioTrackMono,
    ) -> Result<(), String> {
        let plan = self.plan_split_audio_track_mono(&edit)?;
        let mut assets = BTreeMap::<_, [Wave; 2]>::new();
        let mut placements = Vec::with_capacity(plan.clips.len() * 2);
        let mut members = [Vec::new(), Vec::new()];
        for (original, ids) in plan.clips {
            let asset = original.asset.as_str();
            let waves = match assets.entry(asset) {
                std::collections::btree_map::Entry::Occupied(waves) => waves.into_mut(),
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let raw = self
                        .audio_assets
                        .0
                        .get(asset)
                        .ok_or("Missing original WAV source")?;
                    slot.insert([mono_wave(raw, 0)?, mono_wave(raw, 1)?])
                }
            };
            for (index, (wave, id)) in waves.iter().zip(ids).enumerate() {
                let mut clip = original.clone();
                clip.id = id.clone();
                clip.channels = 1;
                clip.asset = digest(&wave.bytes);
                clip.recorded_take = None;
                clip.validate()?;
                members[index].push(id);
                placements.push(WavPlacement {
                    clip,
                    wave: wave.clone(),
                    track: None,
                });
            }
        }
        drop(assets);
        let position = plan.position;
        let names = plan.names.map(str::to_owned);
        let channels = [-1.0, 1.0].map(|pan| Channel {
            pan,
            ..plan.source.clone()
        });
        let original = Channel {
            mute: true,
            solo: false,
            ..plan.source.clone()
        };
        if self.tracks.is_none() {
            self.save_audio_tracks()?;
        }
        for (index, ((id, name), member_ids)) in [&edit.left, &edit.right]
            .into_iter()
            .zip(names)
            .zip(members)
            .enumerate()
        {
            self.add_audio_derived_track(id.clone(), name, member_ids, position + index)?;
        }
        for placement in placements {
            self.apply_wav(placement)?;
        }
        let mixer = &mut self.audio_mut()?.mixer;
        mixer.set_channel(Address::Audio(&edit.source), original);
        mixer.set_channel(Address::Audio(&edit.left), channels[0].clone());
        mixer.set_channel(Address::Audio(&edit.right), channels[1].clone());
        Ok(())
    }
}

fn mono_wave(wave: &Wave, channel: usize) -> Result<Wave, String> {
    let depth = wave.format.depth.sample_bytes();
    let mut output = Vec::with_capacity(wave.format.frames as usize * depth);
    for frame in wave.samples(0, wave.format.frames).chunks_exact(2 * depth) {
        output.extend_from_slice(&frame[channel * depth..(channel + 1) * depth]);
    }
    Wave::from_samples(
        Format {
            channels: 1,
            ..wave.format
        },
        &output,
        true,
    )
}
