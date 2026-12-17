//! Writes AAF dictionary, timeline and file-source objects into structured storage.
use sha2::{Digest, Sha256};

use super::{cfb::write::Builder, props::MobId, time::Rate, *};

const DATA: u16 = 0x82;
const STRONG: u16 = 0x22;
const VECTOR: u16 = 0x32;
const SET: u16 = 0x3a;
const WEAK: u16 = 2;
const STREAM: u16 = 0x42;

const EXTERNAL: [u8; 16] = [
    0x72, 0xb5, 0x13, 0x43, 0xba, 0xd8, 0xd2, 0x11, 0x80, 0x9b, 0, 0x60, 8, 0x14, 0x3e, 0x6f,
];
const EMBEDDED: [u8; 16] = [
    0x71, 0xb5, 0x13, 0x43, 0xba, 0xd8, 0xd2, 0x11, 0x80, 0x9b, 0, 0x60, 8, 0x14, 0x3e, 0x6f,
];
const DATE: [u8; 8] = [0xea, 7, 1, 1, 0, 0, 0, 0];
const WRITER: [u8; 16] = *b"Liris-Aaf-Writer";
const USAGE_TOP: [u8; 16] = [2, 1, 1, 13, 1, 1, 0, 7, 6, 14, 43, 52, 4, 1, 1, 1];

pub(super) struct Media<'a> {
    pub name: String,
    pub kind: MediaType<'a>,
    pub rate: Rate,
    pub length: u32,
    pub identity: String,
}

pub(super) enum MediaType<'a> {
    Picture {
        width: u32,
        height: u32,
        locator: String,
    },
    Sound {
        channels: u16,
        bits: u16,
        pcm: &'a [u8],
        locator: Option<String>,
    },
}

impl MediaType<'_> {
    fn definition(&self) -> [u8; 16] {
        match self {
            Self::Picture { .. } => PICTURE_ID,
            Self::Sound { .. } => SOUND_ID,
        }
    }
}

pub(super) struct Edit {
    pub source: usize,
    pub start: u32,
    pub duration: u32,
    pub source_start: u32,
}

pub(super) struct Lane {
    pub name: String,
    pub length: u32,
    pub rate: Rate,
    pub kind: AafTrackKind,
    pub cuts: Vec<Edit>,
}

