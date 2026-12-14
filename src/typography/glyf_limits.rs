use skrifa::{
    FontRef, Tag,
    raw::{TableProvider, tables::loca::Loca},
};

const MAX_GLYPH_COMPONENT_DEPTH: usize = 16;
const MAX_GLYPH_WORK: usize = 16_384;

#[derive(Clone, Copy)]
enum Visited {
    New,
    Pending,
    Done { work: usize, depth: usize },
}

impl Visited {
    fn cost(&mut self) -> Result<Option<(usize, usize)>, String> {
        match *self {
            Self::Done { work, depth } => Ok(Some((work, depth))),
            Self::Pending => Err("font contains a cyclic composite glyph".into()),
            Self::New => {
                *self = Self::Pending;
                Ok(None)
            }
        }
    }
}

pub(super) fn validate(face: &FontRef<'_>) -> Result<Vec<usize>, String> {
    let count = face
        .maxp()
        .map_err(|_| "font has no valid glyph count")?
        .num_glyphs();
    let head = face.head().map_err(|_| "font has no valid head table")?;
    let location_format = head.index_to_loc_format();
    if !(16..=16_384).contains(&head.units_per_em()) {
        return Err("font has an invalid units-per-em value".into());
    }
    if count == 0 || !matches!(location_format, 0 | 1) {
        return Err("font has invalid glyph locations".into());
    }
    let metrics = face
        .hmtx()
        .map_err(|_| "font has no valid horizontal metrics")?;
    if metrics.h_metrics().is_empty()
        || metrics.h_metrics().len() + metrics.left_side_bearings().len() < usize::from(count)
    {
        return Err("font has incomplete horizontal metrics".into());
    }
    let loca = face
        .loca(location_format == 1)
        .map_err(|_| "font has invalid glyph locations")?;
    let glyf = face
        .table_data(Tag::new(b"glyf"))
        .ok_or("font has no TrueType outline table")?
        .as_bytes();
    if loca.len() != usize::from(count)
        || !loca.all_offsets_are_ascending()
        || loca
            .get_raw(usize::from(count))
            .is_none_or(|end| end as usize > glyf.len())
    {
        return Err("font has an invalid glyph location table".into());
    }
    let mut visited = vec![Visited::New; count as usize];
    for glyph in 0..count {
        inspect(glyf, &loca, &mut visited, glyph, 0)?;
    }
    visited
        .into_iter()
        .map(|item| match item {
            Visited::Done { work, .. } => Ok(work),
            _ => Err("font glyph could not be validated".into()),
        })
        .collect()
}

fn word(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or("font has a truncated glyph program")?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn inspect(
    glyf: &[u8],
    loca: &Loca<'_>,
    visited: &mut [Visited],
    glyph: u16,
    stack: usize,
) -> Result<(usize, usize), String> {
    if stack >= MAX_GLYPH_COMPONENT_DEPTH {
        return Err("font composite glyph nesting exceeds the limit".into());
    }
    let index = usize::from(glyph);
    if let Some(cost) = visited
        .get_mut(index)
        .ok_or("composite refers to an unknown glyph")?
        .cost()?
    {
        return Ok(cost);
    }
    let mut work = 1;
    let mut depth = 1;
    let start = loca
        .get_raw(index)
        .ok_or("font is missing a glyph offset")? as usize;
    let end = loca
        .get_raw(index + 1)
        .ok_or("font is missing a glyph offset")? as usize;
    if start != end {
        let data = glyf
            .get(start..end)
            .ok_or("font has an out-of-range glyph location")?;
        let contours = word(data, 0)? as i16;
        let bbox = [
            word(data, 2)? as i16,
            word(data, 4)? as i16,
            word(data, 6)? as i16,
            word(data, 8)? as i16,
        ];
        if bbox[2].checked_sub(bbox[0]).is_none_or(|width| width < 0)
            || bbox[3].checked_sub(bbox[1]).is_none_or(|height| height < 0)
        {
            return Err("font has invalid glyph bounds".into());
        }
        if contours > 0 {
            let points = usize::from(word(data, 8 + contours as usize * 2)?) + 1;
            work += points + contours as usize;
        } else if contours < 0 {
            let mut cursor = 10;
            loop {
                let flags = word(data, cursor)?;
                let component = word(data, cursor + 2)?;
                if flags & 2 == 0 {
                    return Err("point-attached composite font glyphs are unsupported".into());
                }
                let args = if flags & 1 == 0 { 2 } else { 4 };
                let matrix = if flags & 0x80 != 0 {
                    8
                } else if flags & 0x40 != 0 {
                    4
                } else if flags & 8 != 0 {
                    2
                } else {
                    0
                };
                cursor += 4 + args + matrix;
                if cursor > data.len() {
                    return Err("font has a truncated composite glyph".into());
                }
                let (child_work, child_depth) = inspect(glyf, loca, visited, component, stack + 1)?;
                work += child_work;
                depth = depth.max(child_depth + 1);
                if work > MAX_GLYPH_WORK || depth > MAX_GLYPH_COMPONENT_DEPTH {
                    return Err("font composite glyph exceeds the outline work limit".into());
                }
                if flags & 0x20 == 0 {
                    break;
                }
            }
        }
    }
    if work > MAX_GLYPH_WORK {
        return Err("font glyph exceeds the outline work limit".into());
    }
    visited[index] = Visited::Done { work, depth };
    Ok((work, depth))
}
