use std::ops::Range;

const MAX_BOXES: usize = 256;

#[derive(Clone, Copy)]
pub(super) struct Atom<'a> {
    pub(super) kind: [u8; 4],
    pub(super) bytes: &'a [u8],
    pub(super) payload_at: usize,
}

impl Atom<'_> {
    pub(super) fn range(&self) -> Range<usize> {
        self.payload_at..self.payload_at + self.bytes.len()
    }
}

pub(super) fn atoms(mut input: &[u8], mut offset: usize) -> Result<Vec<Atom<'_>>, String> {
    let mut result = Vec::new();
    while !input.is_empty() {
        if result.len() == MAX_BOXES {
            return Err("MOV container has too many child atoms".into());
        }
        let short = u32_at(input, 0)?;
        let kind = input
            .get(4..8)
            .ok_or("truncated MOV atom type")?
            .try_into()
            .unwrap();
        let (size, header) = match short {
            0 => (input.len(), 8),
            1 => (
                usize::try_from(u64_at(input, 8)?).map_err(|_| "oversized MOV atom")?,
                16,
            ),
            size => (size as usize, 8),
        };
        if size < header || size > input.len() {
            return Err("MOV atom extends outside its container".into());
        }
        result.push(Atom {
            kind,
            bytes: &input[header..size],
            payload_at: offset + header,
        });
        offset += size;
        input = &input[size..];
    }
    Ok(result)
}

pub(super) fn only(children: &[Atom<'_>], allowed: &[[u8; 4]]) -> Result<(), String> {
    for child in children {
        if !allowed.contains(&child.kind) {
            return Err(format!(
                "unsupported MOV atom {:?}",
                String::from_utf8_lossy(&child.kind)
            ));
        }
    }
    Ok(())
}

pub(super) fn optional<'a>(
    children: &[Atom<'a>],
    kind: &[u8; 4],
) -> Result<Option<Atom<'a>>, String> {
    let mut matches = children.iter().copied().filter(|atom| &atom.kind == kind);
    let first = matches.next();
    if matches.next().is_some() {
        return Err(format!(
            "duplicate MOV atom {}",
            String::from_utf8_lossy(kind)
        ));
    }
    Ok(first)
}

pub(super) fn one<'a>(children: &[Atom<'a>], kind: &[u8; 4]) -> Result<Atom<'a>, String> {
    optional(children, kind)?
        .ok_or_else(|| format!("missing MOV atom {}", String::from_utf8_lossy(kind)))
}

pub(super) fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    bytes
        .get(offset..offset + 2)
        .map(|word| u16::from_be_bytes(word.try_into().unwrap()))
        .ok_or_else(|| "truncated MOV 16-bit field".into())
}

pub(super) fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    bytes
        .get(offset..offset + 4)
        .map(|word| u32::from_be_bytes(word.try_into().unwrap()))
        .ok_or_else(|| "truncated MOV 32-bit field".into())
}

pub(super) fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, String> {
    bytes
        .get(offset..offset + 8)
        .map(|word| u64::from_be_bytes(word.try_into().unwrap()))
        .ok_or_else(|| "truncated MOV 64-bit field".into())
}

pub(super) fn table(bytes: &[u8], stride: usize, max_count: usize) -> Result<&[u8], String> {
    let count = u32_at(bytes, 4)? as usize;
    if u32_at(bytes, 0)? != 0
        || count == 0
        || count > max_count
        || bytes.len() != 8 + count * stride
    {
        return Err("invalid or excessive MOV sample table".into());
    }
    Ok(&bytes[8..])
}
