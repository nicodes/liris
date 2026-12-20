use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    AUDIO_MAX_END, AUDIO_MAX_GAIN_DB, AUDIO_MIN_GAIN_DB, Address, Audio, Channel, Document,
    MIXER_MAX_KEYS, Mixer, render::Automation,
};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hold {
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) value: f64,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Lane {
    Gain,
    Pan,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteMixRange {
    track: String,
    lane: Lane,
    start: u32,
    end: u32,
    value: f64,
}

pub(super) fn validate_holds(holds: &[Hold], values: RangeInclusive<f64>) -> Result<(), String> {
    if holds.len() > MIXER_MAX_KEYS {
        return Err(format!(
            "A mixer lane can hold at most {MIXER_MAX_KEYS} automation ranges"
        ));
    }
    if holds.windows(2).any(|pair| pair[0].end > pair[1].start)
        || holds.iter().any(|hold| {
            hold.start >= hold.end || hold.end > AUDIO_MAX_END || !values.contains(&hold.value)
        })
    {
        return Err(
            "Automation holds require ordered disjoint sample ranges and bounded values".into(),
        );
    }
    Ok(())
}

fn replace(holds: &[Hold], hold: Hold) -> Vec<Hold> {
    let mut replacement = Vec::with_capacity(holds.len() + 2);
    for &saved in holds {
        if saved.end <= hold.start || saved.start >= hold.end {
            replacement.push(saved);
            continue;
        }
        if saved.start < hold.start {
            replacement.push(Hold {
                end: hold.start,
                ..saved
            });
        }
        if saved.end > hold.end {
            replacement.push(Hold {
                start: hold.end,
                ..saved
            });
        }
    }
    replacement.push(hold);
    replacement.sort_by_key(|range| range.start);
    let mut merged: Vec<Hold> = Vec::with_capacity(replacement.len());
    for range in replacement {
        if let Some(previous) = merged.last_mut()
            && previous.end == range.start
            && previous.value.to_bits() == range.value.to_bits()
        {
            previous.end = range.end;
        } else {
            merged.push(range);
        }
    }
    merged
}

impl Document {
    fn plan_mix_range(&self, edit: &WriteMixRange) -> Result<(Channel, Value), String> {
        if self.timeline.is_some() {
            return Err("Mixer automation range writing requires an Audio project".into());
        }
        let range = Hold {
            start: edit.start,
            end: edit.end,
            value: edit.value,
        };
        let values = match edit.lane {
            Lane::Gain => AUDIO_MIN_GAIN_DB..=AUDIO_MAX_GAIN_DB,
            Lane::Pan => -1.0..=1.0,
        };
        validate_holds(&[range], values.clone())?;
        let address = Address::parse(&edit.track)?;
        let fallback = Mixer::default();
        let mixer = self.audio.as_ref().map_or(&fallback, |audio| &audio.mixer);
        let channel = mixer.channel(address);
        if let Address::Bus(id) = address
            && !mixer.buses.contains_key(id)
        {
            return Err("Unknown mixer bus".into());
        }

        let (base, keys, holds) = match edit.lane {
            Lane::Gain => (channel.gain_db, &channel.gain_keys, &channel.gain_holds),
            Lane::Pan => (channel.pan, &channel.pan_keys, &channel.pan_holds),
        };
        let result = replace(holds, range);
        validate_holds(&result, values)?;
        let sample = |frame| {
            let value = Automation::new(base, keys, holds, frame).at(frame);
            json!({"sample":frame,"value":value})
        };
        let before = edit.start.checked_sub(1).map(sample);
        let after = (edit.end < AUDIO_MAX_END).then(|| sample(edit.end));
        let report = json!({
            "track":edit.track,"lane":edit.lane,"start":edit.start,"end":edit.end,
            "frames":edit.end-edit.start,"value":edit.value,"changed":&result!=holds,
            "underlying_keys":keys.len(),
            "first_before":sample(edit.start),"last_before":sample(edit.end-1),
            "outside_before":before,"outside_after":after,
            "resulting_holds":result,
        });
        let mut updated = channel.clone();
        match edit.lane {
            Lane::Gain => updated.gain_holds = result,
            Lane::Pan => updated.pan_holds = result,
        }
        if let Address::Audio(id) = address {
            let routes = self.audio_mix_routes()?;
            let route = routes
                .iter()
                .find(|route| route.id == id)
                .ok_or("Unknown Audio mixer track")?;
            if route.locked {
                return Err("The Audio mixer track is locked".into());
            }
            if updated.splits_mono() != channel.splits_mono()
                && self.audio.as_ref().is_some_and(|audio| {
                    let mut channels = audio
                        .clips
                        .iter()
                        .filter(|clip| !clip.muted && route.members.contains(&clip.id.as_str()))
                        .map(|clip| clip.channels);
                    channels
                        .next()
                        .is_some_and(|first| channels.any(|count| count != first))
                })
            {
                return Err("Cannot change the pan routing of a track that mixes mono and stereo clips without changing samples outside the range".into());
            }
        }
        Ok((updated, report))
    }

    pub(crate) fn preview_mix_range(&self, edit: &WriteMixRange) -> Result<Value, String> {
        self.plan_mix_range(edit).map(|(_, report)| report)
    }

    pub(crate) fn write_mix_range(&mut self, edit: WriteMixRange) -> Result<(), String> {
        let (channel, report) = self.plan_mix_range(&edit)?;
        if report["changed"] != true {
            return Err("The selected automation range is already saved".into());
        }
        let address = Address::parse(&edit.track)?;
        if matches!(address, Address::Audio(_)) && self.tracks.is_none() {
            self.save_audio_tracks()?;
        }
        self.audio
            .get_or_insert_with(|| Audio::new(48_000))
            .mixer
            .set_channel(address, channel);
        Ok(())
    }
}
