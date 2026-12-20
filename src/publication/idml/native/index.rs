//! Read-only index for verified InDesign database profiles.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

const PAGE: usize = 4096;
const IDENTIFIER: &[u8] =
    b"\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1dDOCUMENT";
const CS6: &[u8] = b"\x01\x70\x0f\x00\x00\x08\x00\x00\x00";
const LEGACY: &[u8] = b"\x02\x00\x00\x0f\x70\x00\x00\x00\x03";
const DOCUMENT_XMP_UID: u32 = 0x80000001;
const DOCUMENT_XMP_CLASS: u32 = 0xc0000000;
const METADATA_HEADER: &[u8; 16] =
    b"\xde\x39\x39\x79\x51\x88\x4b\x6c\x8e\x63\xee\xf8\xae\xe0\xdd\x38";
const METADATA_TRAILER: &[u8; 16] =
    b"\xfd\xce\xdb\x70\xf7\x86\x4b\x4f\xa4\xd3\xc7\x28\xb3\x41\x71\x06";
const CONTIGUOUS_WRAPPER: &[u8] =
    b"<?xpacket begin=\"\xef\xbb\xbf\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>";
const PAGED_WRAPPER: &[u8] = b"<?xpacket begin=\"\xef\xbb\xbf\" id=\"W6M1MpCehiHzreSzNTczkc0d\"?>";
const LEGACY_CONTIGUOUS_WRAPPER: &[u8] =
    b"<?xpacket begin='\xef\xbb\xbf' id='W5M0MpCehiHzreSzNTczkc9d'?>";
const LEGACY_PAGED_WRAPPER: &[u8] =
    b"<?xpacket begin='\xef\xbb\xbf' id='W6M1MpCehiHzreSzNTczkc0d'?>";
const BAD: &str = "The native InDesign object directory is incomplete, ambiguous, or unsupported.";
const PROFILE: &str = "Editable native recovery currently requires the verified CS6 or legacy InDesign 3 save profile. Export IDML for other files.";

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
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Cs6,
    Legacy,
}

impl Profile {
    pub(super) fn u32(self, bytes: &[u8], offset: usize) -> NativeResult<u32> {
        let value = u32_at(bytes, offset)?;
        Ok(match self {
            Self::Cs6 => value,
            Self::Legacy => value.swap_bytes(),
        })
    }

    fn wrappers(self) -> (&'static [u8], &'static [u8], &'static [u8]) {
        match self {
            Self::Cs6 => (CONTIGUOUS_WRAPPER, PAGED_WRAPPER, b"<?xpacket end=\"w\"?>"),
            Self::Legacy => (
                LEGACY_CONTIGUOUS_WRAPPER,
                LEGACY_PAGED_WRAPPER,
                b"<?xpacket end='w'?>",
            ),
        }
    }
}

pub(super) struct Index<'a> {
    pub(super) profile: Profile,
    bytes: &'a [u8],
    kinds: BTreeMap<u32, u32>,
    extents: BTreeMap<u32, BTreeMap<u32, Vec<Range<usize>>>>,
}

