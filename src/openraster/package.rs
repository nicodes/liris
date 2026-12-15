use std::{
    collections::{HashMap, hash_map::Entry},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
};

use unicode_normalization::UnicodeNormalization;
use zip::{
    CompressionMethod, ZipArchive, ZipWriter, unstable::read::ZipIterable, write::SimpleFileOptions,
};

use super::ORA_MAX_BYTES;
use crate::PNG_IMPORT_MAX_BYTES;

const MIME_TYPE: &[u8] = b"image/openraster";
const STACK_PATH: &str = "stack.xml";
const MERGED_PATH: &str = "mergedimage.png";
const THUMBNAIL_PATH: &str = "Thumbnails/thumbnail.png";
const MAX_STACK_BYTES: usize = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;
const MAX_EXPANDED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 512;

pub(super) struct Package<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Package<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > ORA_MAX_BYTES {
            return Err(archive_limit());
        }
        // Inspect the count before ZipArchive allocates its central directory index.
        let metadata =
            ZipIterable::try_new(Cursor::new(bytes), Default::default()).map_err(zip_error)?;
        if metadata.len() > MAX_ENTRIES {
            return Err(entry_limit());
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
        if archive.len() > MAX_ENTRIES {
            return Err(entry_limit());
        }
        archive.validate_header_consistency().map_err(zip_error)?;

        let mut paths = Paths::default();
        let mut expanded = 0;
        for index in 0..archive.len() {
            let part = archive.by_index_raw(index).map_err(zip_error)?;
            let name = part.name().map_err(zip_error)?;
            let directory = part.is_dir();
            if part.name_raw() != name.as_bytes()
                || directory != name.ends_with('/')
                || part.is_symlink()
                || part.encrypted()
                || !matches!(
                    part.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
            {
                return Err(format!("unsupported OpenRaster ZIP entry {name:?}"));
            }
            let path = name.strip_suffix('/').unwrap_or(&name);
            paths.add(path, directory)?;
            let size = part.size();
            if directory && size != 0 {
                return Err(format!("OpenRaster directory {path:?} contains data"));
            }
            expanded = add_expanded(expanded, size)?;
            if path == STACK_PATH && (directory || size > MAX_STACK_BYTES as u64) {
                return Err("invalid or oversized OpenRaster stack.xml".into());
            }
        }

        let mut package = Self(archive);
        if package.read("mimetype", MIME_TYPE.len())? != MIME_TYPE {
            return Err("invalid OpenRaster mimetype".into());
        }
        if package.0.index_for_name(STACK_PATH).is_none() {
            return Err("OpenRaster archive lacks stack.xml".into());
        }
        Ok(package)
    }

    pub(super) fn stack_xml(&mut self) -> Result<String, String> {
        String::from_utf8(self.read(STACK_PATH, MAX_STACK_BYTES)?)
            .map_err(|_| "OpenRaster stack.xml is not valid UTF-8".into())
    }

    pub(super) fn png(&mut self, path: &str) -> Result<Vec<u8>, String> {
        validate_png_path(path)?;
        self.read(path, PNG_IMPORT_MAX_BYTES)
    }

    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        let part = self
            .0
            .by_name(path)
            .map_err(|error| read_error(path, error))?;
        let size = part.size();
        if !part.is_file() || size > limit as u64 {
            return Err(format!("invalid or oversized OpenRaster entry {path:?}"));
        }
        let mut data = Vec::with_capacity(size as usize);
        // Read one byte beyond the declared size to detect incorrect sizes and verify CRC at EOF.
        part.take(size + 1)
            .read_to_end(&mut data)
            .map_err(|error| read_error(path, error))?;
        if data.len() as u64 != size {
            return Err(format!(
                "invalid expanded size for OpenRaster entry {path:?}"
            ));
        }
        Ok(data)
    }
}

#[derive(Default)]
struct Paths(HashMap<String, (String, bool)>);

impl Paths {
    fn add(&mut self, path: &str, directory: bool) -> Result<(), String> {
        validate_path(path)?;
        for (separator, _) in path.match_indices('/') {
            self.insert(&path[..separator], true)?;
        }
        self.insert(path, directory)
    }

    fn insert(&mut self, path: &str, directory: bool) -> Result<(), String> {
        let canonical = path.nfc().flat_map(char::to_lowercase).collect();
        match self.0.entry(canonical) {
            Entry::Vacant(entry) => {
                entry.insert((path.to_owned(), directory));
                Ok(())
            }
            // A directory can appear explicitly as well as through references from children.
            Entry::Occupied(entry) if directory && entry.get().1 && entry.get().0 == path => Ok(()),
            Entry::Occupied(_) => Err(format!("ambiguous OpenRaster entry path {path:?}")),
        }
    }
}

