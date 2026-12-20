use std::collections::BTreeMap;

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use sha2::{Digest, Sha256};

use super::{Audio, WAV_IMPORT_MAX_BYTES, wav::Wave};

#[derive(Clone, Debug, Default)]
pub(crate) struct WavePool(pub(super) BTreeMap<String, Wave>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaveRecord {
    asset: String,
    wav: String,
}

pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(super) fn valid_digest(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct EncodedWav<'a>(&'a [u8]);

impl Serialize for EncodedWav<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

impl Serialize for WavePool {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            wav: EncodedWav<'a>,
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (asset, wave) in &self.0 {
            seq.serialize_element(&Record {
                asset,
                wav: EncodedWav(&wave.bytes),
            })?;
        }
        seq.end()
    }
}

impl WavePool {
    pub(crate) fn from_records(records: Vec<WaveRecord>) -> Result<Self, String> {
        let mut assets = BTreeMap::new();
        for WaveRecord { asset, wav } in records {
            if !valid_digest(&asset) || assets.contains_key(&asset) {
                return Err(format!("invalid or duplicate WAV asset {asset:?}"));
            }
            if wav.len()
                > base64::encoded_len(WAV_IMPORT_MAX_BYTES, true).expect("bounded WAV size")
            {
                return Err("embedded WAV exceeds the asset byte limit".into());
            }
            let bytes = STANDARD
                .decode(wav)
                .map_err(|error| format!("invalid embedded WAV encoding: {error}"))?;
            if digest(&bytes) != asset {
                return Err(format!("WAV asset {asset:?} does not match its digest"));
            }
            assets.insert(asset, Wave::from_normalized(bytes)?);
        }
        Ok(Self(assets))
    }

    pub(crate) fn referenced_by(&self, audio: Option<&Audio>) -> Result<Self, String> {
        let mut referenced = BTreeMap::new();
        if let Some(audio) = audio {
            for clip in &audio.clips {
                let wave = self
                    .0
                    .get(&clip.asset)
                    .ok_or_else(|| format!("missing WAV asset {:?}", clip.asset))?;
                if (
                    wave.format.sample_rate,
                    wave.format.channels,
                    wave.format.frames,
                    wave.format.depth,
                ) != (
                    audio.sample_rate,
                    clip.channels,
                    clip.source_frames,
                    clip.bit_depth,
                ) {
                    return Err(format!(
                        "clip {:?} does not match its WAV asset metadata",
                        clip.id
                    ));
                }
                if !referenced.contains_key(&clip.asset) {
                    referenced.insert(clip.asset.clone(), wave.clone());
                }
                if let Some(source) = &clip.gain_original_source {
                    let original = self
                        .0
                        .get(source)
                        .ok_or("Missing original clip gain source")?;
                    if original.format.sample_rate != audio.sample_rate
                        || original.format.channels != clip.channels
                    {
                        return Err(
                            "Original clip gain source does not match the clip format".into()
                        );
                    }
                    referenced
                        .entry(source.clone())
                        .or_insert_with(|| original.clone());
                }
                if let Some(source) = &clip.retime_source {
                    let original = self.0.get(source).ok_or("missing original soundtrack")?;
                    if original.format.sample_rate != audio.sample_rate
                        || original.format.channels != clip.channels
                        || original.format.depth != clip.bit_depth
                    {
                        return Err(
                            "original soundtrack format does not match the retimed clip".into()
                        );
                    }
                    referenced
                        .entry(source.clone())
                        .or_insert_with(|| original.clone());
                }
            }
            if let Some(sequence) = &audio.sequence {
                for sample in sequence.sample_sources() {
                    let wave = self
                        .0
                        .get(&sample.asset)
                        .ok_or("missing WAV asset for beat sample")?;
                    sample.validate_asset(wave)?;
                    referenced
                        .entry(sample.asset.clone())
                        .or_insert_with(|| wave.clone());
                }
            }
        }
        Ok(Self(referenced))
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (id, wave) in &other.0 {
            if !self.0.contains_key(id) {
                self.0.insert(id.clone(), wave.clone());
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        b",\"audio_assets\":[]".len() + self.0.len() - 1
            + self
                .0
                .iter()
                .map(|(id, wave)| {
                    b"{\"asset\":\"\",\"wav\":\"\"}".len()
                        + id.len()
                        + base64::encoded_len(wave.bytes.len(), true).expect("bounded WAV size")
                })
                .sum::<usize>()
    }
}
