use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{SculptPathOptions, SculptPathReport, sequence::digest_document};
use crate::{
    ProjectFile, Snapshot,
    project::{ProjectLock, store},
};

pub(crate) const TILE_WIDTH: u32 = 64;
pub(crate) const TILE_HEIGHT: u32 = 32;
const MAX_TILES: u32 = 2_304;
const MANIFEST: &str = "path-tiles.json";
const VERSION: u32 = 1;
const MAX_MANIFEST_BYTES: usize = 512;
const CHECKSUM_BYTES: usize = 32;
const LEGACY_COUNTER_BYTES: usize = 8;
const SUBTILE_COUNTER_BYTES: usize = 32;
const TILE_HEADER_BYTES: usize = SUBTILE_COUNTER_BYTES + CHECKSUM_BYTES;

pub(crate) enum TileWork {
    Legacy(u64),
    Subtiles([u64; 4]),
}
const IDS: &str = "Sculpt offline checkpoint";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    revision: u64,
    fingerprint: String,
    total: u32,
}

#[derive(Serialize)]
pub struct SculptTileProgress {
    pub revision: u64,
    pub completed: u32,
    pub total: u32,
}

pub(crate) struct TileCheckpoint {
    directory: PathBuf,
    manifest: Manifest,
    _lock: ProjectLock,
}

fn read_limited(path: &Path, max: usize) -> Result<Option<Vec<u8>>, String> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(format!("{IDS} could not be read")),
    };
    if !metadata.is_file() || metadata.len() > max as u64 {
        return Err(format!("{IDS} contains an invalid file"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)
        .and_then(|file| file.take(max as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| format!("{IDS} could not be read"))?;
    if bytes.len() as u64 != metadata.len() {
        return Err(format!("{IDS} changed while reading"));
    }
    Ok(Some(bytes))
}

fn manifest(directory: &Path) -> Result<Option<Manifest>, String> {
    if directory
        .symlink_metadata()
        .is_ok_and(|info| !info.is_dir())
    {
        return Err(format!("{IDS} must be a directory"));
    }
    let path = directory.join(MANIFEST);
    let Some(bytes) = read_limited(&path, MAX_MANIFEST_BYTES)? else {
        return Ok(None);
    };
    let saved: Manifest =
        serde_json::from_slice(&bytes).map_err(|_| format!("{IDS} manifest is invalid"))?;
    if saved.version != VERSION
        || !(1..=MAX_TILES).contains(&saved.total)
        || saved.fingerprint.len() != 64
        || !saved
            .fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(format!("{IDS} manifest is invalid"));
    }
    Ok(Some(saved))
}

fn tile_name(tile: u32) -> String {
    format!("tile-{tile:04}.rgba")
}

impl TileCheckpoint {
    fn open(
        snapshot: &Snapshot,
        directory: &Path,
        options: &SculptPathOptions,
    ) -> Result<Self, String> {
        options.validate()?;
        if !options.offline {
            return Err("Sculpt tile checkpoints require offline rendering".into());
        }
        match fs::create_dir(directory) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(format!("{IDS} directory could not be created")),
        }
        if !directory.symlink_metadata().is_ok_and(|info| info.is_dir()) {
            return Err(format!("{IDS} must be a directory"));
        }
        let path = directory.join(MANIFEST);
        let lock = ProjectFile::new(&path)
            .try_lock()
            .map_err(|_| format!("{IDS} is unavailable or already in use"))?;
        let total =
            options.camera.width.div_ceil(TILE_WIDTH) * options.camera.height.div_ceil(TILE_HEIGHT);
        let settings = serde_json::to_vec(&(VERSION, digest_document(snapshot)?, options))
            .map_err(|_| format!("{IDS} settings could not be serialized"))?;
        let fingerprint = format!("{:x}", Sha256::digest(&settings));
        let metadata = Manifest {
            version: VERSION,
            revision: snapshot.revision,
            fingerprint,
            total,
        };
        if let Some(saved) = manifest(directory)? {
            if saved.revision != metadata.revision
                || saved.fingerprint != metadata.fingerprint
                || saved.total != metadata.total
            {
                return Err(format!("{IDS} belongs to another revision or render setup"));
            }
        } else {
            let lock_name = format!("{MANIFEST}.liris-lock");
            for entry in directory
                .read_dir()
                .map_err(|_| format!("{IDS} could not be read"))?
            {
                if entry
                    .map_err(|_| format!("{IDS} could not be read"))?
                    .file_name()
                    != lock_name.as_str()
                {
                    return Err(format!("Choose an empty directory for a new {IDS}"));
                }
            }
            let bytes = serde_json::to_vec(&metadata)
                .map_err(|_| format!("{IDS} manifest could not be serialized"))?;
            store(&path, &bytes, false)
                .map_err(|_| format!("{IDS} manifest could not be saved"))?;
        }
        Ok(Self {
            directory: directory.into(),
            manifest: metadata,
            _lock: lock,
        })
    }

    fn checksum(&self, tile: u32, work: &[u8], pixels: &[u8]) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(self.manifest.fingerprint.as_bytes());
        digest.update(tile.to_le_bytes());
        digest.update(work);
        digest.update(pixels);
        digest.finalize().into()
    }

    pub(crate) fn load(
        &self,
        tile: u32,
        len: usize,
    ) -> Result<Option<(Vec<u8>, TileWork)>, String> {
        let path = self.directory.join(tile_name(tile));
        let Some(mut bytes) = read_limited(&path, len + TILE_HEADER_BYTES)? else {
            return Ok(None);
        };
        let header = bytes.len().saturating_sub(len);
        let counters = header.saturating_sub(CHECKSUM_BYTES);
        if !matches!(counters, LEGACY_COUNTER_BYTES | SUBTILE_COUNTER_BYTES)
            || self.checksum(tile, &bytes[..counters], &bytes[header..]) != bytes[counters..header]
        {
            return Err(format!("{IDS} tile {tile} failed checksum verification"));
        }
        let decode = |index: usize| {
            let offset = index * 8;
            u64::from_le_bytes(
                bytes[offset..offset + 8]
                    .try_into()
                    .expect("checked counters"),
            )
        };
        let work = if counters == LEGACY_COUNTER_BYTES {
            TileWork::Legacy(decode(0))
        } else {
            TileWork::Subtiles(std::array::from_fn(decode))
        };
        bytes.drain(..header);
        Ok(Some((bytes, work)))
    }

    pub(crate) fn save(&self, tile: u32, work: [u64; 4], pixels: &[u8]) -> Result<(), String> {
        let mut counters = [0; SUBTILE_COUNTER_BYTES];
        for (bytes, work) in counters.chunks_exact_mut(8).zip(work) {
            bytes.copy_from_slice(&work.to_le_bytes());
        }
        let mut bytes = Vec::with_capacity(TILE_HEADER_BYTES + pixels.len());
        bytes.extend_from_slice(&counters);
        bytes.extend_from_slice(&self.checksum(tile, &counters, pixels));
        bytes.extend_from_slice(pixels);
        store(&self.directory.join(tile_name(tile)), &bytes, false)
            .map_err(|_| format!("{IDS} tile {tile} could not be saved"))
    }
}

