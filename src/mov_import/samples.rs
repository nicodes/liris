use std::ops::Range;

use super::{
    Codec,
    atom::{Atom, one, optional, table, u32_at, u64_at},
};

const MAX_CHUNKS: usize = 65_536;

pub(super) struct Samples {
    pub(super) count: u32,
    pub(super) chunks: Vec<Range<usize>>,
    pub(super) frames: Vec<Range<usize>>,
}

pub(super) fn sample_ranges(
    tables: &[Atom<'_>],
    codec: Codec,
    known_media: &[Range<usize>],
    limit: usize,
) -> Result<(Samples, u32), String> {
    let sizes = one(tables, b"stsz")?.bytes;
    let fixed = u32_at(sizes, 4)?;
    let count = u32_at(sizes, 8)?;
    if u32_at(sizes, 0)? != 0
        || count == 0
        || count as usize > limit
        || sizes.len() != 12 + if fixed == 0 { count as usize * 4 } else { 0 }
    {
        return Err("invalid MOV sample sizes or sample count exceeds import limit".into());
    }
    let ticks = timing(one(tables, b"stts")?.bytes, count)?;
    if matches!(codec, Codec::Pcm16(_))
        && (ticks != 1
            || (fixed != 4
                && (fixed != 0
                    || sizes[12..]
                        .chunks_exact(4)
                        .any(|bytes| bytes != [0, 0, 0, 4]))))
    {
        return Err("invalid MOV PCM sample size or timing".into());
    }
    if let Some(sync) = optional(tables, b"stss")? {
        let sync = table(sync.bytes, 4, limit)?;
        if !matches!(codec, Codec::Jpeg(..))
            || sync.len() / 4 != count as usize
            || sync
                .chunks_exact(4)
                .enumerate()
                .any(|(i, sample)| sample != (i as u32 + 1).to_be_bytes())
        {
            return Err("MOV JPEG samples must all be independently decodable".into());
        }
    }
    let (offsets, stride) = match (optional(tables, b"stco")?, optional(tables, b"co64")?) {
        (Some(atom), None) => (atom.bytes, 4),
        (None, Some(atom)) => (atom.bytes, 8),
        _ => return Err("MOV requires exactly one chunk offset table".into()),
    };
    let max_chunks = MAX_CHUNKS.min(count as usize);
    let offsets = table(offsets, stride, max_chunks)?;
    let mappings = table(one(tables, b"stsc")?.bytes, 12, offsets.len() / stride)?;
    let mut mappings = mappings.chunks_exact(12).peekable();
    let mut next = mappings.next().map(mapping).transpose()?;
    if next.map(|(first, _)| first) != Some(1) {
        return Err("MOV chunk mapping must start at chunk one".into());
    }

    let mut chunks = Vec::with_capacity(offsets.len() / stride);
    let mut frames = Vec::new();
    let mut samples_per_chunk = 0;
    let mut sample = 0_u32;
    for (index, offset) in offsets.chunks_exact(stride).enumerate() {
        let chunk_number = index as u32 + 1;
        if let Some((first, per_chunk)) = next
            && first == chunk_number
        {
            samples_per_chunk = per_chunk;
            next = mappings.next().map(mapping).transpose()?;
            if next.is_some_and(|(first, _)| first <= chunk_number) {
                return Err("MOV chunk mappings must be strictly increasing".into());
            }
        }
        let after = sample
            .checked_add(samples_per_chunk)
            .filter(|end| *end <= count)
            .ok_or("MOV chunk mapping exceeds the sample count")?;
        let offset = if stride == 4 {
            u64::from(u32_at(offset, 0)?)
        } else {
            u64_at(offset, 0)?
        };
        let start = usize::try_from(offset).map_err(|_| "MOV media offset is too large")?;
        let mut end = start;
        match codec {
            Codec::Jpeg(..) => {
                for index in sample..after {
                    let length = if fixed == 0 {
                        u32_at(sizes, 12 + index as usize * 4)?
                    } else {
                        fixed
                    };
                    if length == 0 {
                        return Err("empty MOV JPEG sample".into());
                    }
                    let stop = end
                        .checked_add(length as usize)
                        .ok_or("MOV sample offset overflows")?;
                    frames.push(end..stop);
                    end = stop;
                }
            }
            Codec::Pcm16(_) => {
                end = end
                    .checked_add(samples_per_chunk as usize * 4)
                    .ok_or("MOV audio offset overflows")?;
            }
        }
        if !known_media
            .iter()
            .any(|media| media.start <= start && end <= media.end)
        {
            return Err("MOV chunk is outside a local media payload".into());
        }
        chunks.push(start..end);
        sample = after;
    }
    if sample != count || next.is_some() {
        return Err("MOV chunk mapping does not cover the declared samples".into());
    }
    Ok((
        Samples {
            count,
            chunks,
            frames,
        },
        ticks,
    ))
}

fn timing(bytes: &[u8], count: u32) -> Result<u32, String> {
    let entries = table(bytes, 8, MAX_CHUNKS.min(count as usize))?;
    let mut samples = 0_u32;
    let ticks = u32_at(entries, 4)?;
    for entry in entries.chunks_exact(8) {
        let frames = u32_at(entry, 0)?;
        if frames == 0 || ticks == 0 || ticks != u32_at(entry, 4)? {
            return Err("MOV variable or zero sample duration is unsupported".into());
        }
        samples = samples
            .checked_add(frames)
            .ok_or("MOV sample timing count overflows")?;
    }
    if samples != count {
        return Err("MOV timing table does not match the sample count".into());
    }
    Ok(ticks)
}

fn mapping(bytes: &[u8]) -> Result<(u32, u32), String> {
    let (first, count) = (u32_at(bytes, 0)?, u32_at(bytes, 4)?);
    if first == 0 || count == 0 || u32_at(bytes, 8)? != 1 {
        return Err("invalid MOV chunk sample description mapping".into());
    }
    Ok((first, count))
}
