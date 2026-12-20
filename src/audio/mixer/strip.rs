use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Address, Channel, ChannelPatch, Echo, Insert, Mixer, SetMixTrack};
use crate::Document;

const VERSION: u8 = 1;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MixStripPreset {
    version: u8,
    gain_db: f64,
    pan: f64,
    low_pass_hz: u32,
    echo: Option<Echo>,
    inserts: Vec<Insert>,
}

impl MixStripPreset {
    fn from_channel(channel: &Channel) -> Self {
        Self {
            version: VERSION,
            gain_db: channel.gain_db,
            pan: channel.pan,
            low_pass_hz: channel.low_pass_hz,
            echo: channel.echo,
            inserts: channel.inserts.clone(),
        }
    }

    fn checked(mut self) -> Result<Self, String> {
        if self.version != VERSION {
            return Err(format!(
                "unsupported mixer strip preset version {}",
                self.version
            ));
        }
        Channel {
            gain_db: self.gain_db,
            pan: self.pan,
            low_pass_hz: self.low_pass_hz,
            echo: self.echo,
            inserts: self.inserts.clone(),
            ..Channel::default()
        }
        .validate()?;
        self.echo = self.echo.filter(|echo| echo.mix > 0.0);
        Ok(self)
    }
}

impl Document {
    /// Validate and normalize a portable preset without a project or effect execution.
    pub fn inspect_mix_strip(preset: Value) -> Result<Value, String> {
        let preset: MixStripPreset =
            serde_json::from_value(preset).map_err(|err| err.to_string())?;
        Ok(json!(preset.checked()?))
    }

    /// Read portable static settings for one saved mixer channel.
    pub fn export_mix_strip(&self, track: &str) -> Result<Value, String> {
        let defaults = Mixer::default();
        let channel = self.strip_channel(track, &defaults, false)?;
        if channel.sidechain.is_some() {
            return Err(
                "This strip has a sidechain. Remove it before exporting a portable preset.".into(),
            );
        }
        Ok(json!(MixStripPreset::from_channel(channel)))
    }

    pub(crate) fn preview_mix_strip(
        &self,
        track: &str,
        preset: MixStripPreset,
    ) -> Result<Value, String> {
        let defaults = Mixer::default();
        let channel = self.strip_channel(track, &defaults, true)?;
        let before = json!(MixStripPreset::from_channel(channel));
        let after = json!(preset.checked()?);
        let changes = ["gain_db", "pan", "low_pass_hz", "echo", "inserts"]
            .into_iter()
            .filter(|&key| before[key] != after[key])
            .map(|key| json!({"property":key,"before":before[key],"after":after[key]}))
            .collect::<Vec<_>>();
        Ok(json!({
            "track":track,
            "preset":after,
            "changes":changes,
            "retained":{
                "gain_keys":channel.gain_keys.len(),"pan_keys":channel.pan_keys.len(),
                "sidechain":channel.sidechain.is_some(),
            }
        }))
    }

    pub(crate) fn apply_mix_strip(
        &mut self,
        track: &str,
        preset: MixStripPreset,
    ) -> Result<(), String> {
        let defaults = Mixer::default();
        let channel = self.strip_channel(track, &defaults, true)?;
        let preset = preset.checked()?;
        if MixStripPreset::from_channel(channel) == preset {
            return Err("The saved strip already has these settings".into());
        }
        self.set_mix_track(SetMixTrack {
            track: track.into(),
            mix: ChannelPatch {
                gain_db: Some(preset.gain_db),
                pan: Some(preset.pan),
                low_pass_hz: Some(preset.low_pass_hz),
                echo: Some(preset.echo.unwrap_or(Echo {
                    delay_ms: 1,
                    mix: 0.0,
                })),
                inserts: Some(preset.inserts),
                ..ChannelPatch::default()
            },
        })
    }

    fn strip_channel<'a>(
        &'a self,
        track: &str,
        defaults: &'a Mixer,
        writing: bool,
    ) -> Result<&'a Channel, String> {
        let address = Address::parse(track)?;
        let mixer = self.audio.as_ref().map_or(defaults, |audio| &audio.mixer);
        match address {
            Address::Audio(id) => {
                if !self.saved_audio_mix_ids().contains(id) {
                    return Err("Mixer presets require an existing saved Audio track".into());
                }
                if writing {
                    self.require_audio_mix_track(id)?;
                }
            }
            Address::Bus(id) if !mixer.buses.contains_key(id) => {
                return Err("unknown mixer bus".into());
            }
            _ => {}
        }
        Ok(mixer.channel(address))
    }
}