fn validate_path(path: &str) -> Result<(), String> {
    let valid = path.len() <= MAX_PATH_BYTES
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.ends_with(['.', ' '])
                && !segment.chars().any(|ch| {
                    ch.is_control()
                        || matches!(
                            ch,
                            '\\' | ':' | '%' | '?' | '#' | '<' | '>' | '"' | '|' | '*'
                        )
                })
        });
    if !valid {
        return Err(format!("unsafe OpenRaster entry path {path:?}"));
    }
    Ok(())
}

fn validate_png_path(path: &str) -> Result<(), String> {
    validate_path(path)?;
    if !path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"))
    {
        return Err(format!("OpenRaster image must use a PNG path: {path:?}"));
    }
    Ok(())
}

fn add_expanded(current: u64, size: u64) -> Result<u64, String> {
    current
        .checked_add(size)
        .filter(|total| *total <= MAX_EXPANDED_BYTES)
        .ok_or_else(|| "OpenRaster archive exceeds the 64 MiB expanded size limit".into())
}

fn entry_limit() -> String {
    format!("OpenRaster archive exceeds {MAX_ENTRIES} entries")
}

fn archive_limit() -> String {
    format!("OpenRaster archive exceeds {ORA_MAX_BYTES} bytes")
}

fn zip_error(error: zip::result::ZipError) -> String {
    format!("invalid OpenRaster ZIP archive: {error}")
}

fn read_error(path: &str, error: impl std::fmt::Display) -> String {
    format!("cannot read OpenRaster entry {path:?}: {error}")
}

// ZipWriter may seek back to finish a local header. Enforce the output limit for each write,
// including the central directory, without buffering an oversized archive first.
#[derive(Default)]
struct BoundedArchive(Cursor<Vec<u8>>);

