//! Reads the big-endian Egg project container and its XML chunk representation.
use std::{borrow::Cow, collections::BTreeMap};

use roxmltree::{Document, Node as Xml, ParsingOptions};
use serde_json::json;

use super::{
    Composition, EditableLayer, MAX_COMPOSITIONS, MAX_DIMENSION, MAX_KEYS, MAX_LAYERS, clean_name,
    frame, near,
};

const MAX_NODES: usize = 65_536;
const MAX_DEPTH: usize = 32;

struct Chunk<'a> {
    tag: [u8; 4],
    data: Cow<'a, [u8]>,
    children: Vec<Chunk<'a>>,
}

impl<'a> Chunk<'a> {
    fn child(&self, tag: &[u8; 4]) -> Option<&Self> {
        self.children.iter().find(|child| &child.tag == tag)
    }

    fn required(&self, tag: &[u8; 4]) -> Result<&Self, String> {
        self.child(tag)
            .ok_or_else(|| format!("AEP is missing {} data", String::from_utf8_lossy(tag)))
    }

    fn named(&self, tag: [u8; 4]) -> impl Iterator<Item = &Self> {
        self.children.iter().filter(move |child| child.tag == tag)
    }

    fn property(&self, name: &[u8]) -> Option<&Self> {
        self.children.windows(2).find_map(|pair| {
            let marker = &pair[0];
            (marker.tag == *b"tdmn" && terminated(&marker.data) == name).then_some(&pair[1])
        })
    }

    fn name(&self, fallback: &str) -> String {
        self.child(b"Utf8")
            .and_then(|chunk| std::str::from_utf8(terminated(&chunk.data)).ok())
            .map_or_else(|| fallback.into(), |name| clean_name(name, fallback))
    }
}

fn terminated(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or_default()
}

pub(super) fn binary(bytes: &[u8]) -> Result<Vec<Composition>, String> {
    if !bytes.starts_with(b"RIFX") || bytes.get(8..12) != Some(b"Egg!") {
        return Err("AEP must use a big-endian RIFX Egg! project container".into());
    }
    let size = u32_at(bytes, 4)? as usize;
    let end = 8usize
        .checked_add(size)
        .ok_or("AEP container size overflow")?;
    let chunks = bytes
        .get(12..end)
        .ok_or("truncated AEP project container")?;
    // XMP is optional and never evaluated or copied to the project.
    let outside = &bytes[end..];
    if !outside.is_empty() && !outside.starts_with(b"<?xpacket") {
        return Err("unexpected data after the AEP project container".into());
    }
    let mut remaining = MAX_NODES;
    parse(&binary_chunks(chunks, 0, &mut remaining)?)
}

fn spend(depth: usize, remaining: &mut usize) -> Result<(), String> {
    if depth > MAX_DEPTH || *remaining == 0 {
        return Err("animation container exceeds its chunk count or nesting limit".into());
    }
    *remaining -= 1;
    Ok(())
}

fn binary_chunks<'a>(
    mut bytes: &'a [u8],
    depth: usize,
    remaining: &mut usize,
) -> Result<Vec<Chunk<'a>>, String> {
    let mut chunks = Vec::new();
    while !bytes.is_empty() {
        spend(depth, remaining)?;
        let tag = bytes_at::<4>(bytes, 0)?;
        let size = u32_at(bytes, 4)? as usize;
        let data = bytes
            .get(8..)
            .and_then(|rest| rest.get(..size))
            .ok_or("truncated AEP chunk")?;
        let rest = &bytes[8 + size..];
        bytes = if size.is_multiple_of(2) {
            rest
        } else {
            rest.strip_prefix(&[0]).ok_or("invalid AEP chunk padding")?
        };
        if tag == *b"LIST" {
            let tag = bytes_at::<4>(data, 0)?;
            chunks.push(Chunk {
                tag,
                data: Cow::Borrowed(&[]),
                children: binary_chunks(&data[4..], depth + 1, remaining)?,
            });
        } else {
            chunks.push(Chunk {
                tag,
                data: Cow::Borrowed(data),
                children: Vec::new(),
            });
        }
    }
    Ok(chunks)
}

