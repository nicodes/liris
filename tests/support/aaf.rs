//! Original small AAF fixture with two editable audio tracks and full source handles.
const FREE: u32 = 0xffff_ffff;
const END: u32 = 0xffff_fffe;
const FAT: u32 = 0xffff_fffd;
const SOUND: [u8; 21] = [
    0, 0, 1, 0x1b, 16, 2, 2, 3, 1, 0, 2, 0, 0, 6, 14, 43, 52, 4, 1, 1, 1,
];

#[derive(Default)]
pub struct Case {
    pub nested_second: bool,
    pub valid_nest: bool,
    pub embedded_first: bool,
    pub stereo_24: bool,
    pub extreme_duration: bool,
    pub duplicate_mob: bool,
}

pub fn mono_wav() -> Vec<u8> {
    let pcm = pcm();
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + pcm.len() as u32).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(48_000_u32.to_le_bytes());
    bytes.extend(96_000_u32.to_le_bytes());
    bytes.extend([2, 0, 16, 0]);
    bytes.extend(b"data");
    bytes.extend((pcm.len() as u32).to_le_bytes());
    bytes.extend(pcm);
    bytes
}

fn pcm() -> Vec<u8> {
    (0..4800)
        .flat_map(|index| ((index % 1300) as i16 - 650).to_le_bytes())
        .collect()
}

pub fn stereo_pcm_24() -> Vec<u8> {
    (0_i32..4800)
        .flat_map(|index| {
            let left = (-8_388_608 + index * 2191).to_le_bytes();
            let right = (8_388_607 - index * 3137).to_le_bytes();
            [left[0], left[1], left[2], right[0], right[1], right[2]]
        })
        .collect()
}