/// Inspects tile counts without blocking a render or reading private checkpoint paths.
pub fn inspect_sculpt_path_tiles(directory: &Path) -> Result<Option<SculptTileProgress>, String> {
    let Some(saved) = manifest(directory)? else {
        return Ok(None);
    };
    let completed = (0..saved.total)
        .filter(|&tile| {
            directory
                .join(tile_name(tile))
                .symlink_metadata()
                .is_ok_and(|info| info.is_file())
        })
        .count() as u32;
    Ok(Some(SculptTileProgress {
        revision: saved.revision,
        completed,
        total: saved.total,
    }))
}

impl Snapshot {
    /// Saves a completed offline still without overwriting the requested destination.
    pub fn write_sculpt_path_png_resumed(
        &self,
        output: &Path,
        directory: &Path,
        options: &SculptPathOptions,
        progress: impl FnMut(u32, u32),
        cancelled: impl FnMut() -> bool,
    ) -> Result<SculptPathReport, String> {
        if crate::export_file::is_taken(output).map_err(|error| error.to_string())? {
            return Err(crate::export_file::exists_message(output));
        }
        let (png, report) = self.resume_sculpt_path_png(directory, options, progress, cancelled)?;
        store(output, &png, false).map_err(|_| "Sculpt path output could not be saved")?;
        Ok(report)
    }

    /// Renders or resumes an offline still, verifying each saved tile before reuse.
    pub fn resume_sculpt_path_png(
        &self,
        directory: &Path,
        options: &SculptPathOptions,
        progress: impl FnMut(u32, u32),
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, SculptPathReport), String> {
        if cancelled() {
            return Err("Sculpt offline render cancelled".into());
        }
        let checkpoint = TileCheckpoint::open(self, directory, options)?;
        self.document.render_sculpt_path_with_checkpoint(
            options,
            Some(&checkpoint),
            progress,
            cancelled,
        )
    }
}