pub(super) fn file(
    name: &str,
    rate: Rate,
    frames: u32,
    lanes: &[Lane],
    media: &[Media<'_>],
) -> Result<Vec<u8>, String> {
    let mut identity = Sha256::new();
    identity.update(name.as_bytes());
    identity.update(rate_data(rate));
    identity.update(frames.to_le_bytes());
    for medium in media {
        identity.update(medium.identity.as_bytes());
        identity.update(medium.name.as_bytes());
        identity.update(rate_data(medium.rate));
        identity.update(medium.length.to_le_bytes());
    }
    for lane in lanes {
        identity.update(lane.name.as_bytes());
        for edit in &lane.cuts {
            for value in [
                edit.source as u32,
                edit.start,
                edit.duration,
                edit.source_start,
            ] {
                identity.update(value.to_le_bytes());
            }
        }
    }
    let seed: [u8; 32] = identity.finalize().into();
    let mut author = Author(Builder::new());
    let content = author.root(seed)?;
    let composition = author.object(content, "Mobs{0}", COMPOSITION)?;
    let mut mobs = vec![mob_id(&seed, 0)];
    let mut essence = Vec::new();
    author.mob(
        composition,
        mobs[0],
        name,
        lanes.len() + 1,
        Some(p(0x4408, USAGE_TOP)),
    )?;
    let timecode = author.slot(composition, 0, "Timecode", rate, None, TIMECODE)?;
    author.props(
        timecode,
        [
            weak_ref(0x0201, 0, TIMECODE_ID),
            int(0x0202, frames),
            int(0x1501, 0),
            p(0x1502, (rate.as_float().round() as u16).to_le_bytes()),
            p(0x1503, [0]),
        ],
    )?;
    for (index, lane) in lanes.iter().enumerate() {
        let slot = author.slot(
            composition,
            index + 1,
            &lane.name,
            lane.rate,
            Some(index as u32 + 1),
            SEQUENCE,
        )?;
        let definition = match lane.kind {
            AafTrackKind::Picture => PICTURE_ID,
            AafTrackKind::Audio => SOUND_ID,
            AafTrackKind::Other => return Err("unsupported AAF lane kind".into()),
        };
        let mut cursor = 0;
        let mut parts = 0;
        for edit in &lane.cuts {
            if edit.start < cursor || edit.duration == 0 || edit.start + edit.duration > lane.length
            {
                return Err("AAF lane contains an overlapping or out-of-range cut".into());
            }
            if edit.start > cursor {
                author.filler(slot, parts, edit.start - cursor, definition)?;
                parts += 1;
            }
            let part = author.object(slot, &format!("Parts{{{parts:x}}}"), SOURCE_CLIP)?;
            author.cut(
                part,
                definition,
                edit.duration,
                mob_id(&seed, 1 + 2 * edit.source as u32),
                edit.source_start,
            )?;
            parts += 1;
            cursor = edit.start + edit.duration;
        }
        if cursor < lane.length || parts == 0 {
            author.filler(slot, parts, lane.length - cursor, definition)?;
            parts += 1;
        }
        author.props(
            slot,
            [
                weak_ref(0x0201, 0, definition),
                int(0x0202, lane.length),
                ref_name(0x1001, VECTOR, "Parts"),
            ],
        )?;
        author.vector(slot, "Parts", parts)?;
    }
    for (i, medium) in media.iter().enumerate() {
        let key = 1 + 2 * i;
        let master_id = mob_id(&seed, key as u32);
        let source_id = mob_id(&seed, key as u32 + 1);
        mobs.extend([master_id, source_id]);
        let master = author.object(content, &format!("Mobs{{{key:x}}}"), MASTER)?;
        author.mob(master, master_id, &medium.name, 1, None)?;
        let master_slot =
            author.slot(master, 0, &medium.name, medium.rate, Some(1), SOURCE_CLIP)?;
        author.cut(
            master_slot,
            medium.kind.definition(),
            medium.length,
            source_id,
            0,
        )?;
        let source = author.object(content, &format!("Mobs{{{:x}}}", key + 1), SOURCE)?;
        author.mob(
            source,
            source_id,
            &medium.name,
            1,
            Some(ref_name(0x4701, STRONG, "Descriptor")),
        )?;
        let source_slot =
            author.slot(source, 0, &medium.name, medium.rate, Some(1), SOURCE_CLIP)?;
        author.cut(
            source_slot,
            medium.kind.definition(),
            medium.length,
            [0; 32],
            0,
        )?;
        if author.descriptor(source, medium)? {
            author.essence(content, essence.len(), source_id, medium)?;
            essence.push(source_id);
        }
    }
    let mut properties = vec![ref_name(0x1901, SET, "Mobs")];
    author.set(content, "Mobs", 0x4401, &mobs)?;
    if !essence.is_empty() {
        properties.push(ref_name(0x1902, SET, "EssenceData"));
        author.set(content, "EssenceData", 0x2701, &essence)?;
    }
    author.props(content, properties)?;
    author.0.finish()
}

struct Author(Builder);
type Property = (u16, u16, Vec<u8>);

impl Author {
    fn object(&mut self, owner: usize, name: &str, class: u8) -> Result<usize, String> {
        self.0.storage(
            owner,
            name,
            [1, 1, 1, 13, 1, 1, 0, class, 6, 14, 43, 52, 2, 6, 1, 1],
        )
    }

    fn root(&mut self, seed: [u8; 32]) -> Result<usize, String> {
        let header = self.object(0, "Header", HEADER)?;
        let meta = self.0.storage(
            0,
            "MetaDictionary",
            [1, 1, 1, 13, 0x25, 2, 0, 0, 6, 14, 43, 52, 2, 6, 1, 1],
        )?;
        self.props(
            0,
            [
                ref_name(1, STRONG, "MetaDictionary"),
                ref_name(2, STRONG, "Header"),
            ],
        )?;
        self.props(
            meta,
            [
                ref_name(3, SET, "ClassDefinitions"),
                ref_name(4, SET, "TypeDefinitions"),
            ],
        )?;
        self.set::<16>(meta, "ClassDefinitions", 5, &[])?;
        self.set::<16>(meta, "TypeDefinitions", 5, &[])?;
        let first_path = [2u16, 0x3b04, 0x2605, 0];
        let second_path = [2u16, 0x3b04, 0x2608, 0];
        let mut paths = vec![0x4c, 2, 0, 8, 0, 0, 0];
        paths.extend(
            first_path
                .into_iter()
                .chain(second_path)
                .flat_map(u16::to_le_bytes),
        );
        self.0.stream(0, "referenced properties", paths)?;
        let content = self.object(header, "Content", CONTENT)?;
        let dictionary = self.object(header, "Dictionary", 0x22)?;
        let info = self.object(header, "Identifications{0}", 0x30)?;
        self.props(
            header,
            [
                p(0x3b01, *b"II"),
                p(0x3b02, DATE),
                p(0x3b05, [1, 1]),
                number(0x3b07, 1),
                p(
                    0x3b09,
                    [1, 0x12, 1, 13, 0, 1, 0, 0, 6, 14, 43, 52, 4, 1, 1, 5],
                ),
                ref_name(0x3b03, STRONG, "Content"),
                ref_name(0x3b04, STRONG, "Dictionary"),
                ref_name(0x3b06, VECTOR, "Identifications"),
            ],
        )?;
        self.vector(header, "Identifications", 1)?;
        self.props(
            info,
            [
                text(0x3c01, "Liris"),
                text(0x3c02, "Liris"),
                text(0x3c04, env!("CARGO_PKG_VERSION")),
                p(0x3c05, WRITER),
                p(0x3c06, DATE),
                text(0x3c08, "Rust"),
                p(0x3c09, seed[..16].to_vec()),
            ],
        )?;
        self.props(
            dictionary,
            [
                ref_name(0x2605, SET, "DataDefinitions"),
                ref_name(0x2608, SET, "Containers"),
            ],
        )?;
        self.definitions(
            dictionary,
            "DataDefinitions",
            0x1b,
            &[
                (PICTURE_ID, "Picture"),
                (SOUND_ID, "Sound"),
                (TIMECODE_ID, "Timecode"),
            ],
        )?;
        self.definitions(
            dictionary,
            "Containers",
            0x20,
            &[
                (EXTERNAL, "External Container"),
                (EMBEDDED, "Embedded Container"),
            ],
        )?;
        Ok(content)
    }

    fn definitions(
        &mut self,
        owner: usize,
        label: &str,
        class: u8,
        definitions: &[([u8; 16], &str)],
    ) -> Result<(), String> {
        for (index, (id, name)) in definitions.iter().enumerate() {
            let definition = self.object(owner, &format!("{label}{{{index:x}}}"), class)?;
            self.props(
                definition,
                [p(0x1b01, *id), text(0x1b02, name), text(0x1b03, "")],
            )?;
        }
        self.set(
            owner,
            label,
            0x1b01,
            &definitions.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        )
    }

    fn props(
        &mut self,
        owner: usize,
        fields: impl IntoIterator<Item = Property>,
    ) -> Result<(), String> {
        let fields = fields.into_iter().collect::<Vec<_>>();
        let mut stream = vec![0x4c, 0x20];
        stream.extend((fields.len() as u16).to_le_bytes());
        for (id, form, value) in &fields {
            stream.extend(id.to_le_bytes());
            stream.extend(form.to_le_bytes());
            stream.extend((value.len() as u16).to_le_bytes());
        }
        for (_, _, value) in fields {
            stream.extend(value);
        }
        self.0.stream(owner, "properties", stream)
    }

    fn set<const N: usize>(
        &mut self,
        owner: usize,
        label: &str,
        property: u16,
        ids: &[[u8; N]],
    ) -> Result<(), String> {
        let mut bytes = index_header(ids.len());
        bytes.extend(property.to_le_bytes());
        bytes.push(N as u8);
        for (index, id) in ids.iter().enumerate() {
            bytes.extend((index as u32).to_le_bytes());
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(id);
        }
        self.0.stream(owner, &format!("{label} index"), bytes)
    }

    fn vector(&mut self, owner: usize, label: &str, count: usize) -> Result<(), String> {
        let mut bytes = index_header(count);
        bytes.extend((0..count as u32).flat_map(u32::to_le_bytes));
        self.0.stream(owner, &format!("{label} index"), bytes)
    }

    fn mob(
        &mut self,
        node: usize,
        id: MobId,
        name: &str,
        slots: usize,
        extra: Option<Property>,
    ) -> Result<(), String> {
        self.props(
            node,
            [
                p(0x4401, id),
                text(0x4402, name),
                p(0x4404, DATE),
                p(0x4405, DATE),
                ref_name(0x4403, VECTOR, "Slots"),
            ]
            .into_iter()
            .chain(extra),
        )?;
        self.vector(node, "Slots", slots)
    }

    fn slot(
        &mut self,
        parent: usize,
        index: usize,
        name: &str,
        rate: Rate,
        physical: Option<u32>,
        segment: u8,
    ) -> Result<usize, String> {
        let slot = self.object(parent, &format!("Slots{{{index:x}}}"), TIMELINE_SLOT)?;
        self.props(
            slot,
            [
                number(0x4801, index as u32 + 1),
                text(0x4802, name),
                ref_name(0x4803, STRONG, "Segment"),
                p(0x4b01, rate_data(rate)),
                int(0x4b02, 0),
            ]
            .into_iter()
            .chain(physical.map(|value| number(0x4804, value))),
        )?;
        self.object(slot, "Segment", segment)
    }

    fn filler(
        &mut self,
        parent: usize,
        index: usize,
        length: u32,
        definition: [u8; 16],
    ) -> Result<(), String> {
        let entry = self.object(parent, &format!("Parts{{{index:x}}}"), FILLER)?;
        self.props(
            entry,
            [weak_ref(0x0201, 0, definition), int(0x0202, length)],
        )
    }

    fn cut(
        &mut self,
        owner: usize,
        definition: [u8; 16],
        length: u32,
        id: MobId,
        offset: u32,
    ) -> Result<(), String> {
        self.props(
            owner,
            [
                weak_ref(0x0201, 0, definition),
                int(0x0202, length),
                p(0x1101, id),
                number(0x1102, u32::from(id != [0; 32])),
                int(0x1201, offset),
            ],
        )
    }

    fn descriptor(&mut self, owner: usize, medium: &Media<'_>) -> Result<bool, String> {
        let common = [
            p(0x3001, rate_data(medium.rate)),
            int(0x3002, medium.length),
        ];
        match &medium.kind {
            MediaType::Picture {
                width,
                height,
                locator,
            } => {
                let descriptor = self.object(owner, "Descriptor", CDCI_DESCRIPTOR)?;
                let path = self.object(descriptor, "Locators{0}", 0x32)?;
                self.props(path, [text(0x4001, locator)])?;
                self.vector(descriptor, "Locators", 1)?;
                let ratio = Rate {
                    numerator: *width,
                    denominator: *height,
                };
                self.props(
                    descriptor,
                    common.into_iter().chain([
                        number(0x3203, *width),
                        number(0x3202, *height),
                        p(0x320c, [0]),
                        p(0x320e, rate_data(ratio)),
                        p(0x320d, [2, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
                        number(0x3301, 8),
                        number(0x3302, 2),
                        weak_ref(0x3004, 1, EXTERNAL),
                        ref_name(0x2f01, VECTOR, "Locators"),
                    ]),
                )?;
                Ok(false)
            }
            MediaType::Sound {
                channels,
                bits,
                locator,
                ..
            } => {
                let descriptor = self.object(owner, "Descriptor", PCM_DESCRIPTOR)?;
                let stride = channels * bits / 8;
                let mut fields = common
                    .into_iter()
                    .chain([
                        p(0x3d03, rate_data(medium.rate)),
                        p(0x3d02, [1]),
                        number(0x3d07, u32::from(*channels)),
                        number(0x3d01, u32::from(*bits)),
                        p(0x3d0a, stride.to_le_bytes()),
                        number(0x3d09, medium.rate.numerator * u32::from(stride)),
                        weak_ref(
                            0x3004,
                            1,
                            if locator.is_some() {
                                EXTERNAL
                            } else {
                                EMBEDDED
                            },
                        ),
                    ])
                    .collect::<Vec<_>>();
                if let Some(locator) = locator {
                    let path = self.object(descriptor, "Locators{0}", 0x32)?;
                    self.props(path, [text(0x4001, locator)])?;
                    self.vector(descriptor, "Locators", 1)?;
                    fields.push(ref_name(0x2f01, VECTOR, "Locators"));
                }
                self.props(descriptor, fields)?;
                Ok(locator.is_none())
            }
        }
    }

    fn essence(
        &mut self,
        parent: usize,
        index: usize,
        id: MobId,
        medium: &Media<'_>,
    ) -> Result<(), String> {
        let MediaType::Sound { pcm, .. } = medium.kind else {
            return Err("AAF essence requires PCM data".into());
        };
        let entry = self.object(parent, &format!("EssenceData{{{index:x}}}"), ESSENCE)?;
        let mut data = vec![0x4c];
        data.extend(utf16("Data"));
        self.props(entry, [p(0x2701, id), (0x2702, STREAM, data)])?;
        self.0.stream(entry, "Data", pcm.to_vec())
    }
}

fn mob_id(seed: &[u8; 32], index: u32) -> MobId {
    let mut hash = Sha256::new();
    hash.update(seed);
    hash.update(index.to_le_bytes());
    let digest = hash.finalize();
    let mut uid = [
        6, 10, 43, 52, 1, 1, 1, 5, 1, 1, 15, 32, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0,
    ];
    uid[16..].copy_from_slice(&digest[..16]);
    uid
}

fn index_header(count: usize) -> Vec<u8> {
    [count as u32, count as u32, u32::MAX]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
}

fn utf16(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn ref_name(id: u16, form: u16, value: &str) -> Property {
    (id, form, utf16(value))
}
fn text(id: u16, value: &str) -> Property {
    ref_name(id, DATA, value)
}
fn p(id: u16, value: impl Into<Vec<u8>>) -> Property {
    (id, DATA, value.into())
}
fn number(id: u16, value: u32) -> Property {
    p(id, value.to_le_bytes())
}
fn int(id: u16, value: u32) -> Property {
    p(id, i64::from(value).to_le_bytes())
}

fn weak_ref(id: u16, index: u16, uid: [u8; 16]) -> Property {
    let mut data = index.to_le_bytes().to_vec();
    data.extend(0x1b01u16.to_le_bytes());
    data.push(16);
    data.extend(uid);
    (id, WEAK, data)
}

fn rate_data(rate: Rate) -> [u8; 8] {
    let mut bytes = [0; 8];
    bytes[..4].copy_from_slice(&rate.numerator.to_le_bytes());
    bytes[4..].copy_from_slice(&rate.denominator.to_le_bytes());
    bytes
}
