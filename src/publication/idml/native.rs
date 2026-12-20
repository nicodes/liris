//! Bounded text and rectangular page recovery from active, typed INDD objects.

mod index;

use std::collections::{BTreeMap, BTreeSet};

use index::{Index, NativeResult, float_at, u16_at, u32_at};
use serde::Serialize;

use super::{Frame, Layout, Margins, PT_PER_MM, Page, Rect, Side, Story};
use crate::publication::story::MAX_STORY_CHARS;

const BAD: &str = "Native InDesign document references, text encoding, or page geometry exceed the verified recovery profile. Export IDML for editable opening.";
const DOCUMENT: u32 = 0x0e01;
const SPREAD: u32 = 0x0501;
const PAGE: u32 = 0x050f;
const STORY: u32 = 0x0201;
const STORY_FLOW: u32 = 0x0228;
const TEXT_ORDER: u32 = 0x0234;
const TEXT_BLOCK: u32 = 0xca18;
const INNER_FRAME: u32 = 0x0227;
const FRAME_BOUNDARY: u32 = 0x0263;
const FRAME: u32 = 0x6201;
const SPREAD_LAYER: u32 = 0x0301;
const MAX_TEXT: usize = 96 * 1024;

#[derive(Debug, Serialize)]
pub struct NativeInDesignProvenance {
    pub profile: &'static str,
    pub object_map_page: u32,
    pub stories: Vec<NativeInDesignStory>,
}

#[derive(Debug, Serialize)]
pub struct NativeInDesignStory {
    pub source_uid: u32,
    pub source_utf16_units: usize,
    pub editable_parts: usize,
    pub replaced_layout_markers: usize,
    pub source_frame_uids: Vec<u32>,
    pub recovered_frames: Vec<NativeInDesignFrame>,
}

#[derive(Debug, Serialize)]
pub struct NativeInDesignFrame {
    pub source_uid: u32,
    pub page: usize,
    pub x_mm: f64,
    pub y_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
}

struct NativePage {
    uid: u32,
    spread: u32,
    number: usize,
    bounds: Rect,
}

pub(super) fn recover(bytes: &[u8]) -> NativeResult<(Layout, NativeInDesignProvenance)> {
    let (index, object_map_page) = Index::open(bytes)?;
    let document = index.object(1, DOCUMENT)?;
    let spreads = list(component(&document, 0x501)?, 64)?;
    let source_stories = list(component(&document, 0x222)?, 32)?;
    if spreads.is_empty() || source_stories.is_empty() {
        return Err(BAD);
    }

    let pages = read_pages(&index, &spreads)?;
    let first = pages.first().ok_or(BAD)?;
    let width = first.bounds.w;
    let height = first.bounds.h;
    if !(25.0..=420.0).contains(&(width / PT_PER_MM))
        || !(25.0..=420.0).contains(&(height / PT_PER_MM))
        || pages
            .iter()
            .any(|page| !approx(page.bounds.w, width) || !approx(page.bounds.h, height))
    {
        return Err(BAD);
    }
    let facing = pages
        .windows(2)
        .any(|pair| pair[0].spread == pair[1].spread);
    let side = if facing && first.bounds.x < -width / 2.0 {
        Side::Left
    } else {
        Side::Right
    };
    let warnings = BTreeSet::from([
        "Native recovery preserves verified page sizes, text, and supported rectangular frame positions. Artwork, parent placements, fonts, margins, and paragraph formatting are omitted.".into(),
        "Native control markers are shown as object replacement characters when their meaning is unsupported. The native source stays read-only.".into(),
    ]);
    let mut model = Layout {
        width,
        height,
        facing,
        side,
        start: 1,
        margins: Margins {
            top: 0.0,
            bottom: 0.0,
            inside: 0.0,
            outside: 0.0,
        },
        parents: Vec::new(),
        pages: pages
            .iter()
            .map(|page| Page {
                id: page_id(page.uid),
                name: format!("Page {}", page.number),
                parent: None,
                margins: None,
            })
            .collect(),
        styles: Vec::new(),
        stories: Vec::new(),
        frames: Vec::new(),
        art: Vec::new(),
        warnings,
        recovered: true,
        linked_assets: Vec::new(),
    };
    let mut provenance = NativeInDesignProvenance {
        profile: "CS6 little-endian saved object map",
        object_map_page,
        stories: Vec::new(),
    };
    let mut attached = BTreeSet::new();
    let mut total = 0;
    for uid in source_stories {
        let text = read_story(&index, uid)?;
        total += text.value.len();
        if total > MAX_TEXT {
            return Err(BAD);
        }
        let mut retained = Vec::new();
        let mut order = Vec::new();
        for &inner in &text.frames {
            if !attached.insert(inner) {
                return Err(BAD);
            }
            if let Ok((frame, source)) = read_frame(&index, inner, text.flow, &pages) {
                order.push(frame.id.clone());
                model.frames.push(frame);
                retained.push(source);
            } else {
                model.warnings.insert("Unsupported or parent frames are left unplaced. Their stories remain editable.".into());
            }
        }
        let parts = append_story(&mut model, uid, &text.value, order)?;
        provenance.stories.push(NativeInDesignStory {
            source_uid: uid,
            source_utf16_units: text.units,
            editable_parts: parts,
            replaced_layout_markers: text.markers,
            source_frame_uids: text.frames,
            recovered_frames: retained,
        });
    }
    if model.stories.len() > 32 || model.frames.len() > 96 {
        return Err(BAD);
    }
    Ok((model, provenance))
}

