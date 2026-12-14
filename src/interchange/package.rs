use crate::INTERCHANGE_MAX_BYTES;
use std::{
    collections::BTreeSet,
    io::{Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive, unstable::read::ZipIterable};

pub(crate) struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    media: BTreeSet<String>,
    pub(crate) format: Format,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Otio,
    Fcpxml,
}

impl<'a> Package<'a> {
    pub(crate) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > INTERCHANGE_MAX_BYTES {
            return Err("interchange input exceeds 64 MiB".into());
        }
        let directory =
            ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(zip_error)?;
        let entries = directory.len();
        if entries > 512 {
            return Err("interchange package exceeds 512 ZIP entries".into());
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() != entries {
            return Err("duplicate interchange ZIP entries".into());
        }
        archive.validate_header_consistency().map_err(zip_error)?;
        let mut media = BTreeSet::new();
        let mut expanded = 0_u64;
        let mut format = None;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(zip_error)?;
            let name = entry.name().map_err(zip_error)?;
            if entry.name_raw() != name.as_bytes()
                || entry.is_symlink()
                || entry.encrypted()
                || !matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
            {
                return Err(format!("unsupported interchange ZIP entry {name:?}"));
            }
            expanded = expanded
                .checked_add(entry.size())
                .ok_or("interchange expanded size overflow")?;
            if expanded > INTERCHANGE_MAX_BYTES as u64 {
                return Err("expanded interchange package exceeds 64 MiB".into());
            }
            match name.as_ref() {
                "media/" if entry.is_dir() && entry.size() == 0 => {}
                path @ ("timeline.otio" | "timeline.fcpxml")
                    if entry.is_file() && entry.size() <= 8 * 1024 * 1024 =>
                {
                    let found = if path == "timeline.otio" {
                        Format::Otio
                    } else {
                        Format::Fcpxml
                    };
                    if format.replace(found).is_some() {
                        return Err("interchange ZIP must contain exactly one root timeline".into());
                    }
                }
                path if entry.is_file() && media_path(path) => {
                    media.insert(path.to_owned());
                }
                _ => return Err(format!("invalid interchange ZIP entry {name:?}")),
            }
        }
        Ok(Self {
            archive,
            media,
            format: format.ok_or("interchange ZIP has no root timeline")?,
        })
    }

    pub(crate) fn require_references(&self, paths: &BTreeSet<&str>) -> Result<(), String> {
        if self
            .media
            .iter()
            .map(String::as_str)
            .ne(paths.iter().copied())
        {
            return Err("interchange package has missing or unreferenced media entries".into());
        }
        Ok(())
    }

    pub(crate) fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let part = self.archive.by_name(path).map_err(zip_error)?;
        let size = part.size();
        if size > limit as u64 || !part.is_file() {
            return Err(format!(
                "invalid or oversized interchange ZIP entry {path:?}"
            ));
        }
        let mut data = Vec::with_capacity(size as usize);
        part.take(size + 1)
            .read_to_end(&mut data)
            .map_err(zip_error)?;
        if data.len() as u64 != size {
            return Err(format!(
                "interchange ZIP entry {path:?} has an incorrect size"
            ));
        }
        Ok(data)
    }
}

pub(crate) fn media_path(path: &str) -> bool {
    path.strip_prefix("media/").is_some_and(|file| {
        let Some((stem, ext)) = file.rsplit_once('.') else {
            return false;
        };
        !stem.is_empty()
            && stem.len() <= 128
            && matches!(ext, "mov" | "wav")
            && stem
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            && !stem.starts_with('.')
    })
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("invalid interchange ZIP package: {error}")
}
