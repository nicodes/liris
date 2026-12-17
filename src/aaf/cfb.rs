//! Read-only Compound File Binary storage for bounded AAF input.
use std::collections::{BTreeMap, VecDeque};

use super::AAF_MAX_BYTES;
pub(super) mod write;

const MAGIC: &[u8; 8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
const FREE: u32 = u32::MAX;
const END: u32 = 0xffff_fffe;
const FAT: u32 = 0xffff_fffd;
const DIFAT: u32 = 0xffff_fffc;
const MINI: usize = 64;
const CUTOFF: usize = 4096;
const MAX_ENTRIES: usize = 32_768;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Empty,
    Storage,
    Stream,
    Root,
}

struct Directory {
    name: String,
    kind: Kind,
    class: [u8; 16],
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: usize,
    children: BTreeMap<String, usize>,
}

enum Chain {
    Regular(Vec<usize>),
    Mini(Vec<usize>),
}

pub(super) struct File<'a> {
    bytes: &'a [u8],
    sector_size: usize,
    entries: Vec<Directory>,
    mini_stream: Vec<u8>,
    streams: BTreeMap<usize, Chain>,
}

struct Header<'a> {
    bytes: &'a [u8],
    size: usize,
    sectors: usize,
    version: u16,
}

impl<'a> Header<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > AAF_MAX_BYTES {
            return Err("AAF exceeds the supported Compound File byte limit".into());
        }
        if bytes.len() < 512 || !bytes.starts_with(MAGIC) {
            return Err("AAF requires a Compound File Binary header".into());
        }
        let version = short(bytes, 26);
        let size = match (version, short(bytes, 30)) {
            (3, 9) => 512,
            (4, 12) => 4096,
            _ => return Err("AAF supports Compound File v3 or v4 sector sizes".into()),
        };
        if short(bytes, 28) != 0xfffe
            || short(bytes, 32) != 6
            || word(bytes, 56) != CUTOFF as u32
            || bytes.len() < size * 3
            || !bytes.len().is_multiple_of(size)
        {
            return Err("invalid Compound File byte order, mini sector or file length".into());
        }
        Ok(Self {
            bytes,
            size,
            sectors: bytes.len() / size - 1,
            version,
        })
    }

    fn sector(&self, index: usize) -> Result<&'a [u8], String> {
        if index >= self.sectors {
            return Err("Compound File sector address is outside the file".into());
        }
        let start = (index + 1) * self.size;
        Ok(&self.bytes[start..start + self.size])
    }

    fn fat(&self, used: &mut [bool]) -> Result<Vec<u32>, String> {
        let count = word(self.bytes, 44) as usize;
        let difat_count = word(self.bytes, 72) as usize;
        if count == 0 || count > self.sectors || difat_count >= self.sectors {
            return Err("invalid Compound File allocation table size".into());
        }
        let mut fat_ids: Vec<_> = words(&self.bytes[76..512])
            .filter(|id| *id != FREE)
            .collect();
        let mut difat_ids = Vec::with_capacity(difat_count);
        let mut current = word(self.bytes, 68);
        for _ in 0..difat_count {
            let index = claim(used, current)?;
            difat_ids.push(index);
            let data = self.sector(index)?;
            fat_ids.extend(words(&data[..data.len() - 4]).filter(|id| *id != FREE));
            if fat_ids.len() > count {
                return Err("Compound File DIFAT exceeds the declared FAT count".into());
            }
            current = word(data, data.len() - 4);
        }
        if current != END || fat_ids.len() != count {
            return Err("Compound File DIFAT chain does not match its header".into());
        }
        let mut table = Vec::with_capacity(count * self.size / 4);
        for &id in &fat_ids {
            let index = claim(used, id)?;
            table.extend(words(self.sector(index)?));
        }
        if table.len() < self.sectors {
            return Err("Compound File FAT does not cover its physical sectors".into());
        }
        for id in fat_ids {
            if table[id as usize] != FAT {
                return Err("Compound File FAT sector lacks its allocation marker".into());
            }
        }
        for id in difat_ids {
            if table[id] != DIFAT {
                return Err("Compound File DIFAT sector lacks its allocation marker".into());
            }
        }
        table.truncate(self.sectors);
        Ok(table)
    }

    fn read_chain(&self, chain: &[usize], size: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(size);
        for &id in chain {
            let start = (id + 1) * self.size;
            let len = (size - bytes.len()).min(self.size);
            bytes.extend_from_slice(&self.bytes[start..start + len]);
        }
        bytes
    }
}