fn page_id(uid: u32) -> String {
    format!("native-page-{uid}")
}

fn read_pages(index: &Index<'_>, spreads: &[u32]) -> NativeResult<Vec<NativePage>> {
    let mut pages = Vec::new();
    for &spread in spreads {
        let spread_object = index.object(spread, SPREAD)?;
        // A spread translation moves pages and frames together on the pasteboard.
        translation(component(&spread_object, 0x56e)?)?;
        let mut current = Vec::new();
        for uid in index.of_kind(PAGE) {
            let object = index.object(uid, PAGE)?;
            let parent = component(&object, 0x15b)?;
            if u32_at(parent, 0)? != spread {
                continue;
            }
            let bounds = component(&object, 0x5dd)?;
            let [x, y, right, bottom] = [
                float_at(bounds, 0)?,
                float_at(bounds, 8)?,
                float_at(bounds, 16)?,
                float_at(bounds, 24)?,
            ];
            let [dx, dy] = translation(component(&object, 0x5cc)?)?;
            current.push(NativePage {
                uid,
                spread,
                number: 0,
                bounds: Rect {
                    x: x + dx,
                    y: y + dy,
                    w: right - x,
                    h: bottom - y,
                },
            });
        }
        current.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        if !(1..=2).contains(&current.len())
            || current.windows(2).any(|pair| {
                pair[0].bounds.x + pair[0].bounds.w > pair[1].bounds.x + 0.0001
                    || !approx(pair[0].bounds.y, pair[1].bounds.y)
            })
        {
            return Err(BAD);
        }
        for mut page in current {
            page.number = pages.len() + 1;
            pages.push(page);
        }
    }
    if pages.len() > 64 {
        return Err(BAD);
    }
    Ok(pages)
}

struct StoryText {
    value: String,
    units: usize,
    markers: usize,
    flow: u32,
    frames: Vec<u32>,
}

fn read_story(index: &Index<'_>, uid: u32) -> NativeResult<StoryText> {
    let object = index.object(uid, STORY)?;
    let descriptor = component(&object, 0x223)?;
    let units = u32_at(descriptor, 0)? as usize;
    if units > MAX_TEXT {
        return Err(BAD);
    }
    let streams = u16_at(descriptor, 4)? as usize;
    let components = 6 + 4 * streams;
    let references = u32_at(descriptor, components)? as usize;
    if references > 64 {
        return Err(BAD);
    }
    let begin = components + 4;
    let end = begin + references * 4;
    let mut text_order = None;
    for part in descriptor.get(begin..end).ok_or(BAD)?.chunks_exact(4) {
        let part = u32_at(part, 0)?;
        if index.kind(part) == Some(TEXT_ORDER) && text_order.replace(part).is_some() {
            return Err(BAD);
        }
    }
    let text_order = text_order.ok_or(BAD)?;
    let flow = u32_at(descriptor, end)?;
    let thread = index.object(flow, STORY_FLOW)?;
    let frames = component(&thread, 0x205)?;
    if u32_at(frames, 0)? != uid {
        return Err(BAD);
    }
    let frames = list(&frames[4..], 96)?;
    let order = index.object(text_order, TEXT_ORDER)?;
    let ownership = component(&order, 0x210)?;
    if u32_at(ownership, 4)? != uid {
        return Err(BAD);
    }
    let order = component(&order, 0x261)?;
    let count = u16_at(order, 0)? as usize;
    if count == 0 || count > 256 || order.len() != 2 + count * 8 {
        return Err(BAD);
    }
    let mut text = StoryText {
        value: String::new(),
        units,
        markers: 0,
        flow,
        frames,
    };
    let mut read_units = 0;
    let mut seen = BTreeSet::new();
    for entry in order[2..].chunks_exact(8) {
        let declared = u32_at(entry, 0)? as usize;
        let block_id = u32_at(entry, 4)?;
        if !seen.insert(block_id) {
            return Err(BAD);
        }
        let block = index.object(block_id, TEXT_BLOCK)?;
        let body = component(&block, 0x262)?;
        if u32_at(body, 0)? != 0x202 || u32_at(body, 4)? != text_order {
            return Err(BAD);
        }
        let length = decode_text(body, &mut text)?;
        if length != declared {
            return Err(BAD);
        }
        read_units += length;
    }
    if read_units != units {
        return Err(BAD);
    }
    Ok(text)
}

