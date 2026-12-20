//! Inspect MOV box boundaries without buffering picture or sound samples.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

use super::local_error;

const INVALID: &str = "Invalid self-contained MOV or MP4 container";
const EXTERNAL: &str = "External MOV or MP4 media references are unsupported";

#[derive(Clone, Copy)]
struct BoxRange {
    kind: [u8; 4],
    start: u64,
    end: u64,
}

pub(super) fn check(file: &mut File) -> Result<(), String> {
    let length = file.metadata().map_err(local_error)?.len();
    let top = boxes(file, 0, length, 65_536)?;
    let brand = only_box(&top, b"ftyp")?;
    let brand_length = brand.end - brand.start;
    if brand_length < 8
        || !brand_length.is_multiple_of(4)
        || !top
            .iter()
            .any(|atom| atom.kind == *b"mdat" && atom.end > atom.start)
    {
        return Err(INVALID.into());
    }
    let movie = only_box(&top, b"moov")?;
    let children = boxes(file, movie.start, movie.end, 256)?;
    if children
        .iter()
        .any(|atom| matches!(&atom.kind, b"rmra" | b"rmda" | b"rdrf"))
    {
        return Err(EXTERNAL.into());
    }
    let mut tracks = children
        .iter()
        .filter(|atom| atom.kind == *b"trak")
        .peekable();
    if tracks.peek().is_none() {
        return Err(INVALID.into());
    }
    for track in tracks {
        let media = child(file, track, b"mdia")?;
        let info = child(file, &media, b"minf")?;
        let references = child(file, &info, b"dinf")?;
        let table = child(file, &references, b"dref")?;
        if table.end - table.start != 20 {
            return Err(EXTERNAL.into());
        }
        let entry = read_at::<20>(file, table.start)?;
        // ISO MP4 writes an empty local URL. Native QuickTime writes an empty
        // alias with the same self-contained flag and no external alias data.
        if entry[..12] != [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 12]
            || !matches!(&entry[12..16], b"url " | b"alis")
            || entry[16..] != [0, 0, 0, 1]
        {
            return Err(EXTERNAL.into());
        }
        let samples = child(file, &info, b"stbl")?;
        let descriptions = child(file, &samples, b"stsd")?;
        if descriptions.end - descriptions.start < 8 {
            return Err(INVALID.into());
        }
        let header = read_at::<8>(file, descriptions.start)?;
        let entries = boxes(file, descriptions.start + 8, descriptions.end, 64)?;
        if header[..4] != [0; 4]
            || entries.is_empty()
            || u32::from_be_bytes(header[4..].try_into().unwrap()) as usize != entries.len()
        {
            return Err(INVALID.into());
        }
        for sample in entries {
            if sample.end - sample.start < 8 || read_at::<8>(file, sample.start)?[6..] != [0, 1] {
                return Err(EXTERNAL.into());
            }
        }
    }
    file.rewind().map_err(local_error)
}

fn child(file: &mut File, parent: &BoxRange, kind: &[u8; 4]) -> Result<BoxRange, String> {
    only_box(&boxes(file, parent.start, parent.end, 256)?, kind)
}

fn only_box(boxes: &[BoxRange], kind: &[u8; 4]) -> Result<BoxRange, String> {
    let mut matches = boxes.iter().filter(|atom| &atom.kind == kind);
    let result = matches.next().copied().ok_or(INVALID)?;
    if matches.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(result)
}

fn boxes(file: &mut File, mut start: u64, end: u64, limit: usize) -> Result<Vec<BoxRange>, String> {
    let mut ranges = Vec::new();
    while start < end {
        if end - start < 8 || ranges.len() >= limit {
            return Err(INVALID.into());
        }
        let header = read_at::<8>(file, start)?;
        let parsed_size = u32::from_be_bytes(header[..4].try_into().unwrap());
        let (size, header_size) = match parsed_size {
            0 => (end - start, 8),
            1 if end - start >= 16 => (u64::from_be_bytes(read_at::<8>(file, start + 8)?), 16),
            1 => return Err(INVALID.into()),
            size => (u64::from(size), 8),
        };
        if size < header_size || size > end - start {
            return Err(INVALID.into());
        }
        ranges.push(BoxRange {
            kind: header[4..].try_into().unwrap(),
            start: start + header_size,
            end: start + size,
        });
        start += size;
    }
    Ok(ranges)
}

fn read_at<const N: usize>(file: &mut File, offset: u64) -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(offset)).map_err(local_error)?;
    file.read_exact(&mut bytes).map_err(local_error)?;
    Ok(bytes)
}
