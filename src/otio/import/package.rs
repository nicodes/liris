use crate::OTIO_MAX_BYTES;
use std::{
    collections::BTreeSet,
    io::{Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive, unstable::read::ZipIterable};

pub(super) struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    media: BTreeSet<String>,
}

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > OTIO_MAX_BYTES {
            return Err("OTIO input exceeds 64 MiB".into());
        }
        let directory =
            ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(zip_error)?;
        let entries = directory.len();
        if entries > 512 {
            return Err("OTIO package exceeds 512 ZIP entries".into());
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() != entries {
            return Err("duplicate OTIO ZIP entries".into());
        }
        archive.validate_header_consistency().map_err(zip_error)?;
        let mut media = BTreeSet::new();
        let mut expanded = 0_u64;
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
                return Err(format!("unsupported OTIO ZIP entry {name:?}"));
            }
            expanded = expanded
                .checked_add(entry.size())
                .ok_or("OTIO expanded size overflow")?;
            if expanded > OTIO_MAX_BYTES as u64 {
                return Err("expanded OTIO package exceeds 64 MiB".into());
            }
            match name.as_ref() {
                "media/" if entry.is_dir() && entry.size() == 0 => {}
                "timeline.otio" if entry.is_file() && entry.size() <= 8 * 1024 * 1024 => {}
                path if entry.is_file() && media_path(path) => {
                    media.insert(path.to_owned());
                }
                _ => return Err(format!("invalid OTIO ZIP entry {name:?}")),
            }
        }
        Ok(Self { archive, media })
    }

    pub(super) fn require_references(&self, paths: &BTreeSet<&str>) -> Result<(), String> {
        if self
            .media
            .iter()
            .map(String::as_str)
            .ne(paths.iter().copied())
        {
            return Err("OTIO package has missing or unreferenced media entries".into());
        }
        Ok(())
    }

    pub(super) fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let part = self.archive.by_name(path).map_err(zip_error)?;
        let size = part.size();
        if size > limit as u64 || !part.is_file() {
            return Err(format!("invalid or oversized OTIO ZIP entry {path:?}"));
        }
        let mut data = Vec::with_capacity(size as usize);
        part.take(size + 1)
            .read_to_end(&mut data)
            .map_err(zip_error)?;
        if data.len() as u64 != size {
            return Err(format!("OTIO ZIP entry {path:?} has an incorrect size"));
        }
        Ok(data)
    }
}

pub(super) fn media_path(path: &str) -> bool {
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
    format!("invalid OTIO ZIP package: {error}")
}