fn decode_text(data: &[u8], story: &mut StoryText) -> NativeResult<usize> {
    let blocks = u16_at(data, 8)? as usize;
    if !(1..=512).contains(&blocks) {
        return Err(BAD);
    }
    let mut input = data.get(10..).ok_or(BAD)?;
    let mut total = 0;
    for _ in 0..blocks {
        let size = u32_at(input, 0)? as usize;
        let count = u32_at(input, 4)? as usize;
        if size < 4 {
            return Err(BAD);
        }
        let end = 4_usize.checked_add(size).ok_or(BAD)?;
        let mut runs = input.get(8..end).ok_or(BAD)?;
        input = input.get(end..).ok_or(BAD)?;
        let mut units = 0;
        while !runs.is_empty() {
            let tag = u16_at(runs, 0)?;
            let count = usize::from(tag & 0x3fff);
            let mode = tag >> 14;
            let length = match mode {
                1 => count,
                2 => 2 * count,
                _ => return Err(BAD),
            };
            let content = runs.get(2..2 + length).ok_or(BAD)?;
            runs = &runs[2 + length..];
            if mode == 1 {
                for &byte in content {
                    if byte >= 128 && byte != 0xa9 {
                        return Err(BAD);
                    }
                    append_char(story, char::from(byte));
                }
            } else {
                let codepoints = content
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
                for value in char::decode_utf16(codepoints) {
                    append_char(story, value.map_err(|_| BAD)?);
                }
            }
            units += count;
        }
        if units != count || story.value.len() > MAX_TEXT {
            return Err(BAD);
        }
        total += units;
    }
    Ok(total)
}

fn append_char(story: &mut StoryText, value: char) {
    let value = match value {
        '\r' => '\n',
        '\n' => '\u{2028}',
        '\t' => '\t',
        value if value.is_control() || matches!(value, '\u{fffc}' | '\u{fffe}' | '\u{ffff}') => {
            story.markers += 1;
            '\u{fffc}'
        }
        value => value,
    };
    story.value.push(value);
}

fn append_story(
    model: &mut Layout,
    uid: u32,
    mut text: &str,
    mut order: Vec<String>,
) -> NativeResult<usize> {
    let mut index = 0;
    loop {
        let limit = text
            .char_indices()
            .nth(MAX_STORY_CHARS)
            .map(|(limit, _)| limit);
        let end = limit.map_or(text.len(), |limit| {
            text[..limit]
                .rfind('\n')
                .filter(|boundary| *boundary > limit / 2)
                .map_or(limit, |boundary| boundary + 1)
        });
        let (piece, remaining) = text.split_at(end);
        index += 1;
        model.stories.push(Story {
            id: format!("native-story-{uid}-{index}"),
            name: if index == 1 {
                format!("Story {uid}")
            } else {
                format!("Story {uid} (part {index})")
            },
            text: piece.to_owned(),
            style: String::new(),
            paragraph_styles: BTreeMap::new(),
            runs: Vec::new(),
            order: std::mem::take(&mut order),
            tables: Vec::new(),
        });
        if remaining.is_empty() {
            break;
        }
        text = remaining;
        if model.stories.len() >= 32 {
            return Err(BAD);
        }
    }
    if index > 1 {
        model.warnings.insert("Long native stories are split into editable parts. Only the first part retains the verified frame order.".into());
    }
    Ok(index)
}

