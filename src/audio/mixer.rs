//! Saved channel settings and the sample-clock mixer shared by every renderer.

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use super::{AUDIO_MAX_END, AUDIO_MAX_GAIN_DB, AUDIO_MIN_GAIN_DB, Audio, Document};
use crate::{present, valid_layer_id};

mod inserts;
pub(crate) mod print;
mod render;
mod reverb;
mod routing;
pub(crate) mod sidechain;
pub(crate) mod split_mono;
pub(crate) mod strip;
pub(crate) mod thin;
pub(crate) mod transfer;
pub(crate) mod write;
use inserts::Insert;
pub use inserts::mixer_effect_catalog;
pub(super) use render::{Render, RenderedChannel};
use routing::{Bus, Send};
pub use routing::{MAX_MIX_BUSES, MAX_MIX_SENDS};
use sidechain::Sidechain;
use write::Hold;

pub const MIXER_MAX_KEYS: usize = 128;
pub const MIXER_MAX_ECHO_MS: u32 = 500;
pub const MIXER_MIN_LOW_PASS_HZ: u32 = 500;
pub const MIXER_MAX_LOW_PASS_HZ: u32 = 12_000;
pub const MIXER_MAX_RENDER_WORK: u64 = 4_000_000_000;
const BEATS_TRACKS: u32 = 16;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mixer {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    audio: BTreeMap<String, Channel>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    beats: BTreeMap<u32, Channel>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    buses: BTreeMap<String, Bus>,
    #[serde(default, skip_serializing_if = "Channel::is_default")]
    master: Channel,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Channel {
    gain_db: f64,
    pan: f64,
    mute: bool,
    solo: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    solo_safe: bool,
    #[serde(deserialize_with = "keys")]
    gain_keys: Vec<Key>,
    #[serde(deserialize_with = "keys")]
    pan_keys: Vec<Key>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    gain_holds: Vec<Hold>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pan_holds: Vec<Hold>,
    low_pass_hz: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    echo: Option<Echo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sends: Vec<Send>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inserts: Vec<Insert>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    sidechain: Option<Sidechain>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Key {
    frame: u32,
    value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Echo {
    delay_ms: u32,
    mix: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetMixTrack {
    track: String,
    mix: ChannelPatch,
}

#[derive(Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
struct ChannelPatch {
    #[serde(default, deserialize_with = "present")]
    gain_db: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    pan: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    mute: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    solo: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    solo_safe: Option<bool>,
    #[serde(default, deserialize_with = "optional_keys")]
    gain_keys: Option<Vec<Key>>,
    #[serde(default, deserialize_with = "optional_keys")]
    pan_keys: Option<Vec<Key>>,
    #[serde(default, deserialize_with = "present")]
    low_pass_hz: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    echo: Option<Echo>,
    #[serde(default, deserialize_with = "present")]
    output: Option<String>,
    #[serde(default, deserialize_with = "present")]
    sends: Option<Vec<Send>>,
    #[serde(default, deserialize_with = "present")]
    inserts: Option<Vec<Insert>>,
    #[serde(default, deserialize_with = "sidechain_patch")]
    sidechain: Option<Option<Sidechain>>,
}

pub(crate) struct Route<'a> {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) members: Vec<&'a str>,
    pub(crate) locked: bool,
}

#[derive(Clone, Copy)]
enum Address<'a> {
    Master,
    Audio(&'a str),
    Beats(u32),
    Bus(&'a str),
}

impl<'a> Address<'a> {
    fn id(self) -> String {
        match self {
            Self::Master => "master".into(),
            Self::Audio(id) => format!("audio:{id}"),
            Self::Beats(track) => format!("beats:{}", track + 1),
            Self::Bus(id) => format!("bus:{id}"),
        }
    }

    fn parse(value: &'a str) -> Result<Self, String> {
        if value == "master" {
            return Ok(Self::Master);
        }
        if let Some(id) = value.strip_prefix("audio:").filter(|id| valid_layer_id(id)) {
            return Ok(Self::Audio(id));
        }
        if let Some(id) = value.strip_prefix("bus:").filter(|id| valid_layer_id(id)) {
            return Ok(Self::Bus(id));
        }
        if let Some(number) = value
            .strip_prefix("beats:")
            .and_then(|number| number.parse::<u32>().ok())
            .filter(|&number| (1..=BEATS_TRACKS).contains(&number))
        {
            return Ok(Self::Beats(number - 1));
        }
        Err("mixer track must be audio:ID, beats:1 through beats:16, bus:ID, or master".into())
    }
}

fn keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Key>, D::Error> {
    struct Keys;
    impl<'de> de::Visitor<'de> for Keys {
        type Value = Vec<Key>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "an automation list of up to {MIXER_MAX_KEYS} keys")
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<Key>, A::Error> {
            let mut keys = Vec::new();
            while let Some(key) = seq.next_element()? {
                if keys.len() == MIXER_MAX_KEYS {
                    return Err(de::Error::custom("automation lane exceeds the key limit"));
                }
                keys.push(key);
            }
            Ok(keys)
        }
    }
    deserializer.deserialize_seq(Keys)
}

fn optional_keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<Key>>, D::Error> {
    keys(deserializer).map(Some)
}

fn sidechain_patch<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<Sidechain>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

impl SetMixTrack {
    pub(crate) fn changes_solo_safe(&self) -> bool {
        self.mix.solo_safe.is_some()
    }
}

impl Channel {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn audible(&self, solo_active: bool) -> bool {
        !self.mute && (!solo_active || self.solo || self.solo_safe)
    }

    fn source_settings(&self) -> Value {
        let mut settings = json!(self);
        settings["solo_safe"] = json!(self.solo_safe);
        settings
    }

    fn patch(&mut self, patch: ChannelPatch) {
        if let Some(gain) = patch.gain_db {
            self.gain_db = gain;
        }
        if let Some(pan) = patch.pan {
            self.pan = pan;
        }
        if let Some(mute) = patch.mute {
            self.mute = mute;
        }
        if let Some(solo) = patch.solo {
            self.solo = solo;
        }
        if let Some(solo_safe) = patch.solo_safe {
            self.solo_safe = solo_safe;
        }
        if let Some(keys) = patch.gain_keys {
            self.gain_keys = keys;
        }
        if let Some(keys) = patch.pan_keys {
            self.pan_keys = keys;
        }
        if let Some(hz) = patch.low_pass_hz {
            self.low_pass_hz = hz;
        }
        if let Some(echo) = patch.echo {
            self.echo = Some(echo);
        }
        if let Some(output) = patch.output {
            self.output = (output != "master").then_some(output);
        }
        if let Some(sends) = patch.sends {
            self.sends = sends;
        }
        if let Some(inserts) = patch.inserts {
            self.inserts = inserts;
        }
        if let Some(sidechain) = patch.sidechain {
            self.sidechain = sidechain;
        }
    }

    fn splits_mono(&self) -> bool {
        self.pan != 0.0
            || !self.pan_keys.is_empty()
            || self.pan_holds.iter().any(|hold| {
                hold.value != 0.0 || hold.ramp.is_some_and(|ramp| ramp.end_value != 0.0)
            })
    }

    fn validate(&self) -> Result<(), String> {
        let gain = AUDIO_MIN_GAIN_DB..=AUDIO_MAX_GAIN_DB;
        let pan = -1.0..=1.0;
        if !gain.contains(&self.gain_db) || !pan.contains(&self.pan) {
            return Err("mixer gain must be -144 to 36 dB and balance must be -1 to 1".into());
        }
        write::validate_holds(&self.gain_holds, gain.clone())?;
        write::validate_holds(&self.pan_holds, pan.clone())?;
        for (keys, range) in [(&self.gain_keys, gain), (&self.pan_keys, pan)] {
            if keys.len() > MIXER_MAX_KEYS
                || keys.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
                || keys
                    .iter()
                    .any(|key| key.frame >= AUDIO_MAX_END || !range.contains(&key.value))
            {
                return Err("automation requires bounded, strictly increasing sample frames and values within the channel range".into());
            }
        }
        if self.low_pass_hz != 0
            && !(MIXER_MIN_LOW_PASS_HZ..=MIXER_MAX_LOW_PASS_HZ).contains(&self.low_pass_hz)
        {
            return Err(format!(
                "low-pass cutoff must be {MIXER_MIN_LOW_PASS_HZ} to {MIXER_MAX_LOW_PASS_HZ} Hz, or 0 to bypass"
            ));
        }
        if self.echo.is_some_and(|echo| {
            !(1..=MIXER_MAX_ECHO_MS).contains(&echo.delay_ms) || !(0.0..=1.0).contains(&echo.mix)
        }) {
            return Err(format!(
                "echo accepts delay from 1 to {MIXER_MAX_ECHO_MS} ms and wet mix from 0 to 1"
            ));
        }
        if let Some(sidechain) = &self.sidechain {
            sidechain.validate()?;
        }
        inserts::validate(&self.inserts)
    }
}

impl Mixer {
    pub(super) fn is_default(&self) -> bool {
        self.audio.is_empty()
            && self.beats.is_empty()
            && self.buses.is_empty()
            && self.master.is_default()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if self.audio.len() > super::AUDIO_MAX_CLIPS
            || self.audio.keys().any(|id| !valid_layer_id(id))
            || self.beats.keys().any(|&track| track >= BEATS_TRACKS)
        {
            return Err("mixer track IDs or count are invalid".into());
        }
        if self.master.sidechain.is_some() {
            return Err("master does not support a sidechain".into());
        }
        if self.master.solo_safe || self.buses.values().any(|bus| bus.mix.solo_safe) {
            return Err("Solo Safe is available on Audio and Beats source tracks".into());
        }
        if self.master.mute || self.master.solo {
            return Err("master bus does not support mute or solo".into());
        }
        for channel in self
            .audio
            .values()
            .chain(self.beats.values())
            .chain(self.buses.values().map(|bus| &bus.mix))
            .chain([&self.master])
        {
            channel.validate()?;
        }
        self.validate_routing()
    }

    fn channel(&self, address: Address<'_>) -> &Channel {
        static FLAT: std::sync::LazyLock<Channel> = std::sync::LazyLock::new(Channel::default);
        match address {
            Address::Master => &self.master,
            Address::Audio(id) => self.audio.get(id).unwrap_or(&FLAT),
            Address::Beats(track) => self.beats.get(&track).unwrap_or(&FLAT),
            Address::Bus(id) => self.buses.get(id).map_or(&FLAT, |bus| &bus.mix),
        }
    }

    fn set_channel(&mut self, address: Address<'_>, channel: Channel) {
        match address {
            Address::Master => self.master = channel,
            Address::Audio(id) if channel.is_default() => {
                self.audio.remove(id);
            }
            Address::Beats(track) if channel.is_default() => {
                self.beats.remove(&track);
            }
            Address::Audio(id) => {
                self.audio.insert(id.to_owned(), channel);
            }
            Address::Beats(track) => {
                self.beats.insert(track, channel);
            }
            Address::Bus(id) => self.buses.get_mut(id).expect("validated mixer bus").mix = channel,
        }
    }

    pub(super) fn require_punch_mix(&self) -> Result<(), String> {
        if self
            .audio
            .values()
            .chain(self.beats.values())
            .chain(self.buses.values().map(|bus| &bus.mix))
            .chain([&self.master])
            .any(|channel| {
                !channel.gain_keys.is_empty()
                    || !channel.pan_keys.is_empty()
                    || !channel.gain_holds.is_empty()
                    || !channel.pan_holds.is_empty()
                    || channel.low_pass_hz != 0
                    || channel.echo.is_some()
                    || channel.output.is_some()
                    || !channel.sends.is_empty()
                    || !channel.inserts.is_empty()
                    || channel.sidechain.is_some()
            })
        {
            return Err("Punch range requires a static mixer without automation, inserts, sends, buses in use or sidechains".into());
        }
        Ok(())
    }

    pub(super) fn punch_route_audible(&self, id: &str) -> bool {
        let channel = self.channel(Address::Audio(id));
        channel.audible(self.any_solo())
    }

    pub(super) fn hears_beats(&self, track: u32) -> bool {
        self.channel(Address::Beats(track)).audible(self.any_solo())
    }

    fn any_solo(&self) -> bool {
        self.audio
            .values()
            .chain(self.beats.values())
            .any(|channel| channel.solo)
    }
}

impl Document {
    pub(crate) fn audio_track_output(&self, id: &str) -> (bool, bool, bool) {
        self.audio.as_ref().map_or((false, false, false), |audio| {
            let channel = audio.mixer.channel(Address::Audio(id));
            (channel.mute, channel.solo, channel.solo_safe)
        })
    }

    pub(crate) fn set_audio_track_output(
        &mut self,
        id: &str,
        mute: Option<bool>,
        solo: Option<bool>,
    ) -> Result<(), String> {
        self.set_mix_track(SetMixTrack {
            track: format!("audio:{id}"),
            mix: ChannelPatch {
                mute,
                solo,
                ..ChannelPatch::default()
            },
        })
    }

    pub(crate) fn set_mix_track(&mut self, edit: SetMixTrack) -> Result<(), String> {
        let address = Address::parse(&edit.track)?;
        if edit.changes_solo_safe() && matches!(address, Address::Bus(_) | Address::Master) {
            return Err("Solo Safe is available on Audio and Beats source tracks".into());
        }
        if edit.mix == ChannelPatch::default() {
            return Err("set_mix_track requires at least one channel property".into());
        }
        if let Address::Audio(id) = address {
            if self.tracks.is_none() {
                self.save_audio_tracks()?;
            }
            self.require_audio_mix_track(id)?;
        }
        if let Some(Some(sidechain)) = &edit.mix.sidechain {
            if sidechain.key == address.id() {
                return Err("a mixer channel cannot key its own sidechain".into());
            }
            if let Address::Audio(id) = Address::parse(&sidechain.key)? {
                if self.tracks.is_none() {
                    self.save_audio_tracks()?;
                }
                if !self.saved_audio_mix_ids().contains(id) {
                    return Err("sidechain references an unknown saved Audio track".into());
                }
            }
        }
        if matches!(address, Address::Master) && edit.mix.sidechain.is_some() {
            return Err("master does not support a sidechain".into());
        }
        if matches!(address, Address::Master)
            && (edit.mix.mute.is_some()
                || edit.mix.solo.is_some()
                || edit.mix.output.is_some()
                || edit.mix.sends.is_some())
        {
            return Err("master bus does not support mute, solo, output routing or sends".into());
        }
        let audio = self.audio.get_or_insert_with(|| Audio::new(48_000));
        if let Address::Bus(id) = address {
            if !audio.mixer.buses.contains_key(id) {
                return Err("unknown mixer bus".into());
            }
            if edit.mix.solo.is_some() {
                return Err("solo source tracks feeding a bus".into());
            }
        }
        let changes_routing =
            edit.mix.output.is_some() || edit.mix.sends.is_some() || edit.mix.sidechain.is_some();
        let mut channel = audio.mixer.channel(address).clone();
        channel.patch(edit.mix);
        channel.validate()?;
        channel.echo = channel.echo.filter(|echo| echo.mix > 0.0);
        audio.mixer.set_channel(address, channel);
        if changes_routing {
            audio.mixer.validate_routing()?;
        }
        Ok(())
    }

    pub(crate) fn remove_mix_track(&mut self, id: &str) {
        if let Some(audio) = &mut self.audio {
            audio.mixer.audio.remove(id);
            let key = Address::Audio(id).id();
            for channel in audio
                .mixer
                .audio
                .values_mut()
                .chain(audio.mixer.beats.values_mut())
                .chain(audio.mixer.buses.values_mut().map(|bus| &mut bus.mix))
            {
                if channel.sidechain.as_ref().is_some_and(|sc| sc.key == key) {
                    channel.sidechain = None;
                }
            }
            audio.mixer.audio.retain(|_, channel| !channel.is_default());
            audio.mixer.beats.retain(|_, channel| !channel.is_default());
        }
    }

    pub(crate) fn validate_mix_membership(&self) -> Result<(), String> {
        if let Some(audio) = &self.audio
            && (!audio.mixer.audio.is_empty() || audio.mixer.has_sidechain())
        {
            let valid = self.saved_audio_mix_ids();
            if audio
                .mixer
                .audio
                .keys()
                .any(|id| !valid.contains(id.as_str()))
            {
                return Err("mixer references an unknown saved audio track".into());
            }
            if audio.mixer.sidechains().any(|sc| {
                matches!(Address::parse(&sc.key), Ok(Address::Audio(id)) if !valid.contains(id))
            }) {
                return Err("sidechain references an unknown saved Audio track".into());
            }
        }
        Ok(())
    }

    pub(crate) fn sound_has_mix(&self, id: &str) -> bool {
        self.audio.as_ref().is_some_and(|audio| {
            !audio.mixer.master.is_default()
                || audio.mixer.any_solo()
                || self
                    .saved_audio_track_for(id)
                    .is_some_and(|track| !audio.mixer.channel(Address::Audio(track)).is_default())
        })
    }

    /// Reads the current mixer layout and settings from this document snapshot.
    pub fn read_mixer(&self) -> Result<Value, String> {
        let defaults = Mixer::default();
        let mixer = self.audio.as_ref().map_or(&defaults, |audio| &audio.mixer);
        let route = self.audio_mix_routes()?;
        let mut tracks = route.iter().map(|track| json!({
            "id":format!("audio:{}",track.id),"name":track.name,"kind":"audio",
            "locked":track.locked,"clips":track.members,"mix":mixer.channel(Address::Audio(&track.id)).source_settings(),
        })).collect::<Vec<_>>();
        let sequence = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref());
        tracks.extend((0..BEATS_TRACKS).map(|track| {
            json!({
                "id":format!("beats:{}",track+1),"name":format!("Beats {}",track+1),"kind":"beats",
                "placement_track":track,
                "placements":sequence.map(|s| s.placement_ids(track)).unwrap_or_default(),
                "mix":mixer.channel(Address::Beats(track)).source_settings(),
            })
        }));
        tracks.extend(mixer.buses.iter().map(|(id, bus)| {
            json!({
                "id":format!("bus:{id}"),"name":bus.name,"kind":"bus","mix":bus.mix,
            })
        }));
        tracks.push(json!({"id":"master","name":"Master","kind":"master","mix":mixer.master}));
        Ok(json!({
            "sample_rate": self.audio.as_ref().map_or(48_000, |audio| audio.sample_rate),
            "saved_tracks":self.tracks.is_some(),
            "audition_max_frames":self.audio.as_ref().map_or(48_000, |audio| audio.sample_rate) * super::MIX_AUDITION_MAX_SECONDS,
            "tracks":tracks,
            "insert_catalog":mixer_effect_catalog(),
            "maximum_buses":MAX_MIX_BUSES,
            "maximum_sends":MAX_MIX_SENDS,
        }))
    }
}

#[cfg(test)]
mod tests;
