//! Compound File v4 storage for a bounded AAF object graph.
use std::cmp::Ordering;

use super::{AAF_MAX_BYTES, CUTOFF, END, FAT, FREE, MAGIC, MAX_ENTRIES, MINI};

const SECTOR: usize = 4096;
const FAT_WORDS: usize = SECTOR / 4;
const ROOT_CLASS: [u8; 16] = [
    0xa5, 0x98, 0xb3, 0xb3, 0x90, 0x1c, 0xd4, 0x11, 0x80, 0x53, 8, 0, 0x36, 0x21, 8, 4,
];

struct Entry {
    name: String,
    kind: u8,
    class: [u8; 16],
    children: Vec<usize>,
    links: [u32; 3],
    red: bool,
    data: Vec<u8>,
    allocated: u32,
    size: usize,
}

impl Entry {
    fn new(name: &str, kind: u8, class: [u8; 16], data: Vec<u8>) -> Self {
        let size = data.len();
        Self {
            name: name.into(),
            kind,
            class,
            children: Vec::new(),
            links: [FREE; 3],
            red: false,
            data,
            allocated: END,
            size,
        }
    }

    fn record(&self) -> [u8; 128] {
        let mut record = [0; 128];
        for (index, unit) in self.name.encode_utf16().enumerate() {
            record[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        record[64..66]
            .copy_from_slice(&((self.name.encode_utf16().count() + 1) as u16 * 2).to_le_bytes());
        record[66] = self.kind;
        record[67] = u8::from(!self.red);
        for (index, link) in self.links.iter().enumerate() {
            word(&mut record, 68 + index * 4, *link);
        }
        record[80..96].copy_from_slice(&self.class);
        word(&mut record, 116, self.allocated);
        record[120..128].copy_from_slice(&(self.size as u64).to_le_bytes());
        record
    }
}

pub(in crate::aaf) struct Builder {
    entries: Vec<Entry>,
    stream_bytes: usize,
}

impl Builder {
    pub(in crate::aaf) fn new() -> Self {
        Self {
            entries: vec![Entry::new("Root Entry", 5, ROOT_CLASS, Vec::new())],
            stream_bytes: 0,
        }
    }

    pub(in crate::aaf) fn storage(
        &mut self,
        parent: usize,
        name: &str,
        class: [u8; 16],
    ) -> Result<usize, String> {
        self.add(parent, Entry::new(name, 1, class, Vec::new()))
    }

    pub(in crate::aaf) fn stream(
        &mut self,
        parent: usize,
        name: &str,
        data: Vec<u8>,
    ) -> Result<(), String> {
        if data.len() > AAF_MAX_BYTES - self.stream_bytes {
            return Err("AAF exceeds its embedded data budget".into());
        }
        self.stream_bytes += data.len();
        self.add(parent, Entry::new(name, 2, [0; 16], data))
            .map(|_| ())
    }

    fn add(&mut self, parent: usize, entry: Entry) -> Result<usize, String> {
        if entry.name.is_empty()
            || entry.name.len() > 31
            || !entry.name.is_ascii()
            || entry
                .name
                .bytes()
                .any(|byte| byte < 0x20 || matches!(byte, b'/' | b'\\' | b':' | b'!'))
            || self.entries.len() >= MAX_ENTRIES
        {
            return Err("invalid AAF storage name or exceeded directory entry limit".into());
        }
        let index = self.entries.len();
        self.entries[parent].children.push(index);
        self.entries.push(entry);
        Ok(index)
    }

    fn links(&mut self) -> Result<(), String> {
        for parent in 0..self.entries.len() {
            let mut children = std::mem::take(&mut self.entries[parent].children);
            if children.is_empty() {
                continue;
            }
            children.sort_unstable_by(|&left, &right| {
                cmp_names(&self.entries[left].name, &self.entries[right].name)
            });
            if children.windows(2).any(|pair| {
                cmp_names(&self.entries[pair[0]].name, &self.entries[pair[1]].name)
                    == Ordering::Equal
            }) {
                return Err("duplicate AAF entry name in storage".into());
            }
            self.entries[parent].links[2] =
                tree(&mut self.entries, &children, 0, children.len().ilog2());
        }
        Ok(())
    }

    pub(in crate::aaf) fn finish(mut self) -> Result<Vec<u8>, String> {
        self.links()?;
        let mut mini = Allocation::new(MINI);
        let mut main = Allocation::new(SECTOR);
        for entry in self.entries.iter_mut().filter(|entry| entry.kind == 2) {
            let allocation = if entry.data.len() < CUTOFF {
                &mut mini
            } else {
                &mut main
            };
            entry.allocated = allocation.add(&entry.data)?;
            entry.data = Vec::new();
        }
        self.entries[0].allocated = main.add(&mini.bytes)?;
        self.entries[0].size = mini.bytes.len();
        let mini_sectors = mini.fat.len().div_ceil(FAT_WORDS);
        let mini_first = main.add(&table(mini.fat, mini_sectors))?;
        let directory = self
            .entries
            .iter()
            .flat_map(Entry::record)
            .collect::<Vec<_>>();
        let directory_first = main.add(&directory)?;
        let mut fat_sectors = main.fat.len().div_ceil(FAT_WORDS);
        while (main.fat.len() + fat_sectors).div_ceil(FAT_WORDS) > fat_sectors {
            fat_sectors += 1;
        }
        let fat_first = main.fat.len();
        let whole_sectors = 1 + fat_first + fat_sectors;
        if fat_sectors > 109 || whole_sectors * SECTOR > AAF_MAX_BYTES {
            return Err(format!("encoded AAF exceeds {AAF_MAX_BYTES} bytes"));
        }
        main.fat.resize(fat_first + fat_sectors, FAT);
        let mut header = vec![0; SECTOR];
        header[..8].copy_from_slice(MAGIC);
        header[24..34].copy_from_slice(&[62, 0, 4, 0, 0xfe, 0xff, 12, 0, 6, 0]);
        word(&mut header, 40, directory.len().div_ceil(SECTOR) as u32);
        word(&mut header, 44, fat_sectors as u32);
        word(&mut header, 48, directory_first);
        word(&mut header, 56, CUTOFF as u32);
        word(&mut header, 60, mini_first);
        word(&mut header, 64, mini_sectors as u32);
        word(&mut header, 68, END);
        header[76..512].fill(0xff);
        for n in 0..fat_sectors {
            word(&mut header, 76 + 4 * n, (fat_first + n) as u32);
        }
        header.extend(main.bytes);
        header.extend(table(main.fat, fat_sectors));
        Ok(header)
    }
}

fn cmp_names(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| {
        a.bytes()
            .map(|byte| byte.to_ascii_uppercase())
            .cmp(b.bytes().map(|byte| byte.to_ascii_uppercase()))
    })
}

// Median splits keep leaf depths within one level. Coloring the deepest
// non-root nodes red gives every path the same number of black entries.
fn tree(entries: &mut [Entry], sorted: &[usize], depth: u32, last_depth: u32) -> u32 {
    let Some((&node, right)) = sorted[sorted.len() / 2..].split_first() else {
        return FREE;
    };
    let left = tree(entries, &sorted[..sorted.len() / 2], depth + 1, last_depth);
    let right = tree(entries, right, depth + 1, last_depth);
    entries[node].links[..2].copy_from_slice(&[left, right]);
    entries[node].red = depth != 0 && depth == last_depth;
    node as u32
}

struct Allocation {
    bytes: Vec<u8>,
    fat: Vec<u32>,
    unit: usize,
}

impl Allocation {
    fn new(unit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            fat: Vec::new(),
            unit,
        }
    }

    fn add(&mut self, bytes: &[u8]) -> Result<u32, String> {
        if bytes.is_empty() {
            return Ok(END);
        }
        let first = self.fat.len();
        let end = first + bytes.len().div_ceil(self.unit);
        if end * self.unit > AAF_MAX_BYTES {
            return Err("AAF allocation exceeds the file budget".into());
        }
        self.bytes.extend_from_slice(bytes);
        self.bytes.resize(end * self.unit, 0);
        self.fat.extend((first + 1..end).map(|index| index as u32));
        self.fat.push(END);
        Ok(first as u32)
    }
}

fn table(mut fat: Vec<u32>, count: usize) -> Vec<u8> {
    fat.resize(count * FAT_WORDS, FREE);
    fat.into_iter().flat_map(u32::to_le_bytes).collect()
}

fn word(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