impl<'a> File<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        let header = Header::parse(bytes)?;
        let mut used = vec![false; header.sectors];
        let fat = header.fat(&mut used)?;
        let directory_count = word(bytes, 40) as usize;
        let expected = match (header.version, directory_count) {
            (3, 0) => None,
            (4, count) if (1..=header.sectors).contains(&count) => Some(count),
            _ => return Err("invalid Compound File directory sector count".into()),
        };
        let directory_chain = chain(word(bytes, 48), &fat, &mut used, expected, "directory")?;
        let dir_size = directory_chain.len() * header.size;
        if dir_size == 0 || dir_size / 128 > MAX_ENTRIES {
            return Err("Compound File directory exceeds its entry limit".into());
        }
        let raw = header.read_chain(&directory_chain, dir_size);
        let mut entries = raw
            .chunks_exact(128)
            .map(|record| directory(record, header.version))
            .collect::<Result<Vec<_>, _>>()?;
        if entries[0].kind != Kind::Root || entries[0].left != FREE || entries[0].right != FREE {
            return Err("Compound File directory is missing its root entry".into());
        }
        link_directory(&mut entries)?;

        let mini_fat_count = word(bytes, 64) as usize;
        let mini_fat_chain = chain(
            word(bytes, 60),
            &fat,
            &mut used,
            Some(mini_fat_count),
            "MiniFAT",
        )?;
        let mini_fat_bytes = header.read_chain(&mini_fat_chain, mini_fat_count * header.size);
        let mini_fat: Vec<_> = words(&mini_fat_bytes).collect();
        let root = &entries[0];
        let root_sectors = root.size.div_ceil(header.size);
        let mini_chain = chain(
            root.start,
            &fat,
            &mut used,
            Some(root_sectors),
            "mini stream",
        )?;
        if !root.size.is_multiple_of(MINI) || root.size / MINI > mini_fat.len() {
            return Err("invalid Compound File mini stream size".into());
        }
        let mini_stream = header.read_chain(&mini_chain, root.size);
        let mut mini_used = vec![false; root.size / MINI];
        let mut streams = BTreeMap::new();
        for (id, entry) in entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.kind == Kind::Stream)
        {
            let layout = if entry.size < CUTOFF {
                Chain::Mini(chain(
                    entry.start,
                    &mini_fat,
                    &mut mini_used,
                    Some(entry.size.div_ceil(MINI)),
                    "short stream",
                )?)
            } else {
                Chain::Regular(chain(
                    entry.start,
                    &fat,
                    &mut used,
                    Some(entry.size.div_ceil(header.size)),
                    "stream",
                )?)
            };
            streams.insert(id, layout);
        }
        Ok(Self {
            bytes,
            sector_size: header.size,
            entries,
            mini_stream,
            streams,
        })
    }

    pub(super) fn child(&self, id: usize, name: &str) -> Result<usize, String> {
        self.entries[id]
            .children
            .get(&name.to_uppercase())
            .copied()
            .ok_or_else(|| format!("AAF object is missing {name:?}"))
    }

    pub(super) fn class(&self, id: usize) -> [u8; 16] {
        self.entries[id].class
    }

    pub(super) fn stream_len(&self, id: usize) -> Result<usize, String> {
        if !self.streams.contains_key(&id) {
            return Err("AAF reference does not name a stream".into());
        }
        Ok(self.entries[id].size)
    }

    pub(super) fn stream(&self, id: usize, limit: usize) -> Result<Vec<u8>, String> {
        let size = self.entries[id].size;
        if size > limit {
            return Err("AAF stream exceeds its byte limit".into());
        }
        let (ids, bytes, unit, lead) = match self.streams.get(&id) {
            Some(Chain::Mini(ids)) => (ids, self.mini_stream.as_slice(), MINI, 0),
            Some(Chain::Regular(ids)) => (ids, self.bytes, self.sector_size, self.sector_size),
            None => return Err("AAF reference does not name a stream".into()),
        };
        let mut out = Vec::with_capacity(size);
        for &sector in ids {
            let first = lead + sector * unit;
            let len = (size - out.len()).min(unit);
            out.extend_from_slice(&bytes[first..first + len]);
        }
        Ok(out)
    }
}

