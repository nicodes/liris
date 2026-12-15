//! AAF little-endian property streams and strong reference collections.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use super::cfb::{File, utf16, word};

const DATA: u16 = 0x82;
const STRONG: u16 = 0x22;
const VECTOR: u16 = 0x32;
const SET: u16 = 0x3a;
const WEAK: u16 = 0x02;
const STREAM: u16 = 0x42;
const MAX_PROPERTIES: usize = 256;
const MAX_PROPERTY_BYTES: usize = 128 * 1024;

pub(super) type MobId = [u8; 32];

pub(super) struct Properties {
    bytes: Vec<u8>,
    values: BTreeMap<u16, (u16, Range<usize>)>,
}

impl Properties {
    pub(super) fn read(file: &File<'_>, object: usize) -> Result<Self, String> {
        let bytes = file.stream(file.child(object, "properties")?, MAX_PROPERTY_BYTES)?;
        if !bytes.starts_with(&[0x4c, 0x20]) || bytes.len() < 4 {
            return Err("AAF requires little-endian version 0x20 property streams".into());
        }
        let count = short(&bytes, 2) as usize;
        let mut cursor = 4 + count * 6;
        if count > MAX_PROPERTIES || cursor > bytes.len() {
            return Err("invalid AAF property count".into());
        }
        let mut values = BTreeMap::new();
        for record in bytes[4..cursor].chunks_exact(6) {
            let id = short(record, 0);
            let form = short(record, 2);
            let size = short(record, 4) as usize;
            let limit = cursor + size;
            if limit > bytes.len() || values.insert(id, (form, cursor..limit)).is_some() {
                return Err("truncated or duplicate AAF property".into());
            }
            cursor = limit;
        }
        if cursor != bytes.len() {
            return Err("unexpected trailing AAF property payload".into());
        }
        Ok(Self { bytes, values })
    }

    pub(super) fn has(&self, id: u16) -> bool {
        self.values.contains_key(&id)
    }

    fn field(&self, id: u16, expected: u16) -> Result<&[u8], String> {
        let (form, range) = self
            .values
            .get(&id)
            .ok_or_else(|| format!("missing AAF property {id:#06x}"))?;
        if *form != expected {
            return Err(format!(
                "AAF property {id:#06x} uses unsupported storage form {form:#06x}"
            ));
        }
        Ok(&self.bytes[range.clone()])
    }

    pub(super) fn data<const N: usize>(&self, id: u16) -> Result<[u8; N], String> {
        self.field(id, DATA)?
            .try_into()
            .map_err(|_| format!("wrong size for AAF property {id:#06x}"))
    }

    pub(super) fn number(&self, id: u16) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.data(id)?))
    }

    pub(super) fn integer(&self, id: u16) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.data(id)?))
    }

    pub(super) fn text(&self, id: u16) -> Result<String, String> {
        utf16(self.field(id, DATA)?)
    }

    pub(super) fn weak_id(&self, id: u16) -> Result<[u8; 16], String> {
        let bytes = self.field(id, WEAK)?;
        if bytes.len() != 21 || bytes[4] != 16 {
            return Err("invalid AAF weak reference".into());
        }
        Ok(bytes[5..].try_into().expect("weak reference AUID"))
    }

    pub(super) fn object(&self, file: &File<'_>, owner: usize, id: u16) -> Result<usize, String> {
        file.child(owner, &utf16(self.field(id, STRONG)?)?)
    }

    pub(super) fn stream(&self, file: &File<'_>, owner: usize, id: u16) -> Result<usize, String> {
        let encoded = self.field(id, STREAM)?;
        if encoded.first() != Some(&0x4c) {
            return Err("AAF stream requires little-endian storage".into());
        }
        file.child(owner, &utf16(&encoded[1..])?)
    }

    pub(super) fn vector(
        &self,
        file: &File<'_>,
        owner: usize,
        id: u16,
        limit: usize,
    ) -> Result<Vec<usize>, String> {
        let name = utf16(self.field(id, VECTOR)?)?;
        let index = read_index(file, owner, &name, 12 + limit * 4)?;
        let count = cardinality(&index, limit)?;
        if index.len() != 12 + count * 4 {
            return Err("invalid AAF strong reference vector size".into());
        }
        let mut keys = BTreeSet::new();
        index[12..]
            .chunks_exact(4)
            .map(|entry| {
                let key = word(entry, 0);
                if !keys.insert(key) {
                    return Err("duplicate AAF vector reference".into());
                }
                file.child(owner, &format!("{name}{{{key:x}}}"))
            })
            .collect()
    }

    pub(super) fn mob_set(
        &self,
        file: &File<'_>,
        owner: usize,
        property: u16,
        key_property: u16,
        limit: usize,
    ) -> Result<Vec<(MobId, usize)>, String> {
        let name = utf16(self.field(property, SET)?)?;
        let index = read_index(file, owner, &name, 15 + limit * 40)?;
        let count = cardinality(&index, limit)?;
        if index.len() != 15 + count * 40 || short(&index, 12) != key_property || index[14] != 32 {
            return Err("invalid AAF MobID reference set index".into());
        }
        let mut local = BTreeSet::new();
        let mut mobs = BTreeSet::new();
        index[15..]
            .chunks_exact(40)
            .map(|record| {
                let key = word(record, 0);
                let mob: MobId = record[8..].try_into().expect("set MobID");
                if word(record, 4) != 1 || !local.insert(key) || !mobs.insert(mob) {
                    return Err("duplicate or aliased AAF object in strong reference set".into());
                }
                let object = file.child(owner, &format!("{name}{{{key:x}}}"))?;
                let props = Self::read(file, object)?;
                if props.data::<32>(key_property)? != mob {
                    return Err("AAF indexed MobID differs from its object".into());
                }
                Ok((mob, object))
            })
            .collect()
    }
}

fn read_index(file: &File<'_>, owner: usize, name: &str, limit: usize) -> Result<Vec<u8>, String> {
    file.stream(file.child(owner, &format!("{name} index"))?, limit)
}

fn cardinality(index: &[u8], limit: usize) -> Result<usize, String> {
    if index.len() < 12 {
        return Err("truncated AAF collection index".into());
    }
    let count = word(index, 0) as usize;
    if count > limit {
        return Err(format!("AAF collection exceeds the {limit} entry limit"));
    }
    Ok(count)
}

fn short(bytes: &[u8], start: usize) -> u16 {
    u16::from_le_bytes(bytes[start..start + 2].try_into().expect("bounded word"))
}

pub(super) fn class(file: &File<'_>, node: usize) -> u8 {
    let id = file.class(node);
    // On disk the first three UUID fields are little-endian.
    if id[..7] == [1, 1, 1, 13, 1, 1, 0] && id[8..] == [6, 14, 43, 52, 2, 6, 1, 1] {
        id[7]
    } else {
        0
    }
}

pub(super) fn id_string(bytes: &MobId) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("format into String");
    }
    out
}
