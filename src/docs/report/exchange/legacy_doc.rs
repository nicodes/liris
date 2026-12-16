use std::collections::{BTreeMap, HashSet};

use super::{
    Docs,
    import::{ImportedParagraph, ImportedReport},
    rtf::windows,
};
use crate::docs::{Marks, SOFT_LINE_BREAK, TXT_IMPORT_MAX_BYTES};

const SECTOR: usize = 512;
const MINI: usize = 64;
const MINI_LIMIT: usize = 4096;
const END: u32 = 0xffff_fffe;
const FAT: u32 = 0xffff_fffd;

pub(super) fn read(data: &[u8]) -> Result<Docs, String> {
    let mut cfb = Compound::new(data)?;
    let directory_start = u32_at(data, 48)?;
    let directory = cfb.regular(directory_start, None, 512 * 128)?;
    let entries = Directory::read(&directory)?;
    let word = entries
        .streams
        .get("WordDocument")
        .ok_or("missing DOC WordDocument stream")?;
    let table_info = entries.root;
    let mini_count = u32_at(data, 64)? as usize;
    if mini_count > 128 {
        return Err("DOC mini allocation table exceeds its limit".into());
    }
    let mini_table = if mini_count == 0 {
        Vec::new()
    } else {
        cfb.regular(u32_at(data, 60)?, Some(mini_count * SECTOR), 128 * SECTOR)?
    };
    let mini_stream = if table_info.size == 0 {
        Vec::new()
    } else {
        cfb.regular(table_info.first, Some(table_info.size), 4 * 1024 * 1024)?
    };
    let mut mini = MiniCompound {
        data: &mini_stream,
        fat: read_words(&mini_table)?,
        owners: HashSet::new(),
    };
    let word = stream(word, &mut cfb, &mut mini)?;
    let flags = u16_at(&word, 10)?;
    let version = u16_at(&word, 2)?;
    if u16_at(&word, 0)? != 0xa5ec || !matches!(version, 0x00c1 | 0x00d9 | 0x0101 | 0x010c | 0x0112)
    {
        return Err(
            "unsupported binary Word format. Expected a Word 97–2003 DOC main story.".into(),
        );
    }
    if flags & 0x8100 != 0 {
        return Err("encrypted or obfuscated DOC is unsupported".into());
    }
    if flags & 0x0001 != 0 {
        return Err("Word templates are unsupported".into());
    }
    let name = if flags & 0x0200 == 0 {
        "0Table"
    } else {
        "1Table"
    };
    let table = entries
        .streams
        .get(name)
        .ok_or("missing DOC piece table stream")?;
    let table = stream(table, &mut cfb, &mut mini)?;
    let body = story(&word, &table)?;
    let mut docs = ImportedReport::new(Default::default());
    let mut paragraph = ImportedParagraph::default();
    let mut last_terminator = false;
    for ch in body.chars() {
        match ch {
            '\r' | '\u{c}' => {
                paragraph.page_break = ch == '\u{c}';
                docs.paragraph(std::mem::take(&mut paragraph))?;
                last_terminator = true;
            }
            '\u{b}' => {
                paragraph.push(SOFT_LINE_BREAK.encode_utf8(&mut [0; 4]), Marks::default())?;
                last_terminator = false;
            }
            ch if !ch.is_control() || ch == '\t' => {
                paragraph.push(ch.encode_utf8(&mut [0; 4]), Marks::default())?;
                last_terminator = false;
            }
            _ => {
                return Err(
                    "DOC contains fields, objects, tables or unsupported story controls".into(),
                );
            }
        }
    }
    if !last_terminator {
        docs.paragraph(paragraph)?;
    }
    docs.finish(false)
}

struct Compound<'a> {
    data: &'a [u8],
    fat: Vec<u32>,
    owners: HashSet<u32>,
}

