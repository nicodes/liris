use std::{collections::BTreeMap, ops::Range};

const MAX_ENTRIES: usize = 512;

#[derive(Clone, Copy)]
pub(super) enum Endian {
    Little,
    Big,
}

impl Endian {
    pub(super) fn short(self, bytes: &[u8]) -> u16 {
        let data = [bytes[0], bytes[1]];
        match self {
            Self::Little => u16::from_le_bytes(data),
            Self::Big => u16::from_be_bytes(data),
        }
    }

    pub(super) fn long(self, bytes: &[u8]) -> u32 {
        let data = [bytes[0], bytes[1], bytes[2], bytes[3]];
        match self {
            Self::Little => u32::from_le_bytes(data),
            Self::Big => u32::from_be_bytes(data),
        }
    }
}

pub(super) struct Directory<'a> {
    pub(super) endian: Endian,
    fields: BTreeMap<u16, Field<'a>>,
    blocks: Vec<Range<usize>>,
}

impl<'a> Directory<'a> {
    pub(super) fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let header = bytes.get(..8).ok_or("Truncated DNG header")?;
        let endian = match &header[..2] {
            b"II" => Endian::Little,
            b"MM" => Endian::Big,
            _ => return Err("Expected a TIFF-based DNG input".into()),
        };
        if endian.short(&header[2..]) != 42 {
            return Err("DNG requires classic TIFF".into());
        }
        let offset = endian.long(&header[4..]) as usize;
        let prefix = section(bytes, offset, 2)?;
        let count = usize::from(endian.short(prefix));
        if offset < 8 || count == 0 || count > MAX_ENTRIES {
            return Err("Invalid or oversized DNG image directory".into());
        }
        let size = 2 + count * 12 + 4;
        let records = section(bytes, offset, size)?;
        if endian.long(&records[size - 4..]) != 0 {
            return Err("DNG multiple image directories are unsupported".into());
        }
        let ifd = offset..offset + size;
        let mut fields = BTreeMap::new();
        let mut blocks = vec![0..8, ifd.clone()];
        for entry in records[2..size - 4].chunks_exact(12) {
            let tag = endian.short(entry);
            let kind = endian.short(&entry[2..]);
            let count = endian.long(&entry[4..]) as usize;
            let unit: usize = match kind {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => {
                    return Err(format!(
                        "Unsupported TIFF field type {kind} for DNG tag {tag}"
                    ));
                }
            };
            let length = unit
                .checked_mul(count)
                .ok_or("DNG metadata size overflow")?;
            let data = if length <= 4 {
                &entry[8..8 + length]
            } else {
                let start = endian.long(&entry[8..]) as usize;
                let data = section(bytes, start, length)?;
                let block = start..start + length;
                if start < 8 || overlaps(&ifd, &block) {
                    return Err(format!(
                        "DNG tag {tag} overlaps its TIFF directory or header"
                    ));
                }
                blocks.push(block);
                data
            };
            if fields
                .insert(
                    tag,
                    Field {
                        endian,
                        tag,
                        kind,
                        count,
                        data,
                    },
                )
                .is_some()
            {
                return Err(format!("Duplicate DNG tag {tag}"));
            }
        }
        Ok(Self {
            endian,
            fields,
            blocks,
        })
    }

    pub(super) fn field(&self, tag: u16) -> Option<Field<'a>> {
        self.fields.get(&tag).copied()
    }

    pub(super) fn required(&self, tag: u16) -> Result<Field<'a>, String> {
        self.field(tag)
            .ok_or_else(|| format!("Missing DNG tag {tag}"))
    }

    pub(super) fn scalar(&self, tag: u16, default: Option<u32>) -> Result<u32, String> {
        match self.field(tag) {
            Some(field) => {
                let values = match tag {
                    254 if field.kind != 4 => return Err(field.invalid()),
                    254 | 256 | 257 | 278 => field.unsigned(1)?,
                    _ => field.shorts(1)?,
                };
                Ok(values[0])
            }

            None => default.ok_or_else(|| format!("Missing DNG tag {tag}")),
        }
    }

    pub(super) fn require_tags_absent(&self, tags: &[u16]) -> Result<(), String> {
        if let Some(tag) = tags.iter().find(|&&tag| self.field(tag).is_some()) {
            return Err(format!("Unsupported DNG tag {tag}"));
        }
        Ok(())
    }

    pub(super) fn verify_strip_ranges(
        &self,
        strips: &[&[u8]],
        starts: &[u32],
    ) -> Result<(), String> {
        let mut ranges: Vec<_> = strips
            .iter()
            .zip(starts)
            .map(|(bytes, &start)| {
                let start = start as usize;
                start..start + bytes.len()
            })
            .collect();
        ranges.sort_unstable_by_key(|range| range.start);
        if ranges.windows(2).any(|pair| overlaps(&pair[0], &pair[1])) {
            return Err("Overlapping DNG strips".into());
        }
        for block in &self.blocks {
            let index = ranges.partition_point(|range| range.end <= block.start);
            if ranges
                .get(index)
                .is_some_and(|range| overlaps(range, block))
            {
                return Err("DNG strip overlaps TIFF metadata".into());
            }
        }
        Ok(())
    }
}

pub(super) fn section(bytes: &[u8], start: usize, size: usize) -> Result<&[u8], String> {
    bytes
        .get(start..start.saturating_add(size))
        .ok_or_else(|| "Truncated or invalid TIFF offset in DNG input".into())
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

#[derive(Clone, Copy)]
pub(super) struct Field<'a> {
    endian: Endian,
    tag: u16,
    kind: u16,
    pub(super) count: usize,
    data: &'a [u8],
}

impl<'a> Field<'a> {
    fn invalid(self) -> String {
        format!("Invalid type, count or value for DNG tag {}", self.tag)
    }

    pub(super) fn bytes(self, count: usize) -> Result<&'a [u8], String> {
        if self.kind != 1 || self.count != count {
            return Err(self.invalid());
        }
        Ok(self.data)
    }

    pub(super) fn shorts(self, count: usize) -> Result<Vec<u32>, String> {
        if self.kind != 3 {
            return Err(self.invalid());
        }
        self.unsigned(count)
    }

    pub(super) fn unsigned(self, count: usize) -> Result<Vec<u32>, String> {
        if self.count != count {
            return Err(self.invalid());
        }
        match self.kind {
            3 => Ok(self
                .data
                .chunks_exact(2)
                .map(|bytes| u32::from(self.endian.short(bytes)))
                .collect()),
            4 => Ok(self
                .data
                .chunks_exact(4)
                .map(|bytes| self.endian.long(bytes))
                .collect()),
            _ => Err(self.invalid()),
        }
    }

    pub(super) fn numbers(self, count: usize, kinds: &[u16]) -> Result<Vec<f64>, String> {
        if self.count != count || !kinds.contains(&self.kind) {
            return Err(self.invalid());
        }
        if matches!(self.kind, 3 | 4) {
            return self
                .unsigned(count)
                .map(|values| values.into_iter().map(f64::from).collect());
        }
        self.data
            .chunks_exact(8)
            .map(|data| {
                let numerator = self.endian.long(data);
                let denominator = self.endian.long(&data[4..]);
                let (numerator, denominator) = if self.kind == 10 {
                    (f64::from(numerator as i32), f64::from(denominator as i32))
                } else {
                    (f64::from(numerator), f64::from(denominator))
                };
                if denominator <= 0.0 {
                    return Err(self.invalid());
                }
                Ok(numerator / denominator)
            })
            .collect()
    }
}