pub(super) fn xml(bytes: &[u8]) -> Result<Vec<Composition>, String> {
    let input = std::str::from_utf8(bytes).map_err(|_| "AEPX must be UTF-8 XML")?;
    let xml = Document::parse_with_options(
        input,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 2 * MAX_NODES as u32,
            ..ParsingOptions::default()
        },
    )
    .map_err(|error| format!("invalid AEPX XML: {error}"))?;
    let root = xml.root_element();
    if root.has_tag_name("AfterEffectsProject") && root.tag_name().namespace().is_none() {
        let mut remaining = MAX_NODES;
        parse(&xml_chunks(root, 0, &mut remaining)?)
    } else {
        Err("AEPX root must be AfterEffectsProject".into())
    }
}

fn xml_chunks<'a>(
    parent: Xml<'a, 'a>,
    depth: usize,
    remaining: &mut usize,
) -> Result<Vec<Chunk<'a>>, String> {
    let mut chunks = Vec::new();
    for node in parent.children().filter(Xml::is_element) {
        spend(depth, remaining)?;
        let name = node.tag_name().name();
        // The four-character Pin and XMP list types contain an XML-illegal trailing space.
        let mut tag = [b' '; 4];
        if node.tag_name().namespace().is_none() && !name.is_empty() && name.len() <= 4 {
            tag[..name.len()].copy_from_slice(name.as_bytes());
        }
        let children = xml_chunks(node, depth + 1, remaining)?;
        let data = if let Some(hex) = node.attribute("bdata") {
            if !children.is_empty() || !hex.len().is_multiple_of(2) {
                return Err("invalid AEPX binary chunk".into());
            }
            let nibble = |digit: u8| match digit {
                b'0'..=b'9' => Ok(digit - b'0'),
                b'a'..=b'f' => Ok(digit - b'a' + 10),
                b'A'..=b'F' => Ok(digit - b'A' + 10),
                _ => Err("invalid AEPX hexadecimal data"),
            };
            Cow::Owned(
                hex.as_bytes()
                    .chunks_exact(2)
                    .map(|pair| Ok(nibble(pair[0])? * 16 + nibble(pair[1])?))
                    .collect::<Result<Vec<u8>, &str>>()?,
            )
        } else if matches!(&tag, b"Utf8" | b"tdmn") {
            Cow::Borrowed(node.text().unwrap_or_default().as_bytes())
        } else {
            Cow::Borrowed([].as_slice())
        };
        chunks.push(Chunk {
            tag,
            data,
            children,
        });
    }
    Ok(chunks)
}

fn items<'node, 'data>(list: &'node [Chunk<'data>], result: &mut Vec<&'node Chunk<'data>>) {
    for node in list {
        if node.tag == *b"Item" {
            result.push(node);
        }
        if matches!(&node.tag, b"Fold" | b"Sfdr" | b"Item") {
            items(&node.children, result);
        }
    }
}

struct Solid {
    size: [f64; 2],
    fill: String,
}