fn read_frame(
    index: &Index<'_>,
    inner: u32,
    flow: u32,
    pages: &[NativePage],
) -> NativeResult<(Frame, NativeInDesignFrame)> {
    let object = index.object(inner, INNER_FRAME)?;
    if u32_at(component(&object, 0x220)?, 0)? != flow {
        return Err(BAD);
    }
    let inner_tree = component(&object, 0x15b)?;
    let boundary_id = u32_at(inner_tree, 4)?;
    let boundary = index.object(boundary_id, FRAME_BOUNDARY)?;
    let boundary_tree = component(&boundary, 0x15b)?;
    if !list(boundary_tree.get(8..).ok_or(BAD)?, 96)?.contains(&inner) {
        return Err(BAD);
    }
    let top_id = u32_at(boundary_tree, 4)?;
    let top = index.object(top_id, FRAME)?;
    let top_tree = component(&top, 0x15b)?;
    let spread = u32_at(top_tree, 0)?;
    let layer = index.object(u32_at(top_tree, 4)?, SPREAD_LAYER)?;
    let layer_tree = component(&layer, 0x303)?;
    if u32_at(layer_tree, 0)? != spread
        || u32_at(layer_tree, 4)? != spread
        || !list(layer_tree.get(8..).ok_or(BAD)?, 256)?.contains(&top_id)
        || translation(component(&layer, 0x151)?)? != [0.0, 0.0]
    {
        return Err(BAD);
    }
    if u32_at(inner_tree, 0)? != spread
        || u32_at(boundary_tree, 0)? != spread
        || !list(top_tree.get(8..).ok_or(BAD)?, 96)?.contains(&boundary_id)
    {
        return Err(BAD);
    }
    let [dx, dy] = translation(component(&top, 0x151)?)?;
    let path = component(&top, 0x162b)?;
    if path.len() != 90 || u32_at(path, 0)? != 1 || u32_at(path, 4)? != 4 {
        return Err(BAD);
    }
    let mut points = Vec::new();
    for i in 0..4 {
        let pos = 8 + i * 20;
        if u32_at(path, pos)? != 2 {
            return Err(BAD);
        }
        points.push((float_at(path, pos + 4)?, float_at(path, pos + 12)?));
    }
    let x = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let y = points.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let right = points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let bottom = points.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    if right - x < PT_PER_MM
        || bottom - y < PT_PER_MM
        || ![(x, y), (x, bottom), (right, y), (right, bottom)]
            .iter()
            .all(|(x, y)| {
                points
                    .iter()
                    .any(|(px, py)| approx(*x, *px) && approx(*y, *py))
            })
    {
        return Err(BAD);
    }
    let page = pages
        .iter()
        .filter(|page| page.spread == spread)
        .find(|page| {
            let page = &page.bounds;
            x + dx >= page.x - 0.0001
                && y + dy >= page.y - 0.0001
                && right + dx <= page.x + page.w + 0.0001
                && bottom + dy <= page.y + page.h + 0.0001
        })
        .ok_or(BAD)?;
    let local_x = (x + dx - page.bounds.x).max(0.0);
    let local_y = (y + dy - page.bounds.y).max(0.0);
    let rect = Rect {
        x: local_x,
        y: local_y,
        w: (right - x).min(page.bounds.w - local_x),
        h: (bottom - y).min(page.bounds.h - local_y),
    };
    let frame = Frame {
        id: format!("native-frame-{inner}"),
        name: format!("Frame {top_id}"),
        page: page_id(page.uid),
        rect,
        padding: 0.0,
        first_baseline: None,
        column_count: 1,
        column_gutter: 0.0,
    };
    let source = NativeInDesignFrame {
        source_uid: top_id,
        page: page.number,
        x_mm: rect.x / PT_PER_MM,
        y_mm: rect.y / PT_PER_MM,
        width_mm: rect.w / PT_PER_MM,
        height_mm: rect.h / PT_PER_MM,
    };
    Ok((frame, source))
}

fn component(mut object: &[u8], key: u32) -> NativeResult<&[u8]> {
    while object.len() >= 8 {
        let kind = u32_at(object, 0)?;
        let size = u32_at(object, 4)? as usize;
        let end = 8_usize.checked_add(size).ok_or(BAD)?;
        let body = object.get(8..end).ok_or(BAD)?;
        if kind == key {
            return Ok(body);
        }
        object = &object[end..];
    }
    Err(BAD)
}

fn list(bytes: &[u8], maximum: usize) -> NativeResult<Vec<u32>> {
    let count = u32_at(bytes, 0)? as usize;
    if count > maximum {
        return Err(BAD);
    }
    let values = bytes
        .get(4..4 + count * 4)
        .ok_or(BAD)?
        .chunks_exact(4)
        .map(|bytes| u32_at(bytes, 0))
        .collect::<NativeResult<Vec<_>>>()?;
    let unique: BTreeSet<_> = values.iter().copied().collect();
    if unique.len() != count || unique.contains(&0) {
        return Err(BAD);
    }
    Ok(values)
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.0001
}
fn translation(bytes: &[u8]) -> NativeResult<[f64; 2]> {
    if bytes.len() != 48
        || ![1.0, 0.0, 0.0, 1.0]
            .iter()
            .enumerate()
            .all(|(i, value)| float_at(bytes, 8 * i).is_ok_and(|actual| approx(actual, *value)))
    {
        return Err(BAD);
    }
    Ok([float_at(bytes, 32)?, float_at(bytes, 40)?])
}
