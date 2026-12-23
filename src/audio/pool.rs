use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use sha2::{Digest, Sha256};

use super::{Audio, WAV_IMPORT_MAX_BYTES, wav::Wave};

/// Sounds of a project stay inside its file up to this size in total. Larger
/// sounds are files in a folder next to it.
pub(crate) const EMBEDDED_SOUNDS_MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub(crate) struct WavePool(pub(super) BTreeMap<String, Wave>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaveRecord {
    asset: String,
    /// Absent if the sound is a file.
    wav: Option<String>,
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

/// The sounds as a project file writes them: with their bytes, or only by name.
#[derive(Clone, Copy)]
pub(crate) struct WaveRecords<'a> {
    pool: &'a WavePool,
    in_files: bool,
}

impl WaveRecords<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.pool.is_empty()
    }
}

impl Serialize for WaveRecords<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            wav: Option<EncodedWav<'a>>,
        }
        let mut seq = serializer.serialize_seq(Some(self.pool.0.len()))?;
        for (asset, wave) in &self.pool.0 {
            seq.serialize_element(&Record {
                asset,
                wav: (!self.in_files).then(|| EncodedWav(&wave.bytes)),
            })?;
        }
        seq.end()
    }
}

fn sound_path(folder: &Path, asset: &str) -> PathBuf {
    folder.join(format!("{asset}.wav"))
}

fn open_sound(folder: &Path, asset: &str) -> Result<Wave, String> {
    let path = sound_path(folder, asset);
    let missing = |error| {
        format!(
            "The project needs the sound {}: {error}. If you moved the project, move the folder {} too",
            path.display(),
            folder.display()
        )
    };
    if !path.symlink_metadata().map_err(missing)?.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let file = fs::File::open(&path).map_err(missing)?;
    Wave::from_file(&file, path.clone(), asset.into())
}

impl WavePool {
    /// Reads the sounds of a project. `folder` holds the sounds that are files.
    pub(crate) fn from_records(
        records: Vec<WaveRecord>,
        folder: Option<&Path>,
    ) -> Result<Self, String> {
        let mut assets = BTreeMap::new();
        for WaveRecord { asset, wav } in records {
            if !valid_digest(&asset) || assets.contains_key(&asset) {
                return Err(format!("invalid or duplicate WAV asset {asset:?}"));
            }
            let Some(wav) = wav else {
                let folder = folder.ok_or("This copy of a project has no sound files")?;
                let wave = open_sound(folder, &asset)?;
                assets.insert(asset, wave);
                continue;
            };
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

    pub(crate) fn records(&self, in_files: bool) -> WaveRecords<'_> {
        WaveRecords {
            pool: self,
            in_files,
        }
    }

    pub(crate) fn needs_files(&self) -> bool {
        let bytes: usize = self.0.values().map(|wave| wave.bytes.len()).sum();
        bytes > EMBEDDED_SOUNDS_MAX_BYTES
    }

    /// Writes the sounds that the folder does not have.
    pub(crate) fn save_files(&self, folder: &Path) -> Result<(), String> {
        fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        for (asset, wave) in &self.0 {
            let path = sound_path(folder, asset);
            let size = wave.bytes.len() as u64;
            if path
                .symlink_metadata()
                .is_ok_and(|saved| saved.is_file() && saved.len() == size)
            {
                continue;
            }
            // A second name for the same file costs no space.
            if let Some(file) = wave.bytes.file()
                && fs::hard_link(&file.path, &path).is_ok()
            {
                continue;
            }
            wave.check()?;
            crate::project::store_sound(&path, &wave.bytes).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// Removes the sounds that the project and its history do not use any more.
    pub(crate) fn remove_other_files(&self, folder: &Path) {
        let Ok(files) = fs::read_dir(folder) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let asset = name.to_str().and_then(|name| name.strip_suffix(".wav"));
            if asset.is_some_and(|asset| valid_digest(asset) && !self.0.contains_key(asset)) {
                let _ = fs::remove_file(file.path());
            }
        }
        // Only an empty folder goes away.
        let _ = fs::remove_dir(folder);
    }

    /// The bytes that the sounds need in a project file.
    pub(crate) fn field_bytes(&self) -> usize {
        self.record_bytes(self.needs_files())
    }

    pub(crate) fn record_bytes(&self, in_files: bool) -> usize {
        if self.is_empty() {
            return 0;
        }
        if in_files {
            return b",\"audio_assets\":[]".len() + self.0.len() - 1
                + self.0.len() * (b"{\"asset\":\"\"}".len() + 64);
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
