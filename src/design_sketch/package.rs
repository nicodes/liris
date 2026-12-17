use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};

use serde::{Serialize, de::DeserializeOwned};
use zip::{CompressionMethod, ZipArchive, unstable::read::ZipIterable};

use super::SKETCH_DESIGN_MAX_BYTES;

const MAX_ENTRIES: usize = 512;
const MAX_PART_BYTES: usize = 8 * 1024 * 1024;
const MAX_EXPANDED_BYTES: usize = 24 * 1024 * 1024;

pub(super) struct Package<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > SKETCH_DESIGN_MAX_BYTES {
            return Err("Sketch file exceeds the 16 MiB input limit".into());
        }
        let index =
            ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(zip_error)?;
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if index.len() > MAX_ENTRIES || zip.len() != index.len() {
            return Err("Sketch ZIP contains duplicate names or too many entries".into());
        }
        zip.validate_header_consistency().map_err(zip_error)?;
        let mut used = BTreeSet::new();
        let mut expanded = 0_u64;
        for i in 0..zip.len() {
            let entry = zip.by_index_raw(i).map_err(zip_error)?;
            let name = entry.name().map_err(zip_error)?;
            let path = name.strip_suffix('/').unwrap_or(&name);
            if !safe_path(path)
                || name.as_bytes() != entry.name_raw()
                || !used.insert(path.to_ascii_lowercase())
                || entry.encrypted()
                || entry.is_symlink()
                || entry.is_dir() && entry.size() != 0
                || !matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
            {
                return Err(format!("unsupported Sketch ZIP entry {name:?}"));
            }
            expanded = expanded
                .checked_add(entry.size())
                .ok_or("Sketch archive size overflow")?;
            if entry.size() > MAX_PART_BYTES as u64 || expanded > MAX_EXPANDED_BYTES as u64 {
                return Err(format!(
                    "Sketch archive exceeds its expanded size limit at {name:?}"
                ));
            }
        }
        Ok(Self(zip))
    }

    pub(super) fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        let entry = self.0.by_name(path).map_err(zip_error)?;
        let size = entry.size();
        if !entry.is_file() || size > MAX_PART_BYTES as u64 {
            return Err(format!("invalid Sketch ZIP file {path:?}"));
        }
        let mut bytes = Vec::with_capacity(size as usize);
        entry
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(zip_error)?;
        if bytes.len() as u64 != size {
            return Err(format!("Sketch entry {path:?} ended at an unexpected size"));
        }
        Ok(bytes)
    }

    pub(super) fn json<T: DeserializeOwned>(&mut self, path: &str) -> Result<T, String> {
        serde_json::from_slice(&self.read(path)?)
            .map_err(|error| format!("invalid Sketch JSON in {path:?}: {error}"))
    }
}

pub(super) fn safe_path(path: &str) -> bool {
    path.len() <= 260
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        })
}

#[derive(Default)]
pub(super) struct Output {
    files: BTreeMap<String, Vec<u8>>,
    size: usize,
}

impl Output {
    pub(super) fn put(&mut self, path: String, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.len() > MAX_PART_BYTES
            || self.size + bytes.len() > SKETCH_DESIGN_MAX_BYTES
            || self.files.len() >= MAX_ENTRIES
        {
            return Err("Sketch export exceeds the archive size or file-count limit".into());
        }
        self.size += bytes.len();
        if self.files.insert(path, bytes).is_some() {
            return Err("duplicate generated Sketch ZIP entry".into());
        }
        Ok(())
    }

    pub(super) fn json(&mut self, path: String, value: &impl Serialize) -> Result<(), String> {
        self.put(
            path,
            serde_json::to_vec(value).map_err(|error| error.to_string())?,
        )
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, String> {
        let mut zip = crate::interchange::PackageWriter::new("Sketch");
        for (path, data) in &self.files {
            zip.file(path, data)?;
        }
        let bytes = zip.finish()?;
        if bytes.len() > SKETCH_DESIGN_MAX_BYTES {
            return Err("Sketch file exceeds the 16 MiB output limit".into());
        }
        Ok(bytes)
    }
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("invalid Sketch ZIP: {error}")
}
