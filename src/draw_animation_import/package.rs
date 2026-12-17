use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};

use zip::{CompressionMethod, ZipArchive, unstable::read::ZipIterable};

use super::{DRAW_ANIMATION_MAX_BYTES, MAX_INPUT_PARTS, MAX_XML_BYTES};

pub(super) trait ProjectXml {
    fn part(&mut self, path: &str) -> Result<Vec<u8>, String>;
}

pub(super) struct SingleXml<'a>(pub(super) &'a [u8]);
impl ProjectXml for SingleXml<'_> {
    fn part(&mut self, path: &str) -> Result<Vec<u8>, String> {
        if path == "DOMDocument.xml" {
            Ok(self.0.to_vec())
        } else {
            Err(
                "this XFL document needs library files; supply its project folder or packaged XFL"
                    .into(),
            )
        }
    }
}

pub(super) struct Parts(BTreeMap<String, Vec<u8>>);
impl Parts {
    pub(super) fn read(parts: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        if parts.is_empty() || parts.len() > MAX_INPUT_PARTS {
            return Err("XFL XML part count exceeds the supported range".into());
        }
        let mut total = 0usize;
        let mut files = BTreeMap::new();
        for (path, data) in parts {
            total = total
                .checked_add(data.len())
                .ok_or("XFL part size overflow")?;
            if !xml_path(&path)
                || total > DRAW_ANIMATION_MAX_BYTES
                || data.len() > MAX_XML_BYTES
                || files.insert(path, data).is_some()
            {
                return Err("XFL folder contains unsafe, duplicate or oversized XML parts".into());
            }
        }
        if !files.contains_key("DOMDocument.xml") {
            return Err("XFL folder requires DOMDocument.xml".into());
        }
        Ok(Self(files))
    }
}
impl ProjectXml for Parts {
    fn part(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| format!("XFL project is missing {path:?}"))
    }
}

pub(super) struct Archive<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    files: BTreeSet<String>,
}
impl<'a> Archive<'a> {
    pub(super) fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let entries = ZipIterable::try_new(Cursor::new(bytes), Default::default())
            .map_err(zip_error)?
            .len();
        if entries == 0 || entries > MAX_INPUT_PARTS {
            return Err("FLA/XFL archive exceeds the ZIP entry limit".into());
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() != entries {
            return Err("FLA/XFL has duplicate ZIP entries".into());
        }
        archive.validate_header_consistency().map_err(zip_error)?;
        let mut expanded = 0u64;
        let mut files = BTreeSet::new();
        for index in 0..archive.len() {
            let file = archive.by_index_raw(index).map_err(zip_error)?;
            let name = file.name().map_err(zip_error)?;
            let normalized = name.trim_end_matches('/');
            if file.name_raw() != name.as_bytes()
                || !safe_path(normalized)
                || file.encrypted()
                || file.is_symlink()
                || !matches!(
                    file.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
                || file.is_dir() && file.size() != 0
                || !file.is_dir() && !file.is_file()
            {
                return Err(format!("unsafe FLA/XFL archive entry {name:?}"));
            }
            expanded = expanded
                .checked_add(file.size())
                .ok_or("FLA/XFL expanded size overflow")?;
            if expanded > DRAW_ANIMATION_MAX_BYTES as u64 {
                return Err("expanded FLA/XFL exceeds 16 MiB".into());
            }
            if file.is_file() && xml_path(&name) {
                if file.size() > MAX_XML_BYTES as u64 {
                    return Err(format!("XFL part {name:?} exceeds 4 MiB"));
                }
                files.insert(name.to_string());
            }
        }
        if !files.contains("DOMDocument.xml") {
            return Err("FLA/XFL archive has no root DOMDocument.xml".into());
        }
        Ok(Self { archive, files })
    }
}
impl ProjectXml for Archive<'_> {
    fn part(&mut self, path: &str) -> Result<Vec<u8>, String> {
        if !self.files.contains(path) {
            return Err(format!("FLA/XFL archive is missing {path:?}"));
        }
        let entry = self.archive.by_name(path).map_err(zip_error)?;
        let size = entry.size();
        let mut bytes = Vec::with_capacity(size as usize);
        entry
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(zip_error)?;
        if bytes.len() as u64 != size {
            return Err("XFL archive entry size disagrees with its content".into());
        }
        Ok(bytes)
    }
}

pub(super) fn xml_path(path: &str) -> bool {
    (path == "DOMDocument.xml" || path.starts_with("LIBRARY/") && path.ends_with(".xml"))
        && safe_path(path)
}
pub(super) fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 220
        && path.split('/').count() <= 8
        && path.split('/').all(|item| {
            !item.is_empty()
                && item != "."
                && item != ".."
                && !item.starts_with('.')
                && !item.chars().any(|ch| {
                    ch.is_control() || matches!(ch, '\\' | ':' | '<' | '>' | '|' | '?' | '*')
                })
        })
}
fn zip_error(error: impl std::fmt::Display) -> String {
    format!("invalid FLA/XFL ZIP archive: {error}")
}