impl<'a> Compound<'a> {
    fn new(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < SECTOR * 3
            || data.len() > crate::docs::DOCX_IMPORT_MAX_BYTES
            || !data.len().is_multiple_of(SECTOR)
            || !data.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1")
        {
            return Err("expected a version-3 compound binary DOC file of at most 16 MiB".into());
        }
        if u16_at(data, 26)? != 3
            || u16_at(data, 28)? != 0xfffe
            || u16_at(data, 30)? != 9
            || u16_at(data, 32)? != 6
            || u32_at(data, 56)? != MINI_LIMIT as u32
        {
            return Err("unsupported DOC compound sector layout".into());
        }
        let fats = u32_at(data, 44)? as usize;
        if !(1..=109).contains(&fats) || u32_at(data, 68)? != END || u32_at(data, 72)? != 0 {
            return Err("DOC compound allocation uses unsupported external DIFAT sectors".into());
        }
        let mut result = Self {
            data,
            fat: Vec::with_capacity(fats * SECTOR / 4),
            owners: HashSet::new(),
        };
        for i in 0..fats {
            let allocation = u32_at(data, 76 + i * 4)?;
            if !result.owners.insert(allocation) {
                return Err("duplicate DOC FAT sector".into());
            }
            result
                .fat
                .extend(read_words(sector(data, allocation, SECTOR, SECTOR)?)?);
        }
        if result.fat.len() < data.len() / SECTOR - 1
            || result
                .owners
                .iter()
                .any(|&id| result.fat.get(id as usize) != Some(&FAT))
        {
            return Err("invalid DOC compound allocation map".into());
        }
        Ok(result)
    }

    fn regular(
        &mut self,
        first: u32,
        expected: Option<usize>,
        max: usize,
    ) -> Result<Vec<u8>, String> {
        chain(
            self.data,
            &self.fat,
            &mut self.owners,
            first,
            expected,
            max,
            (SECTOR, SECTOR),
        )
    }
}

struct MiniCompound<'a> {
    data: &'a [u8],
    fat: Vec<u32>,
    owners: HashSet<u32>,
}

#[derive(Clone, Copy)]
struct Entry {
    first: u32,
    size: usize,
}

struct Directory {
    root: Entry,
    streams: BTreeMap<String, Entry>,
}

impl Directory {
    fn read(directory: &[u8]) -> Result<Self, String> {
        let mut root = None;
        let mut streams = BTreeMap::new();
        for (index, entry) in directory.chunks_exact(128).enumerate() {
            let kind = entry[66];
            if kind == 0 {
                continue;
            }
            let count = u16_at(entry, 64)? as usize;
            if !(2..=64).contains(&count)
                || !count.is_multiple_of(2)
                || u16_at(entry, count - 2)? != 0
            {
                return Err("invalid DOC compound directory name".into());
            }
            let name = utf16(&entry[..count - 2])?;
            let first = u32_at(entry, 116)?;
            let size = u32_at(entry, 120)? as usize;
            if u32_at(entry, 124)? != 0 || size > crate::docs::DOCX_IMPORT_MAX_BYTES {
                return Err("oversized DOC compound stream".into());
            }
            let descriptor = Entry { first, size };
            match (index, kind, name.as_str()) {
                (0, 5, "Root Entry") => root = Some(descriptor),
                (
                    _,
                    2,
                    "WordDocument"
                    | "0Table"
                    | "1Table"
                    | "Data"
                    | "\u{5}SummaryInformation"
                    | "\u{5}DocumentSummaryInformation"
                    | "\u{1}CompObj",
                ) => {
                    if streams.insert(name, descriptor).is_some() {
                        return Err("duplicate DOC stream".into());
                    }
                }
                _ => {
                    return Err(
                        "DOC contains a template, macro, embedded storage or unsupported stream"
                            .into(),
                    );
                }
            }
        }
        Ok(Self {
            root: root.ok_or("missing DOC compound root storage")?,
            streams,
        })
    }
}

fn stream(
    entry: &Entry,
    cfb: &mut Compound<'_>,
    mini: &mut MiniCompound<'_>,
) -> Result<Vec<u8>, String> {
    if entry.size < MINI_LIMIT {
        chain(
            mini.data,
            &mini.fat,
            &mut mini.owners,
            entry.first,
            Some(entry.size),
            MINI_LIMIT,
            (MINI, 0),
        )
    } else {
        cfb.regular(
            entry.first,
            Some(entry.size),
            crate::docs::DOCX_IMPORT_MAX_BYTES,
        )
    }
}

fn chain(
    data: &[u8],
    fat: &[u32],
    owners: &mut HashSet<u32>,
    mut next: u32,
    expected: Option<usize>,
    max: usize,
    geometry: (usize, usize),
) -> Result<Vec<u8>, String> {
    let (width, offset) = geometry;
    let mut output = Vec::new();
    while next != END {
        if !owners.insert(next) {
            return Err("overlapping or cyclic DOC compound streams".into());
        }
        let original = output.len();
        if original + width > max.div_ceil(width) * width {
            return Err("DOC compound stream exceeds its allocation limit".into());
        }
        output.extend_from_slice(sector(data, next, width, offset)?);
        next = *fat
            .get(next as usize)
            .ok_or("DOC allocation points outside the FAT")?;
    }
    if let Some(bytes) = expected {
        if bytes > max || output.len() != bytes.div_ceil(width) * width {
            return Err("DOC compound stream length disagrees with the directory".into());
        }
        output.truncate(bytes);
    }
    Ok(output)
}