fn parse(root: &[Chunk<'_>]) -> Result<Vec<Composition>, String> {
    let mut candidates = Vec::new();
    items(root, &mut candidates);
    let mut compositions = Vec::new();
    let mut solids = BTreeMap::new();
    let mut comp_ids = std::collections::HashSet::new();
    for item in candidates {
        let data = &item.required(b"idta")?.data;
        let id = u32_at(data, 16)?;
        match u16_at(data, 0)? {
            4 => {
                if compositions.len() == MAX_COMPOSITIONS || !comp_ids.insert(id) {
                    return Err("AEP has too many compositions or duplicate composition IDs".into());
                }
                compositions.push((item, id));
            }
            7 => {
                let Some(pin) = item.child(b"Pin ").or_else(|| {
                    item.children
                        .iter()
                        .find(|node| node.child(b"sspc").is_some())
                }) else {
                    continue;
                };
                let Some(spec) = pin.child(b"sspc") else {
                    continue;
                };
                if spec.data.get(22..26) != Some(b"Soli") {
                    continue;
                }
                let options = &pin.required(b"opti")?.data;
                if !options.starts_with(b"Soli") {
                    return Err("unrecognized AEP solid options".into());
                }
                let [w, h] = [u16_at(&spec.data, 32)?, u16_at(&spec.data, 36)?];
                if w == 0 || h == 0 || u32::from(w.max(h)) > MAX_DIMENSION {
                    return Err("AEP solid dimensions are outside the supported range".into());
                }
                let fill = if near(f64::from(f32_at(options, 10)?), 1.0) {
                    let [r, g, b] = [
                        f32_at(options, 14)?,
                        f32_at(options, 18)?,
                        f32_at(options, 22)?,
                    ];
                    if ![r, g, b].iter().all(|v| (0.0..=1.0).contains(v)) {
                        return Err("AEP solid color is outside the supported RGB range".into());
                    }
                    format!(
                        "#{:02x}{:02x}{:02x}",
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8
                    )
                } else {
                    continue;
                };
                if solids
                    .insert(
                        id,
                        Solid {
                            size: [f64::from(w), f64::from(h)],
                            fill,
                        },
                    )
                    .is_some()
                {
                    return Err("duplicate AEP solid source ID".into());
                }
            }
            _ => {}
        }
    }
    compositions
        .into_iter()
        .map(|(item, id)| composition(item, id, &solids))
        .collect()
}

fn composition(
    item: &Chunk<'_>,
    id: u32,
    solids: &BTreeMap<u32, Solid>,
) -> Result<Composition, String> {
    let data = &item.required(b"cdta")?.data;
    let ticks_per_frame = f64::from(u32_at(data, 4)?);
    let ticks_per_second = f64::from(u32_at(data, 8)?);
    let fps = ticks_per_second / ticks_per_frame;
    let duration = time_frame(data, 44, fps, "AEP composition duration")?;
    let width = u32::from(u16_at(data, 140)?);
    let height = u32::from(u16_at(data, 142)?);
    let mut comp = Composition {
        id: id.to_string(),
        name: item.name("Composition"),
        width,
        height,
        fps,
        frames: duration,
        source_layers: 0,
        losses: Vec::new(),
        layers: Vec::new(),
    };
    comp.validate()?;
    if u32_at(data, 144)? != u32_at(data, 148)? {
        comp.losses
            .push("Composition pixel aspect ratio will be normalized to square pixels".into());
    }
    if u32_at(data, 164)? != 0 {
        comp.losses
            .push("Composition display start time will be reset to zero".into());
    }
    if bytes_at::<3>(data, 52)? != [0; 3] {
        comp.losses
            .push("Composition viewer background color will be omitted".into());
    }
    for layer in item.named(*b"Layr") {
        comp.source_layers += 1;
        if comp.source_layers > MAX_LAYERS {
            return Err(format!("AEP composition exceeds {MAX_LAYERS} layers"));
        }
        let record = &layer.required(b"ldta")?.data;
        let name = layer.name("Layer");
        let source = u32_at(record, 40)?;
        let Some(solid) = solids.get(&source) else {
            comp.losses.push(format!(
                "Layer {name:?} omitted: its source is not an editable 2D solid"
            ));
            continue;
        };
        match solid_layer(
            layer,
            record,
            solid,
            &comp,
            ticks_per_frame,
            ticks_per_second,
        )? {
            Ok(layer) => comp.layers.push(layer),
            Err(reason) => comp
                .losses
                .push(format!("Layer {name:?} omitted: {reason}")),
        }
    }
    Ok(comp)
}

fn solid_layer(
    node: &Chunk<'_>,
    record: &[u8],
    solid: &Solid,
    comp: &Composition,
    ticks_per_frame: f64,
    ticks_per_second: f64,
) -> Result<Result<EditableLayer, String>, String> {
    let flags = u16_at(record, 38)?;
    if flags & !1 != 6
        || u16_at(record, 96)? != 0
        || u16_at(record, 98)? != 2
        || u32_at(record, 4)? != 0x0002_0000
        || u32_at(record, 12)? != 0
        || !near(f64::from(u32_at(record, 16)?), ticks_per_second)
        || u32_at(record, 8)? != 1
    {
        return Ok(Err("non-default switches, blend, parent or timing".into()));
    }
    let start = time_frame(record, 20, comp.fps, "AEP layer in point")?;
    let end = time_frame(record, 28, comp.fps, "AEP layer out point")?.min(comp.frames);
    if start >= end {
        return Ok(Err("empty visible time range".into()));
    }
    let group = node.required(b"tdgp")?;
    if layer_features(group) {
        return Ok(Err(
            "effects, expressions, masks, styles, markers or unsupported transforms".into(),
        ));
    }
    let transform = group
        .property(b"ADBE Transform Group")
        .ok_or("AEP layer lacks a transform group")?;
    let [w, h] = solid.size;
    let mut layer =
        EditableLayer::rectangle(node.name("Solid"), w, h, solid.fill.clone(), [start, end]);
    layer.visible = flags & 1 != 0;
    let anchor = static_channels(transform.property(b"ADBE Anchor Point"), [0.5, 0.5, 0.0])?;
    let scale = static_channels(transform.property(b"ADBE Scale"), [1.0; 3])?;
    let rotation = static_channels(transform.property(b"ADBE Rotate Z"), [0.0])?;
    let (Some(anchor), Some(scale), Some(rotation)) = (anchor, scale, rotation) else {
        return Ok(Err("animated anchor, scale or rotation".into()));
    };
    if !near(anchor[2], 0.0) || !near(scale[2], 1.0) {
        return Ok(Err("non-2D transform".into()));
    }
    let ax = anchor[0] * w;
    let ay = anchor[1] * h;
    for (property, value) in [
        ("anchor_x", ax),
        ("anchor_y", ay),
        ("scale_x", scale[0]),
        ("scale_y", scale[1]),
        ("rotation", rotation[0]),
    ] {
        layer.key(0, property, value, None);
    }
    let position = channels(
        transform.property(b"ADBE Position"),
        [
            f64::from(comp.width) / 2.0,
            f64::from(comp.height) / 2.0,
            0.0,
        ],
        128,
        56,
        ticks_per_frame,
        comp.frames,
    )?;
    let opacity = channels(
        transform.property(b"ADBE Opacity"),
        [1.0],
        48,
        8,
        ticks_per_frame,
        comp.frames,
    )?;
    let (Some(position), Some(opacity)) = (position, opacity) else {
        return Ok(Err(
            "unsupported interpolation, off-timeline keys or separated motion axes".into(),
        ));
    };
    let position_animated = position.len() > 1;
    for (frame, [x, y, z], hold) in position {
        if !near(z, 0.0) {
            return Ok(Err("3D position".into()));
        }
        if position_animated {
            let hold = hold.then(|| json!("hold"));
            layer.key(frame, "x", x - ax, hold.as_ref());
            layer.key(frame, "y", y - ay, hold.as_ref());
        } else {
            layer.origin = [x - ax, y - ay];
        }
    }
    let opacity_animated = opacity.len() > 1;
    for (frame, [value], hold) in opacity {
        if !(0.0..=1.0).contains(&value) {
            return Ok(Err("opacity outside its editable range".into()));
        }
        if opacity_animated {
            layer.key(
                frame,
                "opacity",
                value,
                hold.then(|| json!("hold")).as_ref(),
            );
        } else {
            layer.opacity = value;
        }
    }
    Ok(Ok(layer))
}

fn layer_features(group: &Chunk<'_>) -> bool {
    group.children.windows(2).any(|pair| {
        let [name, value] = [&pair[0], &pair[1]];
        if name.tag != *b"tdmn" {
            return false;
        }
        match terminated(&name.data) {
            b"ADBE Effect Parade" | b"ADBE Mask Parade" => {
                value.children.windows(2).any(|entries| {
                    entries[0].tag == *b"tdmn" && terminated(&entries[0].data) != b"ADBE Group End"
                })
            }
            b"ADBE Time Remapping" => value.child(b"list").is_some(),
            b"ADBE Transform Group" => {
                value.children.windows(2).any(|pair| {
                    pair[0].tag == *b"tdmn"
                        && !matches!(
                            terminated(&pair[0].data),
                            b"ADBE Position"
                                | b"ADBE Anchor Point"
                                | b"ADBE Scale"
                                | b"ADBE Rotate Z"
                                | b"ADBE Opacity"
                                | b"ADBE Envir Appear in Reflect"
                                | b"ADBE Group End"
                        )
                        && has_active_data(&pair[1])
                }) || value.children.iter().any(has_expression)
            }
            b"ADBE Layer Styles" => value.children.iter().any(|child| {
                child.tag == *b"tdgp" && child.children.iter().any(|entry| entry.tag == *b"tdbs")
            }),
            b"ADBE Group End" => false,
            _ => has_active_data(value),
        }
    })
}

fn has_active_data(node: &Chunk<'_>) -> bool {
    match &node.tag {
        b"list" => node.child(b"ldat").is_some(),
        b"cdat" => node.data.iter().any(|&byte| byte != 0),
        b"Utf8" | b"tdsn" | b"tdmn" => false,
        _ => has_expression(node) || node.children.iter().any(has_active_data),
    }
}

fn has_expression(node: &Chunk<'_>) -> bool {
    matches!(&node.tag, b"tdex" | b"expr")
        || (node.tag == *b"tdbs"
            && node
                .child(b"Utf8")
                .is_some_and(|source| !source.data.is_empty()))
        || node.children.iter().any(has_expression)
}

fn static_channels<const N: usize>(
    property: Option<&Chunk<'_>>,
    default: [f64; N],
) -> Result<Option<[f64; N]>, String> {
    let Some(property) = property else {
        return Ok(Some(default));
    };
    if property.child(b"list").is_some() {
        return Ok(None);
    }
    read_channels(&property.required(b"cdat")?.data, 0).map(Some)
}

type Keys<const N: usize> = Vec<(u32, [f64; N], bool)>;

fn channels<const N: usize>(
    property: Option<&Chunk<'_>>,
    default: [f64; N],
    stride: usize,
    offset: usize,
    ticks_per_frame: f64,
    frames: u32,
) -> Result<Option<Keys<N>>, String> {
    let Some(property) = property else {
        return Ok(Some(vec![(0, default, false)]));
    };
    let Some(list) = property.child(b"list") else {
        return Ok(Some(vec![(
            0,
            read_channels(&property.required(b"cdat")?.data, 0)?,
            false,
        )]));
    };
    let data = &list.required(b"ldat")?.data;
    let header = &list.required(b"lhd3")?.data;
    let count = u32_at(header, 8)? as usize;
    if count == 0
        || count > MAX_KEYS
        || u32_at(header, 16)? as usize != stride
        || data.len() != count * stride
    {
        return Err("AEP key list size is invalid or exceeds the key limit".into());
    }
    let mut result = Vec::with_capacity(count);
    for record in data.chunks_exact(stride) {
        let flags = bytes_at::<2>(record, 4)?;
        let key_frame = f64::from(i32_at(record, 0)?) / ticks_per_frame;
        let Ok(key_frame) = frame(key_frame, "AEP key") else {
            return Ok(None);
        };
        if key_frame >= frames
            || result
                .last()
                .is_some_and(|(previous, _, _)| *previous >= key_frame)
        {
            return Ok(None);
        }
        if flags != [1, 1] && flags != [3, 3] {
            return Ok(None);
        }
        result.push((key_frame, read_channels(record, offset)?, flags == [3, 3]));
    }
    if stride == 128 {
        for (index, (before, after)) in result.iter().zip(result.iter().skip(1)).enumerate() {
            if before.2 {
                continue;
            }
            let a = &data[index * stride..(index + 1) * stride];
            let b = &data[(index + 1) * stride..(index + 2) * stride];
            let outgoing = read_channels::<3>(a, 104)?;
            let incoming = read_channels::<3>(b, 80)?;
            if !(outgoing
                .iter()
                .chain(&incoming)
                .all(|value| near(*value, 0.0))
                || (0..3).all(|i| {
                    let step = (after.1[i] - before.1[i]) / 6.0;
                    near(outgoing[i], step) && near(incoming[i], -step)
                }))
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(result))
}

fn read_channels<const N: usize>(data: &[u8], offset: usize) -> Result<[f64; N], String> {
    let mut values = [0.0; N];
    for (index, value) in values.iter_mut().enumerate() {
        *value = f64::from_be_bytes(bytes_at(data, offset + index * 8)?);
        if !value.is_finite() || value.abs() > 1e7 {
            return Err("AEP channel contains non-finite or extreme values".into());
        }
    }
    Ok(values)
}

fn time_frame(data: &[u8], offset: usize, fps: f64, context: &str) -> Result<u32, String> {
    let ticks = f64::from(i32_at(data, offset)?);
    let units_per_second = f64::from(u32_at(data, offset + 4)?);
    frame(ticks * fps / units_per_second, context)
}

fn bytes_at<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N], String> {
    data.get(offset..offset + N)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| "truncated AEP record".into())
}
fn u16_at(data: &[u8], offset: usize) -> Result<u16, String> {
    Ok(u16::from_be_bytes(bytes_at(data, offset)?))
}
fn u32_at(data: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_be_bytes(bytes_at(data, offset)?))
}
fn i32_at(data: &[u8], offset: usize) -> Result<i32, String> {
    Ok(i32::from_be_bytes(bytes_at(data, offset)?))
}
fn f32_at(data: &[u8], offset: usize) -> Result<f32, String> {
    Ok(f32::from_be_bytes(bytes_at(data, offset)?))
}