pub fn file(case: Case) -> Vec<u8> {
    let mut aaf = Builder::new();
    let head = aaf.storage(0, "Header", 0x2f);
    let content = aaf.storage(head, "Contents", 0x18);
    aaf.properties(0, &[(2, 0x22, text("Header"))]);
    aaf.properties(
        head,
        &[
            (0x3b01, 0x82, b"II".to_vec()),
            (0x3b03, 0x22, text("Contents")),
        ],
    );
    let comp = aaf.storage(content, "Mobs{0}", 0x35);
    let source_a = aaf.storage(content, "Mobs{a}", 0x37);
    let source_b = aaf.storage(content, "Mobs{b}", 0x37);
    let master = aaf.storage(content, "Mobs{1}", 0x36);
    aaf.properties(
        content,
        &[
            (0x1901, 0x3a, text("Mobs")),
            (
                if case.embedded_first { 0x1902 } else { 0x1912 },
                0x3a,
                text("Essence"),
            ),
        ],
    );
    let mut mobs = vec![
        (0, uid(1)),
        (1, uid(2)),
        (10, uid(3)),
        (11, uid(if case.duplicate_mob { 3 } else { 4 })),
    ];
    if case.valid_nest {
        let nest = aaf.storage(content, "Mobs{2}", 0x35);
        mobs.push((2, uid(5)));
        aaf.mob(nest, 5, "Original child", None, &[0]);
        let slot = aaf.slot(nest, 0, 1, "Nested sound", 48_000);
        let sequence = aaf.storage(slot, "Segment", 0x0f);
        aaf.properties(
            sequence,
            &[
                (0x0201, 2, SOUND.to_vec()),
                data(0x0202, 1200i64.to_le_bytes()),
                (0x1001, 0x32, text("Cuts")),
            ],
        );
        let filler = aaf.storage(sequence, "Cuts{0}", 0x09);
        aaf.properties(
            filler,
            &[
                (0x0201, 2, SOUND.to_vec()),
                data(0x0202, 300i64.to_le_bytes()),
            ],
        );
        let child = aaf.storage(sequence, "Cuts{1}", 0x11);
        aaf.source_clip(child, 900, 4, 1, 700);
        aaf.vector_index(sequence, "Cuts", &[0, 1]);
    }
    aaf.set_index(content, "Mobs", 0x4401, &mobs);
    aaf.mob(comp, 1, "Original two-track cut", None, &[0, 4]);
    aaf.mob(master, 2, "Master", None, &[0]);
    aaf.mob(
        source_a,
        3,
        "Shared display name.wav",
        Some("Descriptor"),
        &[0],
    );
    aaf.mob(
        source_b,
        4,
        "Shared display name.wav",
        Some("Descriptor"),
        &[0],
    );

    let slot = aaf.slot(master, 0, 1, "Master", 48_000);
    let segment = aaf.storage(slot, "Segment", 0x11);
    aaf.source_clip(segment, 4800, 3, 1, 0);
    for object in [source_a, source_b] {
        let (label, channels, depth, stride) = if case.stereo_24 {
            ("Stereo", 2_u32, 24_u32, 6_u16)
        } else {
            ("Mono", 1_u32, 16_u32, 2_u16)
        };
        let slot = aaf.slot(object, 0, 1, label, 48_000);
        let segment = aaf.storage(slot, "Segment", 0x11);
        aaf.source_clip(segment, 4800, 0, 0, 0);
        let descriptor = aaf.storage(object, "Descriptor", 0x48);
        aaf.properties(
            descriptor,
            &[
                data(0x3001, rate(48_000)),
                data(0x3002, 4800_i64.to_le_bytes()),
                data(0x3d03, rate(48_000)),
                data(0x3d07, channels.to_le_bytes()),
                data(0x3d01, depth.to_le_bytes()),
                data(0x3d0a, stride.to_le_bytes()),
                (0x2f01, 0x32, text("Locators")),
            ],
        );
        let locator = aaf.storage(descriptor, "Locators{0}", 0x32);
        aaf.properties(
            locator,
            &[data(0x4001, text("https://unrequested.invalid/source.wav"))],
        );
        aaf.vector_index(descriptor, "Locators", &[0]);
    }

    for (key, id, name, target, offset) in [
        (0, 7, "Rain", 2, 1250),
        (
            4,
            8,
            "Bridge",
            if case.nested_second {
                1
            } else if case.valid_nest {
                5
            } else {
                4
            },
            240,
        ),
    ] {
        let slot = aaf.slot(comp, key, id, name, 48_000);
        let sequence = aaf.storage(slot, "Segment", 0x0f);
        let duration = if case.extreme_duration {
            i64::MAX
        } else {
            1080
        };
        aaf.properties(
            sequence,
            &[
                (0x0201, 2, SOUND.to_vec()),
                data(0x0202, duration.to_le_bytes()),
                (0x1001, 0x32, text("Cuts")),
            ],
        );
        let filler = aaf.storage(sequence, "Cuts{2}", 0x09);
        aaf.properties(
            filler,
            &[
                (0x0201, 2, SOUND.to_vec()),
                data(0x0202, 240_i64.to_le_bytes()),
            ],
        );
        let clip = aaf.storage(sequence, "Cuts{3}", 0x11);
        aaf.source_clip(clip, 840, target, 1, offset);
        aaf.vector_index(sequence, "Cuts", &[2, 3]);
    }

    if case.embedded_first {
        let essence = aaf.storage(content, "Essence{0}", 0x23);
        let mut reference = vec![0x4c];
        reference.extend(text("PCM"));
        aaf.properties(essence, &[data(0x2701, uid(3)), (0x2702, 0x42, reference)]);
        let pcm = if case.stereo_24 {
            stereo_pcm_24()
        } else {
            pcm()
        };
        aaf.stream(essence, "PCM", pcm);
        aaf.set_index(content, "Essence", 0x2701, &[(0, uid(3))]);
    }
    aaf.finish()
}

fn data(id: u16, value: impl Into<Vec<u8>>) -> (u16, u16, Vec<u8>) {
    (id, 0x82, value.into())
}

