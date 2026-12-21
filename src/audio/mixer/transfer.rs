use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    AUDIO_MAX_END, Address, Audio, Channel, Document, Key, Mixer,
    render::Automation,
    write::{Hold, Lane, Ramp, replace},
};

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Copy,
    Move,
    Clear,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TransferMixAutomation {
    action: Action,
    source: String,
    lane: Lane,
    start: u32,
    end: u32,
    destination: Option<String>,
    at: Option<u32>,
    #[serde(default)]
    replace: bool,
}

struct LaneData<'a> {
    base: f64,
    keys: &'a [Key],
    holds: &'a [Hold],
}

impl Lane {
    fn data(self, channel: &Channel) -> LaneData<'_> {
        let (base, keys, holds) = match self {
            Self::Gain => (channel.gain_db, &channel.gain_keys, &channel.gain_holds),
            Self::Pan => (channel.pan, &channel.pan_keys, &channel.pan_holds),
        };
        LaneData { base, keys, holds }
    }

    fn install(self, channel: &mut Channel, holds: Vec<Hold>) {
        match self {
            Self::Gain => channel.gain_holds = holds,
            Self::Pan => channel.pan_holds = holds,
        }
    }
}

impl LaneData<'_> {
    fn sample(&self, frame: u32) -> f64 {
        Automation::new(self.base, self.keys, self.holds, frame).at(frame)
    }

    fn segments(&self, start: u32, end: u32) -> Vec<Hold> {
        let mut result = Vec::new();
        let mut first = start;
        while first < end {
            let hold_index = self.holds.partition_point(|hold| hold.end <= first);
            let next_hold = self.holds.get(hold_index);
            if let Some(hold) = next_hold.filter(|hold| hold.start <= first) {
                let stop = end.min(hold.end);
                result.push(hold.slice(first, stop));
                first = stop;
                continue;
            }
            let key_index = self.keys.partition_point(|key| key.frame <= first);
            let left = key_index.checked_sub(1).map_or(
                Key {
                    frame: 0,
                    value: self.base,
                },
                |index| self.keys[index],
            );
            let right = self.keys.get(key_index);
            let stop = end
                .min(next_hold.map_or(end, |hold| hold.start))
                .min(right.map_or(end, |key| key.frame));
            result.push(Hold {
                start: first,
                end: stop,
                value: left.value,
                ramp: right.map(|key| Ramp {
                    end_value: key.value,
                    span: key.frame - left.frame,
                    phase: first - left.frame,
                }),
            });
            first = stop;
        }
        result
    }

    fn contains_automation(&self, start: u32, end: u32) -> bool {
        self.keys
            .iter()
            .any(|key| (start..end).contains(&key.frame))
            || self
                .holds
                .iter()
                .any(|hold| hold.start < end && start < hold.end)
            || self.segments(start, end).iter().any(|segment| {
                segment.at(segment.start) != self.base || segment.at(segment.end - 1) != self.base
            })
    }

    fn edges(&self, start: u32, end: u32) -> Value {
        json!({
            "before_range": start.checked_sub(1).map(|at| self.sample(at)),
            "first": self.sample(start),
            "last": self.sample(end - 1),
            "after_range": (end < AUDIO_MAX_END).then(|| self.sample(end)),
        })
    }
}

struct Plan<'a> {
    updates: Vec<(Address<'a>, Channel)>,
    report: Value,
}

