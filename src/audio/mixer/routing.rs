use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{Address, Channel, Mixer, Sidechain, sidechain};
use crate::{Document, audio::Audio, valid_layer_id};

pub const MAX_MIX_BUSES: usize = 16;
pub const MAX_MIX_SENDS: usize = 4;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bus {
    pub(super) name: String,
    #[serde(default, skip_serializing_if = "Channel::is_default")]
    pub(super) mix: Channel,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Send {
    pub(super) bus: String,
    pub(super) gain_db: f64,
    #[serde(default)]
    pub(super) pre_fader: bool,
    #[serde(default)]
    pub(super) mute: bool,
}

impl Channel {
    pub(super) fn output_bus(&self) -> Option<&str> {
        self.output.as_deref()?.strip_prefix("bus:")
    }

    pub(super) fn bus_edges(&self) -> impl Iterator<Item = &str> {
        self.output_bus()
            .into_iter()
            .chain(self.sends.iter().map(|send| send.bus.as_str()))
    }
}

impl Mixer {
    pub(super) fn sidechains(&self) -> impl Iterator<Item = &Sidechain> {
        self.audio
            .values()
            .chain(self.beats.values())
            .chain(self.buses.values().map(|bus| &bus.mix))
            .filter_map(|channel| channel.sidechain.as_ref())
    }

    pub(super) fn has_sidechain(&self) -> bool {
        self.sidechains().next().is_some()
    }

    fn validate_sidechains(&self) -> Result<(), String> {
        if !self.has_sidechain() {
            return Ok(());
        }
        if self.sidechains().any(|sc| {
            matches!(Address::parse(&sc.key), Ok(Address::Bus(id)) if !self.buses.contains_key(id))
        }) {
            return Err("sidechain references an unknown mixer bus".into());
        }
        let nodes = self
            .audio
            .iter()
            .map(|(id, mix)| (Address::Audio(id).id(), mix))
            .chain(
                self.beats
                    .iter()
                    .map(|(&id, mix)| (Address::Beats(id).id(), mix)),
            )
            .chain(
                self.buses
                    .iter()
                    .map(|(id, bus)| (Address::Bus(id).id(), &bus.mix)),
            )
            .collect::<Vec<_>>();
        sidechain::order(&nodes)?;
        Ok(())
    }

    pub(super) fn validate_routing(&self) -> Result<(), String> {
        if self.buses.len() > MAX_MIX_BUSES
            || self
                .buses
                .iter()
                .any(|(id, bus)| !valid_layer_id(id) || !valid_name(&bus.name))
        {
            return Err("invalid mixer bus ID, name, or count".into());
        }
        if self.master.output.is_some() || !self.master.sends.is_empty() {
            return Err("master has no output routing or sends".into());
        }
        for channel in self
            .audio
            .values()
            .chain(self.beats.values())
            .chain(self.buses.values().map(|bus| &bus.mix))
        {
            if channel
                .output
                .as_deref()
                .is_some_and(|out| out != "none" && channel.output_bus().is_none())
            {
                return Err("mixer output must be master, none, or bus:ID".into());
            }
            if channel.bus_edges().any(|id| !self.buses.contains_key(id)) {
                return Err("mixer route references an unknown bus".into());
            }
            let mut targets = BTreeSet::new();
            if channel.sends.len() > MAX_MIX_SENDS
                || channel.sends.iter().any(|send| {
                    !(-144.0..=12.0).contains(&send.gain_db) || !targets.insert(send.bus.as_str())
                })
            {
                return Err(
                    "mixer sends require up to four unique buses and gain from -144 to 12 dB"
                        .into(),
                );
            }
        }
        if self.buses.values().any(|bus| bus.mix.solo) {
            return Err("solo source tracks feeding a bus".into());
        }
        self.bus_order()?;
        self.validate_sidechains()
    }

    pub(super) fn bus_order(&self) -> Result<Vec<&str>, String> {
        fn visit<'a>(
            mixer: &'a Mixer,
            id: &'a str,
            active: &mut BTreeSet<&'a str>,
            done: &mut BTreeSet<&'a str>,
            result: &mut Vec<&'a str>,
        ) -> Result<(), String> {
            if done.contains(id) {
                return Ok(());
            }
            if !active.insert(id) {
                return Err("cyclic mixer bus routing".into());
            }
            let bus = mixer.buses.get(id).ok_or("unknown mixer bus")?;
            for target in bus.mix.bus_edges() {
                visit(mixer, target, active, done, result)?;
            }
            active.remove(id);
            done.insert(id);
            result.push(id);
            Ok(())
        }
        let mut active = BTreeSet::new();
        let mut done = BTreeSet::new();
        let mut result = Vec::with_capacity(self.buses.len());
        for id in self.buses.keys() {
            visit(self, id, &mut active, &mut done, &mut result)?;
        }
        result.reverse();
        Ok(result)
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control)
}

impl Document {
    pub(crate) fn add_mix_bus(&mut self, id: &str, name: &str) -> Result<(), String> {
        if !valid_layer_id(id) || !valid_name(name) {
            return Err("provide a valid mixer bus ID and a name of up to 80 characters".into());
        }
        let mixer = &mut self.audio.get_or_insert_with(|| Audio::new(48_000)).mixer;
        if mixer.buses.contains_key(id) {
            return Err("a mixer bus with this ID already exists".into());
        }
        if mixer.buses.len() == MAX_MIX_BUSES {
            return Err(format!("mixer supports up to {MAX_MIX_BUSES} buses"));
        }
        mixer.buses.insert(
            id.into(),
            Bus {
                name: name.trim().into(),
                mix: Channel::default(),
            },
        );
        Ok(())
    }

    pub(crate) fn remove_mix_bus(&mut self, id: &str) -> Result<(), String> {
        let mixer = &mut self.audio.as_mut().ok_or("unknown mixer bus")?.mixer;
        let in_use = mixer
            .audio
            .values()
            .chain(mixer.beats.values())
            .chain(mixer.buses.values().map(|bus| &bus.mix))
            .any(|channel| channel.bus_edges().any(|target| target == id));
        if in_use {
            return Err("disconnect incoming mixer routes before removing this bus".into());
        }
        let key = Address::Bus(id).id();
        if mixer.sidechains().any(|sidechain| sidechain.key == key) {
            return Err("disconnect sidechain keys before removing this bus".into());
        }
        mixer.buses.remove(id).ok_or("unknown mixer bus")?;
        Ok(())
    }
}