fn rate(value: u32) -> [u8; 8] {
    let mut bytes = [0; 8];
    bytes[..4].copy_from_slice(&value.to_le_bytes());
    bytes[4] = 1;
    bytes
}

fn uid(number: u8) -> [u8; 32] {
    if number == 0 {
        return [0; 32];
    }
    let mut uid = [0; 32];
    uid[..16].copy_from_slice(&[6, 10, 43, 52, 1, 1, 1, 5, 1, 1, 15, 32, 19, 0, 0, 0]);
    uid[31] = number;
    uid
}

fn text(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

struct Entry {
    name: String,
    kind: u8,
    class: u8,
    right: u32,
    child: u32,
    bytes: Vec<u8>,
    start: u32,
    size: usize,
}

impl Entry {
    fn new(name: &str, kind: u8, class: u8, bytes: Vec<u8>) -> Self {
        let size = bytes.len();
        Self {
            name: name.into(),
            kind,
            class,
            right: FREE,
            child: FREE,
            bytes,
            start: END,
            size,
        }
    }

    fn record(&self) -> [u8; 128] {
        let mut bytes = [0; 128];
        let name = text(&self.name);
        bytes[..name.len()].copy_from_slice(&name);
        bytes[64..66].copy_from_slice(&(name.len() as u16).to_le_bytes());
        bytes[66..68].copy_from_slice(&[self.kind, 1]);
        write(&mut bytes, 68, FREE);
        write(&mut bytes, 72, self.right);
        write(&mut bytes, 76, self.child);
        if self.class != 0 {
            bytes[80..96]
                .copy_from_slice(&[1, 1, 1, 13, 1, 1, 0, self.class, 6, 14, 43, 52, 2, 6, 1, 1]);
        }
        write(&mut bytes, 116, self.start);
        write(&mut bytes, 120, self.size as u32);
        bytes
    }
}

struct Builder {
    entries: Vec<Entry>,
}

impl Builder {
    fn new() -> Self {
        Self {
            entries: vec![Entry::new("Root Entry", 5, 0, vec![])],
        }
    }

    fn add(&mut self, owner: usize, mut entry: Entry) -> usize {
        let index = self.entries.len();
        entry.right = self.entries[owner].child;
        self.entries[owner].child = index as u32;
        self.entries.push(entry);
        index
    }

    fn storage(&mut self, owner: usize, name: &str, class: u8) -> usize {
        self.add(owner, Entry::new(name, 1, class, vec![]))
    }

    fn stream(&mut self, owner: usize, name: &str, bytes: Vec<u8>) {
        self.add(owner, Entry::new(name, 2, 0, bytes));
    }

    fn properties(&mut self, owner: usize, properties: &[(u16, u16, Vec<u8>)]) {
        let mut bytes = vec![0x4c, 0x20];
        bytes.extend((properties.len() as u16).to_le_bytes());
        for (id, form, value) in properties {
            bytes.extend(id.to_le_bytes());
            bytes.extend(form.to_le_bytes());
            bytes.extend((value.len() as u16).to_le_bytes());
        }
        for (_, _, value) in properties {
            bytes.extend(value);
        }
        self.stream(owner, "properties", bytes);
    }

    fn mob(&mut self, owner: usize, id: u8, name: &str, descriptor: Option<&str>, slots: &[u32]) {
        let mut props = vec![
            data(0x4401, uid(id)),
            data(0x4402, text(name)),
            (0x4403, 0x32, text("Slots")),
        ];
        if let Some(descriptor) = descriptor {
            props.push((0x4701, 0x22, text(descriptor)));
        }
        self.properties(owner, &props);
        self.vector_index(owner, "Slots", slots);
    }

    fn slot(&mut self, owner: usize, key: u32, id: u32, name: &str, fps: u32) -> usize {
        let slot = self.storage(owner, &format!("Slots{{{key:x}}}"), 0x3b);
        self.properties(
            slot,
            &[
                data(0x4801, id.to_le_bytes()),
                data(0x4802, text(name)),
                (0x4803, 0x22, text("Segment")),
                data(0x4b01, rate(fps)),
                data(0x4b02, 0_i64.to_le_bytes()),
            ],
        );
        slot
    }

    fn source_clip(&mut self, owner: usize, length: i64, id: u8, slot: u32, offset: i64) {
        self.properties(
            owner,
            &[
                (0x0201, 2, SOUND.to_vec()),
                data(0x0202, length.to_le_bytes()),
                data(0x1101, uid(id)),
                data(0x1102, slot.to_le_bytes()),
                data(0x1201, offset.to_le_bytes()),
            ],
        );
    }

    fn vector_index(&mut self, owner: usize, name: &str, keys: &[u32]) {
        let mut index = index_header(keys.len());
        index.extend(keys.iter().flat_map(|id| id.to_le_bytes()));
        self.stream(owner, &format!("{name} index"), index);
    }

    fn set_index(&mut self, owner: usize, name: &str, property: u16, keys: &[(u32, [u8; 32])]) {
        let mut index = index_header(keys.len());
        index.extend(property.to_le_bytes());
        index.push(32);
        for (key, id) in keys {
            index.extend(key.to_le_bytes());
            index.extend(1_u32.to_le_bytes());
            index.extend(id);
        }
        self.stream(owner, &format!("{name} index"), index);
    }

    fn finish(mut self) -> Vec<u8> {
        let mut mini = Vec::new();
        let mut mini_fat = Vec::new();
        let mut regular = Vec::new();
        let mut fat = Vec::new();
        for entry in self.entries.iter_mut().filter(|entry| entry.kind == 2) {
            let data = &entry.bytes;
            entry.start = if data.len() < 4096 {
                allocate(&mut mini, &mut mini_fat, data, 64)
            } else {
                allocate(&mut regular, &mut fat, data, 512)
            };
        }
        self.entries[0].size = mini.len();
        self.entries[0].start = allocate(&mut regular, &mut fat, &mini, 512);
        let mini_sectors = mini_fat.len().div_ceil(128);
        mini_fat.resize(128 * mini_sectors, FREE);
        let mini_table = mini_fat
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let first_mini = allocate(&mut regular, &mut fat, &mini_table, 512);
        let records = self
            .entries
            .iter()
            .flat_map(Entry::record)
            .collect::<Vec<_>>();
        let first_dir = allocate(&mut regular, &mut fat, &records, 512);
        let fat_index = fat.len() as u32;
        fat.push(FAT);
        assert!(fat.len() <= 128);
        fat.resize(128, FREE);
        regular.extend(fat.into_iter().flat_map(u32::to_le_bytes));
        let mut header = vec![0; 512];
        header[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
        header[24..34].copy_from_slice(&[62, 0, 3, 0, 0xfe, 0xff, 9, 0, 6, 0]);
        write(&mut header, 44, 1);
        write(&mut header, 48, first_dir);
        write(&mut header, 56, 4096);
        write(&mut header, 60, first_mini);
        write(&mut header, 64, mini_sectors as u32);
        write(&mut header, 68, END);
        header[76..].fill(0xff);
        write(&mut header, 76, fat_index);
        header.extend(regular);
        header
    }
}

fn index_header(count: usize) -> Vec<u8> {
    [count as u32, count as u32, FREE]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
}

fn allocate(out: &mut Vec<u8>, table: &mut Vec<u32>, bytes: &[u8], sector: usize) -> u32 {
    if bytes.is_empty() {
        return END;
    }
    let first = table.len() as u32;
    let count = bytes.len().div_ceil(sector);
    out.extend(bytes);
    out.resize(out.len().next_multiple_of(sector), 0);
    for id in first..first + count as u32 - 1 {
        table.push(id + 1);
    }
    table.push(END);
    first
}

fn write(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
