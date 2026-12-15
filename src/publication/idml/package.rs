use std::{
    collections::BTreeSet,
    io::{Cursor, Read, Write},
};

use zip::{
    CompressionMethod, ZipArchive, ZipWriter, unstable::read::ZipIterable, write::SimpleFileOptions,
};

use crate::bounded_output::LimitedOutput;

use super::{IDML_MAX_BYTES, MIME};

const EXPANDED: u64 = 32 * 1024 * 1024;
const ENTRIES: usize = 512;
const PART: u64 = 4 * 1024 * 1024;
const XML_NODES: u32 = 100_000;

pub(super) struct Package<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > IDML_MAX_BYTES {
            return Err("IDML file exceeds 16 MiB".into());
        }
        let rows = ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(error)?;
        if rows.len() > ENTRIES {
            return Err("IDML package has too many entries".into());
        }
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(error)?;
        if zip.len() != rows.len() {
            return Err("duplicate IDML ZIP entry".into());
        }
        zip.validate_header_consistency().map_err(error)?;
        let mut names = BTreeSet::new();
        let mut expanded = 0_u64;
        for index in 0..zip.len() {
            let part = zip.by_index_raw(index).map_err(error)?;
            let name = part.name().map_err(error)?;
            let canonical = name.strip_suffix('/').unwrap_or(&name);
            if part.name_raw() != name.as_bytes()
                || !valid_path(canonical)
                || !names.insert(canonical.to_ascii_lowercase())
                || part.encrypted()
                || part.is_symlink()
                || !matches!(
                    part.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
                || part.is_dir() && part.size() != 0
            {
                return Err(format!("invalid or unsupported IDML ZIP entry {name:?}"));
            }
            expanded = expanded
                .checked_add(part.size())
                .filter(|total| *total <= EXPANDED)
                .ok_or("IDML expanded archive exceeds 32 MiB")?;
            if part.size() > PART {
                return Err(format!("IDML ZIP entry {name:?} exceeds 4 MiB"));
            }
        }
        let mut package = Self(zip);
        if package.read("mimetype")? != MIME {
            return Err("not an IDML package".into());
        }
        Ok(package)
    }

    pub(super) fn read(&mut self, path: &str) -> Result<String, String> {
        if !valid_path(path) {
            return Err(format!("unsafe IDML XML path {path:?}"));
        }
        let part = self.0.by_name(path).map_err(error)?;
        let size = part.size();
        if !part.is_file() || size > PART {
            return Err(format!("invalid IDML XML part {path:?}"));
        }
        let mut data = Vec::with_capacity(size as usize);
        part.take(size + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() as u64 != size {
            return Err(format!("truncated IDML part {path:?}"));
        }
        String::from_utf8(data).map_err(|_| format!("IDML part {path:?} is not UTF-8"))
    }
}

pub(super) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 256
        && path.split('/').all(|piece| {
            !piece.is_empty()
                && piece != "."
                && piece != ".."
                && !piece.ends_with('.')
                && piece
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.'))
        })
}

pub(super) fn parse(input: &str) -> Result<roxmltree::Document<'_>, String> {
    roxmltree::Document::parse_with_options(
        input,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: XML_NODES,
            ..Default::default()
        },
    )
    .map_err(|e| format!("invalid IDML XML: {e}"))
}

fn error(error: zip::result::ZipError) -> String {
    format!("invalid IDML ZIP: {error}")
}

pub(super) fn write(parts: Vec<(String, String)>) -> Result<Vec<u8>, String> {
    let mut archive =
        ZipWriter::new_stream(LimitedOutput::new(IDML_MAX_BYTES as u64, "IDML package"));
    for (name, contents) in std::iter::once(("mimetype".into(), MIME.into())).chain(parts) {
        let compression = if name == "mimetype" {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        archive
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(compression),
            )
            .map_err(error)?;
        archive
            .write_all(contents.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    archive
        .finish()
        .map(|output| output.into_inner().bytes)
        .map_err(error)
}
