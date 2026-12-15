use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};

use serde::{Serialize, de::DeserializeOwned};
use zip::{CompressionMethod, ZipArchive, unstable::read::ZipIterable};

use crate::interchange::PackageWriter;

use super::PENPOT_MAX_BYTES;

const ENTRY_LIMIT: usize = 1800;
const PART_LIMIT: u64 = 4 * 1024 * 1024;
const EXPANDED_LIMIT: u64 = 24 * 1024 * 1024;

pub(super) struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    names: BTreeSet<String>,
}

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > PENPOT_MAX_BYTES {
            return Err("Penpot package exceeds 16 MiB".into());
        }
        let entries =
            ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(zip_error)?;
        if entries.len() > ENTRY_LIMIT {
            return Err("Penpot package has too many entries".into());
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() != entries.len() {
            return Err("duplicate Penpot ZIP entry".into());
        }
        archive.validate_header_consistency().map_err(zip_error)?;
        let mut unique = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut total = 0_u64;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(zip_error)?;
            let name = entry.name().map_err(zip_error)?;
            let path = name.strip_suffix('/').unwrap_or(&name);
            if entry.name_raw() != name.as_bytes()
                || !valid_path(path)
                || !unique.insert(path.to_ascii_lowercase())
                || entry.encrypted()
                || entry.is_symlink()
                || !matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
                || entry.is_dir() && entry.size() != 0
            {
                return Err(format!("invalid or unsupported Penpot entry {name:?}"));
            }
            total += entry.size().min(EXPANDED_LIMIT + 1);
            if entry.size() > PART_LIMIT || total > EXPANDED_LIMIT {
                return Err(format!("Penpot archive size limit exceeded at {name:?}"));
            }
            if entry.is_file() {
                names.insert(name.into_owned());
            }
        }
        Ok(Self { archive, names })
    }

    pub(super) fn has(&self, path: &str) -> bool {
        self.names.contains(path)
    }

    pub(super) fn paths(&self, prefix: &str) -> Vec<String> {
        self.names
            .range(prefix.to_owned()..)
            .take_while(|path| path.starts_with(prefix))
            .cloned()
            .collect()
    }

    pub(super) fn json<T: DeserializeOwned>(&mut self, path: &str) -> Result<T, String> {
        let entry = self.archive.by_name(path).map_err(zip_error)?;
        let size = entry.size();
        let mut bytes = Vec::with_capacity(size as usize);
        entry
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(zip_error)?;
        if bytes.len() as u64 != size {
            return Err(format!("incorrect Penpot ZIP entry size for {path:?}"));
        }
        serde_json::from_slice(&bytes)
            .map_err(|error| format!("invalid Penpot JSON in {path:?}: {error}"))
    }
}

#[derive(Default)]
pub(super) struct Output {
    parts: BTreeMap<String, Vec<u8>>,
    bytes: usize,
}

impl Output {
    pub(super) fn put(&mut self, path: String, data: &impl Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec(data).map_err(|error| error.to_string())?;
        self.bytes += bytes.len();
        if bytes.len() as u64 > PART_LIMIT
            || self.bytes > PENPOT_MAX_BYTES
            || self.parts.len() >= ENTRY_LIMIT
        {
            return Err("Penpot output exceeds its ZIP limits".into());
        }
        if self.parts.insert(path, bytes).is_some() {
            return Err("duplicate generated Penpot entry".into());
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, String> {
        let mut zip = PackageWriter::new("Penpot");
        for (path, bytes) in self.parts {
            zip.file(&path, &bytes)?;
        }
        let bytes = zip.finish()?;
        if bytes.len() > PENPOT_MAX_BYTES {
            return Err("Penpot package exceeds 16 MiB".into());
        }
        Ok(bytes)
    }
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 260
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("invalid Penpot ZIP: {error}")
}