impl Write for BoundedArchive {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let end = self
            .0
            .position()
            .checked_add(bytes.len() as u64)
            .filter(|end| *end <= ORA_MAX_BYTES as u64)
            .ok_or_else(|| io::Error::other(archive_limit()))? as usize;
        let buffer = self.0.get_mut();
        if end > buffer.capacity() {
            let capacity = end
                .max(buffer.capacity().saturating_mul(2))
                .min(ORA_MAX_BYTES);
            buffer
                .try_reserve_exact(capacity - buffer.len())
                .map_err(io::Error::other)?;
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Seek for BoundedArchive {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

pub(super) fn write_package(
    stack: &str,
    images: &[(&str, &[u8])],
    merged: &[u8],
    thumbnail: &[u8],
) -> Result<Vec<u8>, String> {
    if images.len() > MAX_ENTRIES - 4 {
        return Err(entry_limit());
    }
    if stack.len() > MAX_STACK_BYTES {
        return Err("OpenRaster stack.xml exceeds 2 MiB".into());
    }
    let mut paths = Paths::default();
    let mut expanded = (MIME_TYPE.len() + stack.len()) as u64;
    for (path, png) in images
        .iter()
        .copied()
        .chain([(MERGED_PATH, merged), (THUMBNAIL_PATH, thumbnail)])
    {
        validate_png_path(path)?;
        paths.add(path, false)?;
        if png.is_empty() || png.len() > PNG_IMPORT_MAX_BYTES {
            return Err(format!(
                "invalid or oversized OpenRaster PNG entry {path:?}"
            ));
        }
        expanded = add_expanded(expanded, png.len() as u64)?;
    }
    if images.iter().any(|(path, _)| !path.starts_with("data/")) {
        return Err("OpenRaster layer PNGs must use paths under data/".into());
    }

    let mut archive = ZipWriter::new(BoundedArchive::default());
    let stored = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default());
    let parts = [
        ("mimetype", MIME_TYPE, stored),
        (
            STACK_PATH,
            stack.as_bytes(),
            stored.compression_method(CompressionMethod::Deflated),
        ),
    ];
    for (path, body, options) in parts.into_iter().chain(
        images
            .iter()
            .copied()
            .chain([(MERGED_PATH, merged), (THUMBNAIL_PATH, thumbnail)])
            .map(|(path, png)| (path, png, stored)),
    ) {
        archive.start_file(path, options).map_err(zip_error)?;
        archive
            .write_all(body)
            .map_err(|error| format!("cannot write OpenRaster entry {path:?}: {error}"))?;
    }
    archive
        .finish()
        .map(|writer| writer.0.into_inner())
        .map_err(zip_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, bytes) in parts {
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn roundtrip_is_deterministic_and_keeps_png_bytes() {
        let stack = "<image w=\"2\" h=\"1\"><stack/></image>";
        let images: &[(&str, &[u8])] = &[("data/雪.png", b"a"), ("data/b.png", b"bee")];
        let output = write_package(stack, images, b"merged", b"thumbnail").unwrap();
        assert_eq!(
            output,
            write_package(stack, images, b"merged", b"thumbnail").unwrap()
        );
        let mut zip = ZipArchive::new(Cursor::new(&output)).unwrap();
        let first = zip.by_index(0).unwrap();
        assert_eq!(first.name().unwrap(), "mimetype");
        assert_eq!(first.header_start(), 0);
        assert_eq!(first.compression(), CompressionMethod::Stored);

        let mut package = Package::open(&output).unwrap();
        assert_eq!(package.stack_xml().unwrap(), stack);
        assert_eq!(package.png("data/雪.png").unwrap(), b"a");
        assert_eq!(package.png(MERGED_PATH).unwrap(), b"merged");
        assert_eq!(package.png(THUMBNAIL_PATH).unwrap(), b"thumbnail");
        assert!(package.png("data/missing.png").is_err());
    }

    #[test]
    fn validates_mimetype_and_utf8_stack() {
        assert!(
            Package::open(&archive(&[
                ("mimetype", b"image/openraster\n"),
                (STACK_PATH, b"<a/>")
            ]))
            .is_err()
        );
        assert!(Package::open(&archive(&[("mimetype", MIME_TYPE)])).is_err());
        let input = archive(&[("mimetype", MIME_TYPE), (STACK_PATH, b"\xff")]);
        assert!(Package::open(&input).unwrap().stack_xml().is_err());
    }

    #[test]
    fn rejects_traversal_conflicts_duplicates_and_encrypted_entries() {
        let input = |paths: &[&str]| {
            let mut all = vec![("mimetype", MIME_TYPE), (STACK_PATH, b"<a/>")];
            all.extend(paths.iter().map(|&path| (path, b"x".as_slice())));
            archive(&all)
        };
        for paths in [
            &["../bad.png"][..],
            &["/data/bad.png"],
            &["data\\bad.png"],
            &["data/%2E%2E/bad.png"],
            &["data", "data/child.png"],
            &["Data/one.png", "data/two.png"],
            &["data/é.png", "data/e\u{0301}.png"],
        ] {
            assert!(Package::open(&input(paths)).is_err(), "{paths:?}");
        }

        // The writer forbids duplicates, so rename both copies of the second path in the
        // local and central directory headers to exercise the reader.
        let mut duplicate = input(&["data/one.png", "data/two.png"]);
        let original = b"data/two.png";
        for start in 0..=duplicate.len() - original.len() {
            if &duplicate[start..start + original.len()] == original {
                duplicate[start..start + original.len()].copy_from_slice(b"data/one.png");
            }
        }
        assert!(Package::open(&duplicate).is_err());

        let mut encrypted = input(&[]);
        let central = ZipArchive::new(Cursor::new(&encrypted))
            .unwrap()
            .central_directory_start() as usize;
        encrypted[6] |= 1;
        encrypted[central + 8] |= 1;
        assert!(Package::open(&encrypted).is_err());
    }

    #[test]
    fn enforces_size_limits_on_read_and_write() {
        let input = archive(&[
            ("mimetype", MIME_TYPE),
            (STACK_PATH, &vec![b' '; MAX_STACK_BYTES + 1]),
        ]);
        assert!(Package::open(&input).is_err());

        let names: Vec<_> = (0..MAX_ENTRIES).map(|i| format!("data/{i}.png")).collect();
        let mut parts = vec![("mimetype", MIME_TYPE), (STACK_PATH, b"<a/>")];
        parts.extend(names.iter().map(|path| (path.as_str(), b"x".as_slice())));
        assert!(Package::open(&archive(&parts)).is_err());

        let image = vec![42; PNG_IMPORT_MAX_BYTES + 1];
        let oversized = archive(&[
            ("mimetype", MIME_TYPE),
            (STACK_PATH, b"<a/>"),
            ("data/a.png", &image),
        ]);
        assert!(
            Package::open(&oversized)
                .unwrap()
                .png("data/a.png")
                .is_err()
        );
        assert!(write_package("<a/>", &[("data/a.png", &image)], b"m", b"t").is_err());
        let image = &image[..PNG_IMPORT_MAX_BYTES];
        assert!(
            write_package(
                "<a/>",
                &[("data/a.png", image), ("data/b.png", image)],
                b"m",
                b"t"
            )
            .is_err()
        );
        assert!(add_expanded(MAX_EXPANDED_BYTES, 1).is_err());
        assert!(write_package("<a/>", &[("wrong.png", b"x")], b"m", b"t").is_err());
    }
}
