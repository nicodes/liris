//! Allocation and framing limits for the R2004-family DWG container.
//! Layout is documented in chapter 4 of the ODA Open Design Specification.
use std::collections::{BTreeMap, BTreeSet};

const SYSTEM_LIMIT: usize = 256 * 1024;
const MAX_UNPACKED: usize = 16 * 1024 * 1024;
const MAX_DECODED_PAGES: usize = 32 * 1024 * 1024;
const MAX_PAGE: usize = 512 * 1024;
const MAX_PAGES: usize = 2048;
const INVALID: &str = "invalid or oversized DWG section tables";

fn word(data: &[u8], offset: usize) -> Result<u32, String> {
    let raw = data.get(offset..offset + 4).ok_or(INVALID)?;
    Ok(u32::from_le_bytes(raw.try_into().expect("four bytes")))
}

fn offset(data: &[u8], at: usize) -> Result<usize, String> {
    let raw = data.get(at..at + 8).ok_or(INVALID)?;
    usize::try_from(u64::from_le_bytes(raw.try_into().expect("eight bytes")))
        .map_err(|_| INVALID.into())
}

fn map(bytes: &[u8], at: usize, signature: u32) -> Result<Vec<u8>, String> {
    let header = bytes.get(at..).ok_or(INVALID)?;
    let len = word(header, 4)? as usize;
    let packed = word(header, 8)? as usize;
    if word(header, 0)? != signature || word(header, 12)? != 2 || len > SYSTEM_LIMIT {
        return Err(INVALID.into());
    }
    let end = 20usize.checked_add(packed).ok_or(INVALID)?;
    let payload = header.get(20..end).ok_or(INVALID)?;
    cadx::dwg::lz77_r18::decompress(payload, len).map_err(|_| INVALID.into())
}

pub(super) fn check(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > super::MAX_DXF_BYTES {
        return Err("DWG file exceeds 8 MiB".into());
    }
    if !matches!(
        bytes.get(..6),
        Some(b"AC1018" | b"AC1024" | b"AC1027" | b"AC1032")
    ) {
        return Err("expected binary DWG 2004, 2010, 2013 or 2018".into());
    }
    if word(bytes, 0x18)? & 3 != 0 {
        return Err("encrypted DWG drawings are unsupported".into());
    }
    let mut header: [u8; 0x6c] = bytes
        .get(0x80..0xec)
        .ok_or(INVALID)?
        .try_into()
        .expect("valid header length");
    let mut seed = 1u32;
    for byte in &mut header {
        seed = seed.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
        *byte ^= (seed >> 16) as u8;
    }
    if !header.starts_with(b"AcFssFcAJMB") {
        return Err(INVALID.into());
    }
    let page_map_at = offset(&header, 0x54)?.checked_add(0x100).ok_or(INVALID)?;
    let page_map = map(bytes, page_map_at, 0x41630e3b)?;
    let mut cursor = 0;
    let mut disk_at: usize = 0x100;
    let mut pages = BTreeMap::new();
    while cursor < page_map.len() {
        let number = word(&page_map, cursor)? as i32;
        let length = word(&page_map, cursor + 4)? as usize;
        let end = disk_at.checked_add(length).ok_or(INVALID)?;
        if end > bytes.len() {
            return Err(INVALID.into());
        }
        if number >= 0
            && (pages.len() >= MAX_PAGES || pages.insert(number as u32, disk_at..end).is_some())
        {
            return Err(INVALID.into());
        }
        disk_at = end;
        cursor += if number < 0 { 24 } else { 8 };
    }
    if cursor != page_map.len() {
        return Err(INVALID.into());
    }
    let table_id = word(&header, 0x5c)?;
    let table = pages.get(&table_id).ok_or(INVALID)?;
    let section_map = map(&bytes[table.clone()], 0, 0x4163003b)?;
    let section_count = word(&section_map, 0)? as usize;
    if section_count == 0 || section_count > 32 {
        return Err(INVALID.into());
    }
    cursor = 20;
    let mut budget = MAX_UNPACKED;
    let mut page_budget = MAX_DECODED_PAGES;
    let mut used = BTreeSet::new();
    for _ in 0..section_count {
        let section = section_map.get(cursor..cursor + 96).ok_or(INVALID)?;
        let section_size = offset(section, 0)?;
        let count = word(section, 8)? as usize;
        let max_page = word(section, 12)? as usize;
        budget = budget.checked_sub(section_size).ok_or(INVALID)?;
        if section_size > super::MAX_DXF_BYTES || count > MAX_PAGES || max_page > MAX_PAGE {
            return Err(INVALID.into());
        }
        let page_capacity = count.checked_mul(max_page).ok_or(INVALID)?;
        page_budget = page_budget.checked_sub(page_capacity).ok_or(INVALID)?;
        if word(section, 28)? != 0 {
            return Err("encrypted DWG sections are unsupported".into());
        }
        cursor += 96;
        for _ in 0..count {
            let page = word(&section_map, cursor)?;
            let disk_size = word(&section_map, cursor + 4)? as usize;
            let at = offset(&section_map, cursor + 8)?;
            let range = pages.get(&page).ok_or(INVALID)?;
            if !used.insert(page) || at > section_size || range.len() < 32 {
                return Err(INVALID.into());
            }
            let payload =
                (word(bytes, range.start + 8)? ^ 0x4164_536b ^ range.start as u32) as usize;
            if payload.max(disk_size) > range.len() - 32 {
                return Err(INVALID.into());
            }
            cursor += 16;
        }
    }
    Ok(())
}
