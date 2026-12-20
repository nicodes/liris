//! Read-only index for the single-map little-endian INDD variant tested in CS6.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

const PAGE: usize = 4096;
const IDENTIFIER: &[u8] =
    b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1dDOCUMENT";
const CS6: &[u8] = b"\x01\x70\x0f\x00\x00\x08\x00\x00\x00";
const BAD: &str = "The native InDesign object directory is incomplete, ambiguous, or unsupported.";
const PROFILE: &str = "Editable native recovery currently requires the verified little-endian CS6 single-map save profile. Export IDML for other files.";

pub(super) type NativeResult<T> = Result<T, &'static str>;

pub(super) fn u32_at(bytes: &[u8], offset: usize) -> NativeResult<u32> {
    bytes
        .get(offset..)
        .and_then(|data| data.first_chunk::<4>())
        .copied()
        .map(u32::from_le_bytes)
        .ok_or(BAD)
}
pub(super) fn u16_at(bytes: &[u8], offset: usize) -> NativeResult<u16> {
    bytes
        .get(offset..)
        .and_then(|data| data.first_chunk::<2>())
        .copied()
        .map(u16::from_le_bytes)
        .ok_or(BAD)
}
pub(super) fn float_at(bytes: &[u8], offset: usize) -> NativeResult<f64> {
    let number = bytes
        .get(offset..)
        .and_then(|data| data.first_chunk::<8>())
        .copied()
        .map(f64::from_le_bytes)
        .ok_or(BAD)?;
    if number.is_finite() && number.abs() <= 1_000_000.0 {
        Ok(number)
    } else {
        Err(BAD)
    }
}

pub(super) struct Index<'a> {
    bytes: &'a [u8],
    kinds: BTreeMap<u32, u32>,
    extents: BTreeMap<u32, BTreeMap<u32, Range<usize>>>,
}