impl<'a> Index<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> NativeResult<(Self, u32)> {
        if bytes.len() > super::super::IDML_MAX_BYTES || !bytes.len().is_multiple_of(PAGE) {
            return Err(PROFILE);
        }
        let master = checked_page(bytes, 0)?;
        let alternate = checked_page(bytes, 1)?;
        let sequence =
            |page: &[u8]| u64::from_le_bytes(page[264..272].try_into().expect("master field"));
        let profile = match master.get(24..33) {
            Some(CS6) => Profile::Cs6,
            Some(LEGACY) => Profile::Legacy,
            _ => return Err(PROFILE),
        };
        if !master.starts_with(IDENTIFIER)
            || !alternate.starts_with(IDENTIFIER)
            || master.get(24..33) != alternate.get(24..33)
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
        if sequence(master).checked_sub(sequence(alternate)) != Some(1)
            || u32_at(alternate, 280)? != count
        {
            return Err(PROFILE);
        }

        // The contiguous XMP object belongs to the active master. Each directory
        // has a paged copy. A unique match identifies the saved object graph.
        let saved_xmp = contiguous_xmp(bytes.get(paged_end..).ok_or(BAD)?, profile)?;
        let first = Self::read_directory(paged, 8, profile)?;
        let first_matches = first.matches_xmp(saved_xmp)?;
        if checked_page(paged, 9)?.iter().all(|byte| *byte == 0) {
            return if first_matches {
                Ok((first, 8))
            } else {
                Err(BAD)
            };
        }
        let second = Self::read_directory(paged, 9, profile)?;
        match (first_matches, second.matches_xmp(saved_xmp)?) {
            (true, false) => Ok((first, 8)),
            (false, true) => Ok((second, 9)),
            _ => Err(
                "The active InDesign object directory could not be distinguished from its alternate. Export IDML for editable opening.",
            ),
        }
    }

    fn matches_xmp(&self, saved: &[u8]) -> NativeResult<bool> {
        let body = self.object(DOCUMENT_XMP_UID, DOCUMENT_XMP_CLASS)?;
        let declared = self.profile.u32(&body, 0)? as usize;
        let (packet, padding) = body
            .get(4..)
            .ok_or(BAD)?
            .split_at_checked(declared)
            .ok_or(BAD)?;
        if padding.len() > 3 {
            return Err(BAD);
        }
        let (_, wrapper, end) = self.profile.wrappers();
        let xml = packet.strip_prefix(wrapper).ok_or(BAD)?;
        if !xml.ends_with(end) {
            return Err(BAD);
        }
        Ok(xml == saved)
    }

    fn read_directory(paged: &'a [u8], physical: u32, profile: Profile) -> NativeResult<Self> {
        let directory = checked_page(paged, physical)?;
        if u32_at(directory, 4084)? != 5 || u32_at(directory, 4088)? != 17 - physical {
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
        Self::read_objects(paged, &mapping, profile)
    }

    fn read_objects(
        bytes: &'a [u8],
        mapping: &BTreeMap<u32, u32>,
        profile: Profile,
    ) -> NativeResult<Self> {
        let mut kinds = BTreeMap::new();
        let mut extents = BTreeMap::<u32, BTreeMap<u32, Vec<Range<usize>>>>::new();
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
                let length = (packed & 0xffff) as usize;
                let extent = if slot == 0 {
                    let page = checked_page(bytes, target)?;
                    if target < 10 || u32_at(page, 4084)? != 8 || length == 0 || length > 3952 {
                        return Err(BAD);
                    }
                    let offset = target as usize * PAGE;
                    std::iter::once(offset..offset + length).collect()
                } else {
                    slotted_extents(bytes, mapping, target, slot, length)?
                };
                ranges.extend(extent.iter().cloned());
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
            || kinds.iter().any(|(uid, kind)| {
                !extents.contains_key(uid)
                    && *kind != 0
                    && !(profile == Profile::Legacy && matches!(*kind, 0x2025 | 0x7c08))
            })
            || extents.keys().any(|uid| !kinds.contains_key(uid))
            || extents
                .values()
                .any(|parts| parts.keys().copied().ne(1..=parts.len() as u32))
        {
            return Err(BAD);
        }
        Ok(Self {
            profile,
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
        self.object_limited(uid, kind, 256 * 1024)
    }

    pub(super) fn object_limited(
        &self,
        uid: u32,
        kind: u32,
        limit: usize,
    ) -> NativeResult<Vec<u8>> {
        if self.kind(uid) != Some(kind) {
            return Err(BAD);
        }
        let parts = self.extents.get(&uid).ok_or(BAD)?;
        let size: usize = parts.values().flatten().map(Range::len).sum();
        if size > limit {
            return Err(BAD);
        }
        let mut object = Vec::with_capacity(size);
        for range in parts.values().flatten() {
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

fn contiguous_xmp(objects: &[u8], profile: Profile) -> NativeResult<&[u8]> {
    let header = objects.get(..32).ok_or(BAD)?;
    if !header.starts_with(METADATA_HEADER)
        || u32_at(header, 16)? != DOCUMENT_XMP_UID
        || u32_at(header, 20)? != DOCUMENT_XMP_CLASS
    {
        return Err(BAD);
    }
    let length = u32_at(header, 24)? as usize;
    if length > 256 * 1024 {
        return Err(BAD);
    }
    let body = objects.get(32..32 + length).ok_or(BAD)?;
    let trailer = objects.get(32 + length..64 + length).ok_or(BAD)?;
    if !trailer.starts_with(METADATA_TRAILER)
        || trailer[16..] != header[16..]
        || objects[64 + length..].iter().any(|byte| *byte != 0)
        || profile.u32(body, 0)? as usize != length.saturating_sub(4)
    {
        return Err(BAD);
    }
    body.get(4..)
        .and_then(|packet| packet.strip_prefix(profile.wrappers().0))
        .ok_or(BAD)
}

fn slotted_extents(
    bytes: &[u8],
    mapping: &BTreeMap<u32, u32>,
    mut logical: u32,
    mut slot: u32,
    length: usize,
) -> NativeResult<Vec<Range<usize>>> {
    let mut ranges = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert((logical, slot)) || seen.len() > 32 {
            return Err(BAD);
        }
        let physical = *mapping.get(&logical).ok_or(BAD)?;
        let (body, chained) = slotted_extent(bytes, physical, slot)?;
        if !chained {
            ranges.push(body);
            break;
        }
        // An overflow slot starts with the next slot and its logical page.
        let pointer = bytes
            .get(body.start..body.end)
            .and_then(|data| data.first_chunk::<8>())
            .ok_or(BAD)?;
        let packed_slot = u32_at(pointer, 0)?;
        if packed_slot & 0xffff != 0 || body.len() <= 8 {
            return Err(BAD);
        }
        slot = packed_slot >> 16;
        logical = u32_at(pointer, 4)?;
        ranges.push(body.start + 8..body.end);
    }
    if ranges.len() > 1 {
        let total = ranges.iter().map(Range::len).sum::<usize>();
        if total.checked_sub(length).is_none_or(|padding| padding > 3) {
            return Err(BAD);
        }
    }
    Ok(ranges)
}

fn slotted_extent(bytes: &[u8], physical: u32, slot: u32) -> NativeResult<(Range<usize>, bool)> {
    let page = checked_page(bytes, physical)?;
    let slots = u32_at(page, 4060)?;
    if u32_at(page, 4084)? != 9 || slots > 1015 || slot == 0 || slot > slots {
        return Err(BAD);
    }
    let offset = u32_at(page, 4060 - 4 * slot as usize)? as usize;
    let length = u16_at(page, offset)? as usize;
    let tag = u16_at(page, offset + 2)?;
    let directory_start = 4060 - 4 * slots as usize;
    if length <= 4
        || u32::from(tag & 0x7fff) != slot
        || offset
            .checked_add(length)
            .is_none_or(|end| end > directory_start)
    {
        return Err(BAD);
    }
    let absolute = physical as usize * PAGE + offset;
    Ok((absolute + 4..absolute + length, tag & 0x8000 != 0))
}