fn sector(data: &[u8], id: u32, width: usize, offset: usize) -> Result<&[u8], String> {
    let start = (id as usize)
        .checked_mul(width)
        .and_then(|start| start.checked_add(offset))
        .ok_or("invalid DOC sector index")?;
    let end = start.checked_add(width).ok_or("invalid DOC sector range")?;
    data.get(start..end)
        .ok_or_else(|| "DOC allocation points outside its input".into())
}

fn story(word: &[u8], table: &[u8]) -> Result<String, String> {
    let words = u16_at(word, 32)? as usize;
    let longs = 34 + words * 2;
    let count = u16_at(word, longs)? as usize;
    if count < 11 {
        return Err("truncated DOC file information block".into());
    }
    let base = longs + 2;
    let text_units = u32_at(word, base + 3 * 4)? as usize;
    if text_units > TXT_IMPORT_MAX_BYTES {
        return Err("DOC story exceeds 1 MiB".into());
    }
    for index in 4..=10 {
        if u32_at(word, base + index * 4)? != 0 {
            return Err(
                "DOC headers, notes, comments and secondary stories are outside text-only import"
                    .into(),
            );
        }
    }
    let fc_lcb = base + count * 4;
    if u16_at(word, fc_lcb)? <= 33 {
        return Err("missing DOC piece table location".into());
    }
    let offset = u32_at(word, fc_lcb + 2 + 33 * 8)? as usize;
    let length = u32_at(word, fc_lcb + 6 + 33 * 8)? as usize;
    let end = offset
        .checked_add(length)
        .ok_or("invalid DOC piece table range")?;
    let mut clx = table
        .get(offset..end)
        .ok_or("DOC piece table is out of bounds")?;
    while clx.first() == Some(&1) {
        let size = u16_at(clx, 1)? as usize;
        clx = clx
            .get(3 + size..)
            .ok_or("truncated DOC piece formatting entry")?;
    }
    if clx.first() != Some(&2) {
        return Err("missing DOC text piece array".into());
    }
    let size = u32_at(clx, 1)? as usize;
    if size < 4 || !(size - 4).is_multiple_of(12) || size != clx.len() - 5 {
        return Err("invalid DOC text piece array length".into());
    }
    let pieces = (size - 4) / 12;
    if pieces > 8192 {
        return Err("DOC text exceeds 8192 pieces".into());
    }
    let clx = &clx[5..];
    let mut value = String::new();
    let mut previous = 0;
    if u32_at(clx, 0)? != 0 {
        return Err("DOC first text piece must start at character zero".into());
    }
    for number in 0..pieces {
        let end = u32_at(clx, (number + 1) * 4)? as usize;
        if end <= previous || end > text_units {
            return Err("invalid DOC character position in piece table".into());
        }
        let width = end - previous;
        previous = end;
        let pos = u32_at(clx, (pieces + 1) * 4 + number * 8 + 2)?;
        if pos & 0x8000_0000 != 0 {
            return Err("invalid DOC piece compression flag".into());
        }
        let compressed = pos & 0x4000_0000 != 0;
        let offset = (pos & 0x3fff_ffff) as usize;
        let (start, bytes) = if compressed {
            (offset / 2, width)
        } else {
            (offset, width * 2)
        };
        let end = start
            .checked_add(bytes)
            .ok_or("invalid DOC piece byte range")?;
        let piece = word
            .get(start..end)
            .ok_or("DOC piece points outside the WordDocument stream")?;
        if compressed {
            value.extend(piece.iter().copied().map(windows));
        } else {
            value.push_str(&utf16(piece)?);
        }
        if value.len() > TXT_IMPORT_MAX_BYTES {
            return Err("DOC story exceeds the UTF-8 text limit".into());
        }
    }
    if previous != text_units {
        return Err("DOC pieces do not cover the full main story".into());
    }
    Ok(value)
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16, String> {
    data.get(offset..offset + 2)
        .map(|bytes| u16::from_le_bytes(bytes.try_into().expect("two DOC bytes")))
        .ok_or_else(|| "truncated DOC 16-bit field".into())
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, String> {
    data.get(offset..offset + 4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four DOC bytes")))
        .ok_or_else(|| "truncated DOC 32-bit field".into())
}

fn read_words(data: &[u8]) -> Result<Vec<u32>, String> {
    if !data.len().is_multiple_of(4) {
        return Err("misaligned DOC allocation table".into());
    }
    Ok(data
        .chunks_exact(4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four FAT bytes")))
        .collect())
}

fn utf16(data: &[u8]) -> Result<String, String> {
    if !data.len().is_multiple_of(2) {
        return Err("misaligned DOC UTF-16 string".into());
    }
    let units = data
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    String::from_utf16(&units).map_err(|_| "invalid DOC UTF-16 text".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write16(data: &mut [u8], offset: usize, value: u16) {
        data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn write32(data: &mut [u8], offset: usize, value: u32) {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn entry(name: &str, kind: u8, first: u32, size: u32) -> [u8; 128] {
        let mut data = [0; 128];
        let name = name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        for (index, unit) in name.iter().enumerate() {
            write16(&mut data, index * 2, *unit);
        }
        write16(&mut data, 64, (name.len() * 2) as u16);
        data[66] = kind;
        data[67] = 1;
        write32(&mut data, 116, first);
        write32(&mut data, 120, size);
        data
    }

    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 19 * 512];
        data[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        for (offset, value) in [(24, 0x003e), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
            write16(&mut data, offset, value);
        }
        for (offset, value) in [(44, 1), (48, 1), (56, 4096), (60, END), (68, END)] {
            write32(&mut data, offset, value);
        }
        for id in 0..109 {
            write32(&mut data, 76 + id * 4, if id == 0 { 0 } else { u32::MAX });
        }
        for id in 0..128 {
            let next = match id {
                0 => FAT,
                1 | 9 | 17 => END,
                2..=8 | 10..=16 => id as u32 + 1,
                _ => u32::MAX,
            };
            write32(&mut data, 512 + id * 4, next);
        }
        for (index, (name, kind, first, size)) in [
            ("Root Entry", 5, END, 0),
            ("WordDocument", 2, 2, 4096),
            ("0Table", 2, 10, 4096),
        ]
        .into_iter()
        .enumerate()
        {
            let start = 1024 + 128 * index;
            data[start..start + 128].copy_from_slice(&entry(name, kind, first, size));
        }
        let word = &mut data[1536..1536 + 4096];
        let first = b"Moraine log\r";
        let second = "Café — nord.\u{b}Second line.\r"
            .encode_utf16()
            .collect::<Vec<_>>();
        write16(word, 0, 0xa5ec);
        write16(word, 2, 0x00c1);
        write16(word, 10, 4);
        write16(word, 32, 14);
        write16(word, 62, 22);
        write16(word, 152, 93);
        write32(word, 76, (first.len() + second.len()) as u32);
        write32(word, 422, 33);
        word[1024..1024 + first.len()].copy_from_slice(first);
        for (index, unit) in second.iter().enumerate() {
            write16(word, 1056 + index * 2, *unit);
        }
        let table = &mut data[5632..];
        table[0] = 2;
        write32(table, 1, 28);
        write32(table, 9, first.len() as u32);
        write32(table, 13, (first.len() + second.len()) as u32);
        write32(table, 19, 0x4000_0000 | 2048);
        write32(table, 27, 1056);
        data
    }

    #[test]
    fn binary_doc_reads_compressed_and_unicode_pieces_and_rejects_malformed_chains() {
        let data = fixture();
        let docs = read(&data).unwrap();
        assert_eq!(docs.paragraphs.len(), 2);
        assert_eq!(docs.paragraphs[0].text, "Moraine log");
        assert_eq!(docs.paragraphs[1].text, "Café — nord.\u{2028}Second line.");
        let mut encrypted = data.clone();
        write16(&mut encrypted, 1536 + 10, 0x0104);
        assert!(read(&encrypted).unwrap_err().contains("encrypted"));
        let mut cyclic = data.clone();
        write32(&mut cyclic, 512 + 2 * 4, 2);
        assert!(read(&cyclic).unwrap_err().contains("cyclic"));
        let mut invalid = data.clone();
        write32(&mut invalid, 5632 + 27, 0x3fff_ffff);
        assert!(read(&invalid).unwrap_err().contains("outside"));
    }
}
