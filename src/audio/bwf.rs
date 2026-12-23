use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::{
    Audio,
    wav::{self, Format, WavDepth},
};

const BODY_BYTES: usize = 602;
const CHUNK_BYTES: usize = 8 + BODY_BYTES;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bwf {
    description: String,
    originator: String,
    originator_reference: String,
    origination_date: String,
    origination_time: String,
    #[serde(
        serialize_with = "serialize_reference",
        deserialize_with = "deserialize_reference"
    )]
    time_reference: u64,
}

impl Bwf {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < BODY_BYTES {
            return Err("WAV bext chunk must contain at least 602 bytes".into());
        }
        let version = u16::from_le_bytes(bytes[346..348].try_into().expect("bext version"));
        if version > 2 {
            return Err(format!(
                "unsupported WAV bext version {version}; expected 0, 1 or 2"
            ));
        }
        Ok(Self {
            description: read_text(&bytes[..256], "description")?,
            originator: read_text(&bytes[256..288], "originator")?,
            originator_reference: read_text(&bytes[288..320], "originator_reference")?,
            origination_date: read_text(&bytes[320..330], "origination_date")?,
            origination_time: read_text(&bytes[330..338], "origination_time")?,
            time_reference: u64::from_le_bytes(
                bytes[338..346].try_into().expect("bext sample clock"),
            ),
        })
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        for (name, value, maximum) in [
            ("description", self.description.as_str(), 256),
            ("originator", self.originator.as_str(), 32),
            (
                "originator_reference",
                self.originator_reference.as_str(),
                32,
            ),
            ("origination_date", self.origination_date.as_str(), 10),
            ("origination_time", self.origination_time.as_str(), 8),
        ] {
            validate_text(value, name, maximum)?;
        }
        Ok(())
    }

    pub(super) fn from_audio(
        audio: &Audio,
        start: u32,
        source: Option<&str>,
    ) -> Result<Self, String> {
        let Some(id) = source else {
            return Ok(Self {
                time_reference: u64::from(start),
                ..Self::default()
            });
        };
        let clip = &audio.clips[audio.clip_index(id)?];
        let mut metadata = clip
            .bwf
            .clone()
            .ok_or_else(|| format!("audio clip {id:?} has no Broadcast Wave source metadata"))?;
        let clock =
            i128::from(metadata.time_reference) + i128::from(clip.offset) + i128::from(start)
                - i128::from(clip.start);
        metadata.time_reference = u64::try_from(clock).map_err(|_| {
            format!("Broadcast Wave time reference for clip {id:?} is outside the unsigned 64-bit range at bounce start")
        })?;
        Ok(metadata)
    }

    fn body(&self) -> [u8; BODY_BYTES] {
        let mut body = [0; BODY_BYTES];
        for (start, value) in [
            (0, &self.description),
            (256, &self.originator),
            (288, &self.originator_reference),
            (320, &self.origination_date),
            (330, &self.origination_time),
        ] {
            body[start..start + value.len()].copy_from_slice(value.as_bytes());
        }
        body[338..346].copy_from_slice(&self.time_reference.to_le_bytes());
        body
    }
}

impl WavDepth {
    /// Largest stereo Broadcast Wave bounce duration in sample frames.
    pub const fn max_bwf_frames(self) -> u32 {
        ((super::AUDIO_EXPORT_MAX_BYTES as usize - CHUNK_BYTES - self.header_bytes())
            / (2 * self.sample_bytes())) as u32
    }
}

pub(super) fn header(format: Format, metadata: &Bwf) -> Vec<u8> {
    let mut header = wav::header(format);
    let size = u32::from_le_bytes(header[4..8].try_into().expect("RIFF size"));
    header[4..8].copy_from_slice(&(size + CHUNK_BYTES as u32).to_le_bytes());
    let data = header.split_off(header.len() - 8);
    header.extend_from_slice(b"bext");
    header.extend_from_slice(&(BODY_BYTES as u32).to_le_bytes());
    header.extend_from_slice(&metadata.body());
    header.extend_from_slice(&data);
    header
}

fn read_text(bytes: &[u8], name: &str) -> Result<String, String> {
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    let value = std::str::from_utf8(&bytes[..end])
        .map_err(|_| format!("WAV bext {name} must use printable UTF-8"))?
        .trim_end_matches(' ');
    validate_text(value, name, bytes.len())?;
    Ok(value.to_owned())
}

fn validate_text(value: &str, name: &str, maximum: usize) -> Result<(), String> {
    if value.len() > maximum
        || value.ends_with(' ')
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "WAV bext {name} must be canonical printable UTF-8 within {maximum} bytes"
        ));
    }
    Ok(())
}

fn serialize_reference<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

fn deserialize_reference<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let value = String::deserialize(deserializer)?;
    let reference: u64 = value.parse().map_err(de::Error::custom)?;
    if value != reference.to_string() {
        return Err(de::Error::custom(
            "Broadcast Wave time_reference must be a canonical decimal u64 string",
        ));
    }
    Ok(reference)
}

#[cfg(test)]
mod tests;
