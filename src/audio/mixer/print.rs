use serde::Deserialize;
use serde_json::{Value, json};

use super::{Address, Channel, inserts, render};
use crate::{
    Document,
    audio::{
        AUDIO_MAX_CLIPS, AUDIO_MAX_END, Format, WAV_IMPORT_MAX_BYTES, WavDepth, WavPlacement, Wave,
        header, validate_id,
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrintAudioTrack {
    source: String,
    track: String,
    clip: String,
    name: String,
    tail_samples: Option<u32>,
}

struct PrintPlan<'a> {
    members: Vec<&'a str>,
    channel: &'a Channel,
    position: usize,
    start: u32,
    source_end: u32,
    end: u32,
    minimum_tail: u32,
    session_end: u32,
    format: Format,
}

impl Document {
    fn plan_audio_track_print<'a>(
        &'a self,
        edit: &PrintAudioTrack,
    ) -> Result<PrintPlan<'a>, String> {
        if self.timeline.is_some() {
            return Err("Track print requires an Audio session without a video timeline".into());
        }
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let position = self.check_audio_print_track(&edit.source, &edit.track, &edit.name)?;
        validate_id(&edit.clip)?;
        if audio.clips.len() >= AUDIO_MAX_CLIPS {
            return Err(format!(
                "track print exceeds the {AUDIO_MAX_CLIPS} clip limit"
            ));
        }
        if audio.clips.iter().any(|clip| clip.id == edit.clip) {
            return Err(format!("duplicate audio clip ID {:?}", edit.clip));
        }
        let route = self
            .audio_mix_routes()?
            .into_iter()
            .find(|route| route.id == edit.source)
            .ok_or("unknown saved Audio track")?;
        let channel = audio.mixer.channel(Address::Audio(&edit.source));
        if !channel.audible(audio.mixer.any_solo()) {
            return Err("Print an audible track. The source is muted or excluded by solo.".into());
        }
        if channel.sidechain.is_some()
            || audio
                .mixer
                .sidechains()
                .any(|settings| settings.key == Address::Audio(&edit.source).id())
        {
            return Err("track print cannot move a strip that uses or keys a sidechain".into());
        }
        if channel.sends.iter().any(|send| send.pre_fader) {
            return Err("track print requires post-fader sends on the source".into());
        }
        if channel.output.as_deref() == Some("none")
            && channel
                .sends
                .iter()
                .all(|send| send.mute || send.gain_db <= -144.0)
        {
            return Err("track print requires an active output or post-fader send".into());
        }
        if inserts::nonlinear(&channel.inserts) {
            return Err(
                "track print requires finite effect history. Bypass the active rectifier first."
                    .into(),
            );
        }
        let mut start = AUDIO_MAX_END;
        let mut source_end = 0;
        let mut work = 0;
        let mut mono = false;
        for clip in audio
            .clips
            .iter()
            .filter(|clip| !clip.muted && route.members.contains(&clip.id.as_str()))
        {
            clip.require_unlocked()?;
            clip.require_unlinked()?;
            start = start.min(clip.start);
            source_end = source_end.max(clip.end());
            work += u64::from(clip.length);
            mono |= clip.channels == 1;
        }
        if source_end <= start {
            return Err("the source track has no audible clips to print".into());
        }
        let minimum_tail = channel.tail_frames(audio.sample_rate) as u32;
        let tail = edit.tail_samples.unwrap_or(minimum_tail);
        if tail < minimum_tail {
            return Err(format!(
                "this source requires at least {minimum_tail} tail samples"
            ));
        }
        let end = source_end
            .checked_add(tail)
            .filter(|&end| end <= AUDIO_MAX_END)
            .ok_or("track print exceeds the session sample limit")?;
        let format = Format {
            sample_rate: audio.sample_rate,
            channels: 2,
            depth: WavDepth::Float32,
            frames: end - start,
        };
        if format.frames as usize * format.stride() + format.depth.header_bytes()
            > WAV_IMPORT_MAX_BYTES
        {
            return Err("printed WAV exceeds the 16 MiB source limit".into());
        }
        let split_mono = mono && channel.splits_mono();
        render::check_track_print_work(
            channel,
            audio.sample_rate,
            split_mono,
            format.frames,
            work,
        )?;
        let (_, session_end) = audio.bounce_range(None, None)?;
        Ok(PrintPlan {
            members: route.members,
            channel,
            position,
            start,
            source_end,
            end,
            minimum_tail,
            session_end,
            format,
        })
    }

    pub(crate) fn preview_audio_track_print(
        &self,
        edit: &PrintAudioTrack,
    ) -> Result<Value, String> {
        let plan = self.plan_audio_track_print(edit)?;
        Ok(json!({
            "source":edit.source,"track":edit.track,"clip":edit.clip,"name":edit.name,
            "source_muted_after":true,"source_solo_after":false,"output":plan.channel.output.as_deref().unwrap_or("master"),
            "sends":plan.channel.sends,"solo":plan.channel.solo,"solo_safe":plan.channel.solo_safe,
            "start":plan.start,"source_end":plan.source_end,"end":plan.end,
            "tail_samples":plan.end-plan.source_end,"minimum_tail_samples":plan.minimum_tail,
            "session_end_before":plan.session_end,"session_end_after":plan.session_end.max(plan.end),
            "sample_rate":plan.format.sample_rate,"channels":2,"bit_depth":"32f"
        }))
    }

    pub(crate) fn print_audio_track(&mut self, edit: PrintAudioTrack) -> Result<(), String> {
        let plan = self.plan_audio_track_print(&edit)?;
        let mut buffer = header(plan.format);
        buffer
            .try_reserve_exact(plan.format.frames as usize * plan.format.stride())
            .map_err(|err| format!("cannot allocate printed WAV: {err}"))?;
        let audio = self.audio.as_ref().expect("validated Audio session");
        render::print_track(
            self,
            audio,
            plan.channel,
            &plan.members,
            plan.start..plan.end,
            |frame| {
                for sample in frame {
                    if !sample.is_finite() {
                        return Err("track print produced a nonfinite sample".into());
                    }
                    plan.format
                        .depth
                        .encode(sample, &mut buffer, "track print")?;
                }
                Ok(())
            },
        )?;
        let placement =
            WavPlacement::from_wave(Wave::from_normalized(buffer)?, None, &edit.clip, plan.start)?;
        let mut original = plan.channel.clone();
        let printed = Channel {
            output: original.output.clone(),
            sends: original.sends.clone(),
            solo: original.solo,
            solo_safe: original.solo_safe,
            ..Channel::default()
        };
        original.mute = true;
        original.solo = false;
        let position = plan.position;
        self.add_audio_derived_track(edit.track.clone(), edit.name, vec![edit.clip], position)?;
        self.apply_wav(placement)?;
        let audio = self.audio_mut()?;
        audio
            .mixer
            .set_channel(Address::Audio(&edit.source), original);
        audio
            .mixer
            .set_channel(Address::Audio(&edit.track), printed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::audio::tests::tone;

    fn fixture() -> Document {
        let mut doc = Document::new(64, 64).unwrap();
        for (id, offset, stereo) in [("cue", 100, 2), ("other", 60, 2), ("mono", 330, 1)] {
            let bytes = tone(stereo, 48_000, 128);
            doc.apply_wav(WavPlacement::new(&bytes, id, offset).unwrap())
                .unwrap();
        }
        doc.save_audio_tracks().unwrap();
        doc.edit(&[
            json!({"op":"move_to_track","id":"mono","track":"audio-1"}),
            json!({"op":"add_mix_bus","id":"room","name":"Room"}),
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
                "sends":[{"bus":"room","gain_db":-6,"pre_fader":false}],"output":"master"
            }}),
        ])
        .unwrap();
        doc
    }

    fn edit(tail: Option<u32>) -> Value {
        json!({"op":"print_audio_track","source":"audio-1","track":"wet","clip":"wave","name":"Wet cue","tail_samples":tail})
    }

    fn wet(doc: &Document, start: u32, end: u32) -> Vec<u8> {
        doc.bounce_wav_with_depth(Some(start), Some(end), WavDepth::Float32)
            .unwrap()
    }

    #[test]
    fn prints_track_at_original_position_with_automation_and_exact_finite_tail() {
        let mut doc = fixture();
        doc.edit(&[
            json!({"op":"fade_clip","id":"cue","side":"out","length":13,"shape":"equal-power"}),
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
                "gain_db":-4,"pan":0.2,"low_pass_hz":2300,"echo":{"delay_ms":2,"mix":0.4},
                "gain_keys":[{"frame":170,"value":-5},{"frame":500,"value":-2}],
                "pan_keys":[{"frame":160,"value":0.5},{"frame":420,"value":-0.3}],
                "inserts":[{"effect":{"kind":"invert"}},{"effect":{"kind":"time_shift","samples":7}},
                    {"effect":{"kind":"time_shift","samples":70},"bypass":true}]
            }}),
            json!({"op":"set_mix_track","track":"bus:room","mix":{"gain_db":-3}}),
        ]).unwrap();
        let original = doc.read_mixer().unwrap();
        let source = doc.inspect()["audio"]["clips"].clone();
        let before = wet(&doc, 0, 760);
        let planned = doc.preview_edit(edit(None)).unwrap();
        assert_eq!(planned["start"], 100);
        assert_eq!(planned["source_end"], 458);
        assert_eq!(planned["minimum_tail_samples"], 135);
        assert_eq!(planned["end"], 593);
        assert_eq!(planned["session_end_before"], 458);
        assert_eq!(planned["session_end_after"], 593);
        assert_eq!(doc.read_mixer().unwrap(), original);
        assert!(
            doc.preview_edit(edit(Some(134)))
                .unwrap_err()
                .contains("at least")
        );
        doc.edit(&[edit(None)]).unwrap();
        let after = wet(&doc, 0, 760);
        let header = WavDepth::Float32.header_bytes();
        assert_eq!(&before[..header], &after[..header]);
        let decode = WavDepth::Float32.decoder();
        for (i, (a, b)) in before[header..]
            .chunks_exact(4)
            .zip(after[header..].chunks_exact(4))
            .enumerate()
        {
            assert!((decode(a) - decode(b)).abs() <= 1.2e-7, "sample {i}");
            if i / 2 < 100 || i / 2 >= 593 {
                assert_eq!(a, b, "unaffected frame {}", i / 2);
            }
        }
        assert_eq!(
            wet(&doc, 457, 620)[header..],
            after[header + 457 * 8..header + 620 * 8]
        );
        let mixer = doc.read_mixer().unwrap();
        let tracks = mixer["tracks"].as_array().unwrap();
        assert_eq!(tracks[0]["id"], "audio:wet");
        assert_eq!(tracks[0]["clips"], json!(["wave"]));
        assert_eq!(
            tracks[0]["mix"]["sends"],
            original["tracks"][0]["mix"]["sends"]
        );
        assert_eq!(tracks[1]["id"], "audio:audio-1");
        assert_eq!(tracks[1]["mix"]["mute"], true);
        assert_eq!(
            tracks[1]["mix"]["inserts"],
            original["tracks"][0]["mix"]["inserts"]
        );
        assert_eq!(tracks[2], original["tracks"][1]);
        assert_eq!(
            &doc.inspect()["audio"]["clips"].as_array().unwrap()[..3],
            source.as_array().unwrap()
        );
        assert!(doc.preview_edit(edit(None)).is_err());
    }

    #[test]
    fn transfers_solo_and_keeps_post_fader_bus_tails_outside_the_default_extent() {
        let mut doc = fixture();
        doc.edit(&[
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
                "solo":true,"output":"none","inserts":[{"effect":{"kind":"time_shift","samples":7}}]
            }}),
            json!({"op":"set_mix_track","track":"bus:room","mix":{"echo":{"delay_ms":2,"mix":0.5}}}),
        ]).unwrap();
        let before = wet(&doc, 0, 600);
        let patch = edit(None);
        let report = doc.preview_edit(patch.clone()).unwrap();
        assert_eq!(report["session_end_after"], 465);
        assert_eq!(report["source_solo_after"], false);
        doc.edit(&[patch]).unwrap();
        let mixer = doc.read_mixer().unwrap();
        assert_eq!(mixer["tracks"][0]["mix"]["solo"], true);
        assert_eq!(mixer["tracks"][1]["mix"]["solo"], false);
        assert_eq!(mixer["tracks"][1]["mix"]["mute"], true);
        let default = doc
            .bounce_wav_with_depth(None, None, WavDepth::Float32)
            .unwrap();
        let extended = wet(&doc, 0, 600);
        let header = WavDepth::Float32.header_bytes();
        assert_eq!((default.len() - header) / 8, 465);
        assert_eq!(&default[header..], &extended[header..header + 465 * 8]);
        let decode = WavDepth::Float32.decoder();
        let sample =
            |pcm: &[u8], frame: usize| decode(&pcm[header + frame * 8..header + frame * 8 + 4]);
        assert_ne!(sample(&extended, 500), 0.0);
        for (a, b) in before[header..]
            .chunks_exact(4)
            .zip(extended[header..].chunks_exact(4))
        {
            assert!((decode(a) - decode(b)).abs() <= 1.2e-7);
        }
        assert_eq!(sample(&extended, 61), 0.0);
        doc.edit(&[json!({"op":"set_mix_track","track":"audio:wet","mix":{"solo":false}})])
            .unwrap();
        assert_ne!(sample(&wet(&doc, 0, 600), 61), 0.0);
    }

    #[test]
    fn refuses_inputs_that_cannot_share_one_printed_stereo_signal() {
        let baseline = fixture();
        for (patch, message) in [
            (
                json!({"sends":[{"bus":"room","gain_db":-6,"pre_fader":true}]}),
                "post-fader",
            ),
            (
                json!({"sidechain":{"key":"beats:1","threshold_db":-18,"ratio":2,"attack_ms":10,"release_ms":150}}),
                "sidechain",
            ),
            (
                json!({"inserts":[{"effect":{"kind":"rectifier","mode":"full","mix":1,"output_db":0}}]}),
                "finite effect",
            ),
            (json!({"mute":true}), "muted"),
        ] {
            let mut doc = baseline.clone();
            doc.edit(&[json!({"op":"set_mix_track","track":"audio:audio-1","mix":patch})])
                .unwrap();
            let before = doc.inspect();
            assert!(doc.preview_edit(edit(None)).unwrap_err().contains(message));
            assert!(doc.edit(&[edit(None)]).unwrap_err().contains(message));
            assert_eq!(doc.inspect(), before);
        }
    }
}
