//! Portable AAF input reads only explicit entries from the supplied ZIP bytes.
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};

use serde_json::{Value, json};
use zip::ZipArchive;

use super::{
    AAF_MAX_BYTES, AAF_MAX_MEDIA_BYTES, Aaf, AafImport, AafMediaRequirement, AafOptions,
    AafSelection, read_aaf,
};

pub const AAF_EXCHANGE_MAX_BYTES: usize = crate::INTERCHANGE_MAX_BYTES;

struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    timeline: Vec<u8>,
    entries: BTreeMap<String, usize>,
}

impl<'a> Package<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > AAF_EXCHANGE_MAX_BYTES {
            return Err("AAF package exceeds 64 MiB".into());
        }
        let archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        let mut package = Self {
            archive,
            timeline: Vec::new(),
            entries: BTreeMap::new(),
        };
        if package.archive.len() > 257 {
            return Err("AAF package exceeds the entry count limit".into());
        }
        let mut names = BTreeSet::new();
        let mut total = 0u64;
        for index in 0..package.archive.len() {
            let entry = package.archive.by_index(index).map_err(zip_error)?;
            let name = entry.name().map_err(zip_error)?.into_owned();
            if !names.insert(name.clone())
                || entry.encrypted()
                || entry
                    .unix_mode()
                    .is_some_and(|mode| mode & 0o170000 == 0o120000)
                || !matches!(
                    entry.compression(),
                    zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
                )
            {
                return Err("duplicate, unsafe or unsupported AAF package entry".into());
            }
            if name == "media/" && entry.is_dir() && entry.size() == 0 {
                continue;
            }
            let maximum = match name.as_str() {
                "timeline.aaf" => AAF_MAX_BYTES,
                _ => media_limit(&name)
                    .ok_or_else(|| format!("unexpected AAF package entry {name:?}"))?,
            };
            if !entry.is_file() || entry.size() > maximum as u64 || entry.size() == 0 {
                return Err("invalid or oversized AAF package entry".into());
            }
            total = total
                .checked_add(entry.size())
                .ok_or("AAF package size overflow")?;
            if total > AAF_EXCHANGE_MAX_BYTES as u64 {
                return Err("expanded AAF package exceeds 64 MiB".into());
            }
            package.entries.insert(name, index);
        }
        package.timeline = package.read("timeline.aaf", AAF_MAX_BYTES)?;
        Ok(package)
    }

    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let index = *self
            .entries
            .get(path)
            .ok_or_else(|| format!("AAF package lacks {path:?}"))?;
        let part = self.archive.by_index(index).map_err(zip_error)?;
        let size = part.size() as usize;
        if size > limit {
            return Err("AAF package source exceeds its media type limit".into());
        }
        let mut bytes = Vec::with_capacity(size);
        part.take((size + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(zip_error)?;
        if bytes.len() != size {
            return Err("AAF package source size differs from its directory entry".into());
        }
        Ok(bytes)
    }
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("invalid AAF package: {error}")
}

pub(super) fn media_limit(path: &str) -> Option<usize> {
    let entry = path.strip_prefix("media/")?;
    let (prefix, maximum) = if let Some(number) = entry
        .strip_prefix("clip-")
        .and_then(|name| name.strip_suffix(".mov"))
    {
        (number, crate::MOV_IMPORT_MAX_BYTES)
    } else if let Some(number) = entry
        .strip_prefix("audio-")
        .and_then(|name| name.strip_suffix(".wav"))
    {
        (number, crate::WAV_IMPORT_MAX_BYTES)
    } else {
        return None;
    };
    if prefix.is_empty()
        || prefix.len() > 3
        || prefix.starts_with('0')
        || !prefix.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some(maximum)
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

/// Inspects explicitly provided AAF or a portable AAF ZIP.
pub fn read_aaf_exchange(bytes: &[u8], composition: Option<&str>) -> Result<Value, String> {
    if !is_zip(bytes) {
        return read_aaf(bytes, composition);
    }
    let package = Package::new(bytes)?;
    let mut report = read_aaf(&package.timeline, composition)?;
    report["package"] = json!(true);
    if report["sources"].is_object() {
        let aaf = Aaf::read(&package.timeline)?;
        let plan = aaf.plan(aaf.composition(composition)?)?;
        let mut unavailable = BTreeSet::new();
        for (id, source) in plan.sources {
            if let Some(locator) = source
                .local_locator
                .as_ref()
                .filter(|path| package.entries.contains_key(*path))
            {
                report["sources"][&id]["packaged"] = json!(true);
                report["sources"][&id]["package_entry"] = json!(locator);
            } else if !source.embedded {
                unavailable.insert(id);
            }
        }
        if let Some(tracks) = report["tracks"].as_array_mut() {
            for track in tracks {
                let missing = track["clips"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|clip| clip["source"].as_str())
                    .any(|id| unavailable.contains(id));
                if missing {
                    track["unsupported"] =
                        json!("AAF package lacks a portable local entry for a selected source");
                }
            }
        }
    }
    Ok(report)
}

/// Resolves selected tracks either from explicit local mappings or from a supplied portable package.
pub fn resolve_aaf_exchange(
    bytes: &[u8],
    options: AafOptions,
    supplied: &[String],
    read: impl FnMut(&AafMediaRequirement) -> Result<Vec<u8>, String>,
) -> Result<AafImport, String> {
    if !is_zip(bytes) {
        return AafSelection::new(bytes, options)?.resolve(supplied, read);
    }
    if !supplied.is_empty() {
        return Err("AAF package import uses entries from the supplied ZIP. For other files, provide raw AAF and explicit mappings.".into());
    }
    let mut package = Package::new(bytes)?;
    let aaf = std::mem::take(&mut package.timeline);
    let selection = AafSelection::new(&aaf, options)?;
    let locators = selection.package_locators()?;
    let ids = locators.keys().cloned().collect::<Vec<_>>();
    selection.resolve(&ids, |requirement| {
        package.read(
            &locators[&requirement.id],
            requirement.maximum_bytes.min(AAF_MAX_MEDIA_BYTES),
        )
    })
}