impl<'a> Index<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> NativeResult<Self> {
        if bytes.len() > super::super::IDML_MAX_BYTES || !bytes.len().is_multiple_of(PAGE) {
            return Err(PROFILE);
        }
        let master = checked_page(bytes, 0)?;
        let alternate = checked_page(bytes, 1)?;
        let sequence =
            |page: &[u8]| u64::from_le_bytes(page[264..272].try_into().expect("master field"));
        if ![master, alternate]
            .iter()
            .all(|page| page.starts_with(IDENTIFIER) && page.get(24..33) == Some(CS6))
            || sequence(master) <= sequence(alternate)
        {
            return Err(PROFILE);
        }
        let count = u32_at(master, 280)?;
        let paged_end = (count as usize).checked_mul(PAGE).ok_or(BAD)?;
        let paged = bytes
            .get(..paged_end)
            .filter(|buffer| buffer.len() >= 10 * PAGE)
            .ok_or(BAD)?;
        if !checked_page(paged, 9)?.iter().all(|byte| *byte == 0) {
            return Err(PROFILE);
        }
        let directory = checked_page(paged, 8)?;
        if u32_at(directory, 4084)? != 5 || u32_at(directory, 4088)? != 9 {
            return Err(BAD);
        }
        let mut mapping = BTreeMap::new();
        let mut physical_pages = BTreeSet::new();
        for (number, pointer) in directory[128..4080].chunks_exact(4).enumerate() {
            let physical = u32::from_le_bytes(pointer.try_into().expect("map pointer"));
            if matches!(physical, 0 | u32::MAX) {
                continue;
            }
            let page = checked_page(paged, physical)?;
            if physical < 10
                || u32_at(page, 4088)? as usize != number
                || !matches!(u32_at(page, 4084)?, 6 | 7 | 9)
                || !physical_pages.insert(physical)
            {
                return Err(BAD);
            }
            mapping.insert(number as u32, physical);
        }
        if u32_at(directory, 0)? as u64 + mapping.len() as u64 != 988 {
            return Err(BAD);
        }
        Self::read_objects(paged, &mapping)
    }

    fn read_objects(bytes: &'a [u8], mapping: &BTreeMap<u32, u32>) -> NativeResult<Self> {
        let mut kinds = BTreeMap::new();
        let mut extents = BTreeMap::<u32, BTreeMap<u32, Range<usize>>>::new();
        let mut ranges = Vec::new();
        for physical in mapping.values().copied() {
            let leaf = checked_page(bytes, physical)?;
            if u32_at(leaf, 4084)? != 6 {
                continue;
            }
            let count = u32_at(leaf, 0)? as usize;
            if count > 255 {
                return Err(BAD);
            }
            for row in leaf[4..4 + count * 16].chunks_exact(16) {
                let part = u32_at(row, 0)?;
                let uid = u32_at(row, 4)?;
                let packed = u32_at(row, 8)?;
                let target = u32_at(row, 12)?;
                if uid == 0 {
                    return Err(BAD);
                }
                if part == 0 {
                    if target != 0 || kinds.insert(uid, packed).is_some() {
                        return Err(BAD);
                    }
                    continue;
                }
                let slot = packed >> 16;
                let extent = if slot == 0 {
                    let page = checked_page(bytes, target)?;
                    let length = (packed & 0xffff) as usize;
                    if target < 10 || u32_at(page, 4084)? != 8 || length == 0 || length > 3952 {
                        return Err(BAD);
                    }
                    let offset = target as usize * PAGE;
                    offset..offset + length
                } else {
                    let physical = *mapping.get(&target).ok_or(BAD)?;
                    slotted_extent(bytes, physical, slot)?
                };
                ranges.push(extent.clone());
                if extents
                    .entry(uid)
                    .or_default()
                    .insert(part, extent)
                    .is_some()
                {
                    return Err(BAD);
                }
            }
        }
        ranges.sort_unstable_by_key(|span| span.start);
        if ranges.windows(2).any(|pair| pair[0].end > pair[1].start)
            || kinds.keys().ne(extents.keys())
            || extents
                .values()
                .any(|parts| parts.keys().copied().ne(1..=parts.len() as u32))
        {
            return Err(BAD);
        }
        Ok(Self {
            bytes,
            kinds,
            extents,
        })
    }

    pub(super) fn kind(&self, uid: u32) -> Option<u32> {
        self.kinds.get(&uid).copied()
    }

    pub(super) fn of_kind(&self, kind: u32) -> impl Iterator<Item = u32> + '_ {
        self.kinds
            .iter()
            .filter_map(move |(&uid, &class)| (kind == class).then_some(uid))
    }

    pub(super) fn object(&self, uid: u32, kind: u32) -> NativeResult<Vec<u8>> {
        if self.kind(uid) != Some(kind) {
            return Err(BAD);
        }
        let parts = self.extents.get(&uid).ok_or(BAD)?;
        let size: usize = parts.values().map(Range::len).sum();
        if size > 256 * 1024 {
            return Err(BAD);
        }
        let mut object = Vec::with_capacity(size);
        for range in parts.values() {
            object.extend_from_slice(&self.bytes[range.clone()]);
        }
        Ok(object)
    }
}

fn checked_page(bytes: &[u8], index: u32) -> NativeResult<&[u8]> {
    let start = (index as usize).checked_mul(PAGE).ok_or(BAD)?;
    bytes
        .get(start..)
        .and_then(|slice| slice.get(..PAGE))
        .ok_or(BAD)
}

fn slotted_extent(bytes: &[u8], physical: u32, slot: u32) -> NativeResult<Range<usize>> {
    let page = checked_page(bytes, physical)?;
    let slots = u32_at(page, 4060)?;
    if u32_at(page, 4084)? != 9 || slots > 1015 || slot > slots {
        return Err(BAD);
    }
    let offset = u32_at(page, 4060 - 4 * slot as usize)? as usize;
    let length = u16_at(page, offset)? as usize;
    let tag = u16_at(page, offset + 2)? & 0x7fff;
    let directory_start = 4060 - 4 * slots as usize;
    if length <= 4
        || u32::from(tag) != slot
        || offset
            .checked_add(length)
            .is_none_or(|end| end > directory_start)
    {
        return Err(BAD);
    }
    let absolute = physical as usize * PAGE + offset;
    Ok(absolute + 4..absolute + length)
}