fn directory(entry: &[u8], version: u16) -> Result<Directory, String> {
    let kind = match entry[66] {
        0 => Kind::Empty,
        1 => Kind::Storage,
        2 => Kind::Stream,
        5 => Kind::Root,
        _ => return Err("unsupported Compound File directory entry type".into()),
    };
    let name = if kind == Kind::Empty {
        String::new()
    } else {
        let len = usize::from(short(entry, 64));
        if !(4..=64).contains(&len) || !len.is_multiple_of(2) {
            return Err("invalid Compound File directory name length".into());
        }
        utf16(&entry[..len])?
    };
    let raw_size = u64::from_le_bytes(entry[120..128].try_into().expect("directory size"));
    let size = if kind == Kind::Empty || kind == Kind::Storage {
        // Only streams and the root mini stream have an allocation.
        0
    } else if raw_size > AAF_MAX_BYTES as u64 || version == 3 && raw_size >> 32 != 0 {
        return Err("Compound File stream size exceeds the file budget".into());
    } else {
        raw_size as usize
    };
    Ok(Directory {
        name,
        kind,
        class: entry[80..96].try_into().expect("directory class"),
        left: word(entry, 68),
        right: word(entry, 72),
        child: word(entry, 76),
        start: word(entry, 116),
        size,
        children: BTreeMap::new(),
    })
}

fn link_directory(entries: &mut [Directory]) -> Result<(), String> {
    let mut seen = vec![false; entries.len()];
    seen[0] = true;
    let mut queue = VecDeque::from([(0, 0)]);
    while let Some((owner, depth)) = queue.pop_front() {
        if depth > MAX_DEPTH {
            return Err("Compound File directory nesting exceeds its limit".into());
        }
        let mut pending = vec![entries[owner].child];
        while let Some(child) = pending.pop() {
            if child == FREE {
                continue;
            }
            let index = claim(&mut seen, child)?;
            let item = &entries[index];
            if !matches!(item.kind, Kind::Stream | Kind::Storage)
                || item.kind == Kind::Stream && item.child != FREE
            {
                return Err("invalid Compound File directory child".into());
            }
            pending.extend([item.left, item.right]);
            let key = item.name.to_uppercase();
            if item.kind == Kind::Storage {
                queue.push_back((index, depth + 1));
            }
            if entries[owner].children.insert(key, index).is_some() {
                return Err("duplicate Compound File sibling name".into());
            }
        }
    }
    if entries
        .iter()
        .zip(seen)
        .any(|(entry, seen)| !seen && entry.kind != Kind::Empty)
    {
        return Err("unreachable Compound File directory entry".into());
    }
    Ok(())
}

fn chain(
    first: u32,
    table: &[u32],
    used: &mut [bool],
    expected: Option<usize>,
    kind: &str,
) -> Result<Vec<usize>, String> {
    if expected.is_some_and(|count| count > used.len()) {
        return Err(format!(
            "Compound File {kind} chain exceeds its allocation table"
        ));
    }
    let mut result = Vec::with_capacity(expected.unwrap_or(0));
    let mut current = first;
    while current != END {
        if expected.is_some_and(|count| result.len() == count) {
            return Err(format!("Compound File {kind} chain is too long"));
        }
        let index = claim(used, current)?;
        current = *table
            .get(index)
            .ok_or("missing Compound File allocation entry")?;
        result.push(index);
    }
    if expected.is_some_and(|count| count != result.len()) {
        return Err(format!("Compound File {kind} chain is truncated"));
    }
    Ok(result)
}

fn claim(used: &mut [bool], id: u32) -> Result<usize, String> {
    let index = id as usize;
    let entry = used
        .get_mut(index)
        .ok_or("invalid Compound File allocation reference")?;
    if std::mem::replace(entry, true) {
        return Err("cyclic or aliased Compound File allocation".into());
    }
    Ok(index)
}

pub(super) fn utf16(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) || !bytes.ends_with(&[0, 0]) {
        return Err("invalid AAF UTF-16LE string".into());
    }
    let units = bytes[..bytes.len() - 2]
        .chunks_exact(2)
        .map(|pair| short(pair, 0))
        .collect::<Vec<_>>();
    if units.contains(&0) {
        return Err("AAF string contains an embedded terminator".into());
    }
    String::from_utf16(&units).map_err(|_| "invalid AAF UTF-16LE code points".into())
}

fn short(bytes: &[u8], start: usize) -> u16 {
    u16::from_le_bytes(bytes[start..start + 2].try_into().expect("bounded word"))
}

pub(super) fn word(bytes: &[u8], start: usize) -> u32 {
    u32::from_le_bytes(bytes[start..start + 4].try_into().expect("bounded word"))
}

fn words(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.chunks_exact(4).map(|bytes| word(bytes, 0))
}
