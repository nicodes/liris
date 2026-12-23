//! The name of the instrument that plays a note.
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

pub const VOICE_MAX_NAME_BYTES: usize = 32;

/// Five voices always have a sound. Every other name belongs to an instrument
/// that the project defines. The name is stored in place, so a voice is a value.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Voice {
    Kick,
    Snare,
    Hat,
    Bass,
    Keys,
    Named([u8; VOICE_MAX_NAME_BYTES]),
}

impl Voice {
    pub(super) const BUILT_IN: [Self; 5] =
        [Self::Kick, Self::Snare, Self::Hat, Self::Bass, Self::Keys];

    pub(in crate::audio) fn parse(name: &str) -> Result<Self, String> {
        Ok(match name {
            "kick" => Self::Kick,
            "snare" => Self::Snare,
            "hat" => Self::Hat,
            "bass" => Self::Bass,
            "keys" => Self::Keys,
            _ if name.len() <= VOICE_MAX_NAME_BYTES && crate::valid_layer_id(name) => {
                let mut bytes = [0; VOICE_MAX_NAME_BYTES];
                bytes[..name.len()].copy_from_slice(name.as_bytes());
                Self::Named(bytes)
            }
            _ => {
                return Err(format!(
                    "voice {name:?} needs a name of 1 to {VOICE_MAX_NAME_BYTES} letters, digits, - or _"
                ));
            }
        })
    }

    pub(in crate::audio) fn name(&self) -> &str {
        match self {
            Self::Kick => "kick",
            Self::Snare => "snare",
            Self::Hat => "hat",
            Self::Bass => "bass",
            Self::Keys => "keys",
            Self::Named(bytes) => std::str::from_utf8(bytes)
                .expect("voice names are ASCII")
                .trim_end_matches('\0'),
        }
    }

    /// Selects the noise of a note, so equal notes on two voices differ.
    pub(super) fn seed(&self) -> u64 {
        match self {
            Self::Kick => 0,
            Self::Snare => 1,
            Self::Hat => 2,
            Self::Bass => 3,
            Self::Keys => 4,
            Self::Named(_) => super::synth::name_hash(self.name()),
        }
    }
}

impl fmt::Display for Voice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

impl Serialize for Voice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Voice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = std::borrow::Cow::<str>::deserialize(deserializer)?;
        Self::parse(&name).map_err(de::Error::custom)
    }
}