impl Document {
    fn transfer_channel<'a>(
        &self,
        mixer: &'a Mixer,
        address: Address<'_>,
        writing: bool,
    ) -> Result<&'a Channel, String> {
        match address {
            Address::Bus(id) if !mixer.buses.contains_key(id) => {
                return Err("Unknown mixer bus".into());
            }
            Address::Audio(id) => {
                let routes = self.audio_mix_routes()?;
                let route = routes
                    .iter()
                    .find(|route| route.id == id)
                    .ok_or("Unknown Audio mixer track")?;
                if writing && route.locked {
                    return Err("The Audio mixer track is locked".into());
                }
            }
            _ => {}
        }
        Ok(mixer.channel(address))
    }

    fn validate_transfer_channel(
        &self,
        address: Address<'_>,
        before: &Channel,
        after: &Channel,
    ) -> Result<(), String> {
        if let Address::Audio(id) = address
            && before.splits_mono() != after.splits_mono()
            && let Some(audio) = &self.audio
        {
            let routes = self.audio_mix_routes()?;
            let route = routes
                .iter()
                .find(|route| route.id == id)
                .ok_or("Unknown Audio mixer track")?;
            if audio.clips.iter().any(|clip| {
                clip.channels == 1 && !clip.muted && route.members.contains(&clip.id.as_str())
            }) {
                return Err(
                    "This pan transfer would change mono routing outside the selected range".into(),
                );
            }
        }
        after.validate()
    }

    fn plan_mix_transfer<'a>(&self, edit: &'a TransferMixAutomation) -> Result<Plan<'a>, String> {
        if self.timeline.is_some() {
            return Err("Mixer automation transfer requires an Audio project".into());
        }
        if edit.start >= edit.end || edit.end > AUDIO_MAX_END {
            return Err("Use a nonempty half-open sample range within Audio session limits".into());
        }
        let frames = edit.end - edit.start;
        let source_address = Address::parse(&edit.source)?;
        let fallback = Mixer::default();
        let mixer = self.audio.as_ref().map_or(&fallback, |audio| &audio.mixer);
        let source = self.transfer_channel(mixer, source_address, edit.action != Action::Copy)?;
        let lane = edit.lane.data(source);
        let clear = edit.action != Action::Copy && lane.contains_automation(edit.start, edit.end);
        let mut cleared = source.clone();
        if clear {
            edit.lane.install(
                &mut cleared,
                replace(
                    lane.holds,
                    edit.start,
                    edit.end,
                    &[Hold {
                        start: edit.start,
                        end: edit.end,
                        value: lane.base,
                        ramp: None,
                    }],
                ),
            );
        }

        let mut updates = Vec::new();
        let mut target = None;
        let mut blocked = None;
        let mut write_source = clear;
        if edit.action == Action::Clear {
            if edit.destination.is_some() || edit.at.is_some() || edit.replace {
                return Err("Clear takes only the source lane and range".into());
            }
        } else {
            let destination_address = Address::parse(
                edit.destination
                    .as_deref()
                    .ok_or("Provide a destination track for copy or move")?,
            )?;
            let at = edit
                .at
                .ok_or("Provide a destination start sample for copy or move")?;
            let end = at
                .checked_add(frames)
                .filter(|&end| end <= AUDIO_MAX_END)
                .ok_or("Destination range exceeds Audio session limits")?;
            let same = destination_address.id() == source_address.id();
            if same && at == edit.start {
                return Err("Choose a different destination from the source range".into());
            }
            if same && edit.action == Action::Move && at < edit.end && edit.start < end {
                return Err(
                    "Moving into an overlapping range of the same lane is ambiguous".into(),
                );
            }
            let destination = self.transfer_channel(mixer, destination_address, true)?;
            let previous = edit.lane.data(destination);
            let occupied = previous.contains_automation(at, end);
            if occupied && !edit.replace {
                blocked = Some(
                    "Destination contains automation. Review again with explicit replacement enabled",
                );
            }
            let segments: Vec<_> = lane
                .segments(edit.start, edit.end)
                .into_iter()
                .map(|part| Hold {
                    start: at + (part.start - edit.start),
                    end: at + (part.end - edit.start),
                    ..part
                })
                .collect();
            let mut updated = if same {
                cleared.clone()
            } else {
                destination.clone()
            };
            let current = edit.lane.data(&updated);
            let ranges = replace(current.holds, at, end, &segments);
            if occupied
                || segments.iter().any(|part| {
                    part.at(part.start) != current.base || part.at(part.end - 1) != current.base
                })
            {
                edit.lane.install(&mut updated, ranges);
            }
            self.validate_transfer_channel(destination_address, destination, &updated)?;
            target = Some(json!({
                "track":destination_address.id(), "start":at, "end":end, "occupied":occupied,
                "segments":segments, "before":previous.edges(at,end),
                "after":edit.lane.data(&updated).edges(at,end),
            }));
            if &updated != destination {
                updates.push((destination_address, updated));
            }
            write_source &= !same;
        }
        if write_source && &cleared != source {
            self.validate_transfer_channel(source_address, source, &cleared)?;
            updates.push((source_address, cleared.clone()));
        }
        let final_source = updates
            .iter()
            .find(|(address, _)| address.id() == source_address.id())
            .map_or(source, |(_, updated)| updated);
        Ok(Plan {
            report: json!({
                "action":edit.action, "lane":edit.lane, "frames":frames,
                "changed":!updates.is_empty(), "blocked":blocked,
                "source":{
                    "track":source_address.id(), "start":edit.start, "end":edit.end,
                    "before":lane.edges(edit.start,edit.end),
                    "reset":clear.then_some(lane.base),
                    "after":edit.lane.data(final_source).edges(edit.start,edit.end),
                },
                "destination":target,
            }),
            updates,
        })
    }

    pub(crate) fn preview_mix_transfer(
        &self,
        edit: &TransferMixAutomation,
    ) -> Result<Value, String> {
        self.plan_mix_transfer(edit).map(|plan| plan.report)
    }

    pub(crate) fn transfer_mix_automation(
        &mut self,
        edit: TransferMixAutomation,
    ) -> Result<(), String> {
        let plan = self.plan_mix_transfer(&edit)?;
        if let Some(reason) = plan.report["blocked"].as_str() {
            return Err(reason.to_owned());
        }
        if plan.updates.is_empty() {
            return Err("The selected lane already has these saved values".into());
        }
        if plan
            .updates
            .iter()
            .any(|(address, _)| matches!(address, Address::Audio(_)))
            && self.tracks.is_none()
        {
            self.save_audio_tracks()?;
        }
        let audio = self.audio.get_or_insert_with(|| Audio::new(48_000));
        for (address, channel) in plan.updates {
            audio.mixer.set_channel(address, channel);
        }
        Ok(())
    }
}
