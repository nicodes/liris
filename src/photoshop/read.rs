use super::{BLEND_MODES, Bounds, MAGIC, MAX_LAYERS, PhotoshopFormat, Size, charge, packbits};
use crate::{Blend, Document, Layer, presentation::parse_name};

const TRUNCATED: &str = "truncated Photoshop document or invalid section length";

pub(super) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let (value, next) = self.0.split_at_checked(length).ok_or(TRUNCATED)?;
        self.0 = next;
        Ok(value)
    }

    pub(super) fn section(&mut self, length: usize) -> Result<Self, String> {
        self.take(length).map(Self)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().expect("fixed length"))
    }

    pub(super) fn u8(&mut self) -> Result<u8, String> {
        Ok(self.array::<1>()?[0])
    }

    pub(super) fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn i16(&mut self) -> Result<i16, String> {
        Ok(i16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    pub(super) fn size32(&mut self) -> Result<usize, String> {
        Ok(self.u32()? as usize)
    }

    fn size(&mut self, format: PhotoshopFormat) -> Result<usize, String> {
        if format == PhotoshopFormat::Psd {
            self.size32()
        } else {
            usize::try_from(u64::from_be_bytes(self.array()?))
                .map_err(|_| "Photoshop 64-bit section length exceeds the address space".into())
        }
    }

    fn section32(&mut self) -> Result<Self, String> {
        let length = self.size32()?;
        self.section(length)
    }

    fn padded_name(&mut self, alignment: usize) -> Result<&'a [u8], String> {
        let count = usize::from(self.u8()?);
        let text = self.take(count)?;
        self.take(padding(count + 1, alignment))?;
        Ok(text)
    }

    fn bounds(&mut self) -> Result<Bounds, String> {
        Ok(Bounds {
            top: self.i32()?,
            left: self.i32()?,
            bottom: self.i32()?,
            right: self.i32()?,
        })
    }

    fn finish(self, pad: usize) -> Result<(), String> {
        if self.0.len() > pad || self.0.iter().any(|&byte| byte != 0) {
            return Err("unexpected data after Photoshop section".into());
        }
        Ok(())
    }
}

fn padding(length: usize, alignment: usize) -> usize {
    (alignment - length % alignment) % alignment
}

pub(super) fn document(bytes: &[u8], format: PhotoshopFormat) -> Result<Document, String> {
    let mut data = Reader::new(bytes);
    if data.take(4)? != MAGIC || data.u16()? != format.version() {
        return Err(format!("Photoshop header does not match {format:?}"));
    }
    if data.take(6)? != [0; 6] {
        return Err("invalid reserved Photoshop header bytes".into());
    }
    let composite_channels = usize::from(data.u16()?);
    let height = data.u32()?;
    let width = data.u32()?;
    let size = Size::new(width, height)?;
    if data.u16()? != 8 || data.u16()? != 3 || !(3..=4).contains(&composite_channels) {
        return Err(
            "Photoshop import requires 8-bit RGB with three color channels and optional alpha"
                .into(),
        );
    }
    if !data.section32()?.is_empty() {
        return Err("unexpected Photoshop color mode data for RGB".into());
    }
    resources(data.section32()?)?;
    let layers_length = data.size(format)?;
    let mut document = Document::new(size.width, size.height)?;
    let mut layers = data.section(layers_length)?;
    let mut layer_count = 0;
    if !layers.is_empty() {
        let info_length = layers.size(format)?;
        let info = layers.section(info_length)?;
        if !info.is_empty() {
            layer_count = read_layers(info, format, &mut document)?;
        }
        if !layers.is_empty() {
            global_mask(layers.section32()?)?;
            let alternate = global_blocks(layers, format)?;
            if let Some(info) = alternate {
                if layer_count != 0 {
                    return Err("ambiguous Photoshop layer information sections".into());
                }
                layer_count = read_layers(info, format, &mut document)?;
            }
        }
    }
    if layer_count > 0 && composite_channels == 4 {
        return Err("Photoshop documents with separate alpha channels are unsupported".into());
    }
    if layer_count < 0 && composite_channels != 4 {
        return Err("Photoshop merged transparency requires a fourth channel".into());
    }
    // Evaluate the preview only to validate the encoded stream. Its pixels
    // are authoritative solely for an image with an empty layer stack.
    let composite = packbits::decode(&mut data, size, composite_channels, format)?;
    data.finish(0)?;
    if layer_count == 0 {
        let rgba = interleave(&composite, size, composite_channels);
        let raster = document
            .assets
            .add_layer_pixels(width, height, rgba, None)?;
        document.append(raster.into_layer("layer-1".into(), 0.0, 0.0))?;
    }
    document.selection = document.layers.last().map(|layer| layer.id.clone());
    document.validate()?;
    Ok(document)
}

fn global_mask(mut data: Reader<'_>) -> Result<(), String> {
    if data.is_empty() {
        return Ok(());
    }
    // The per-layer kind carries overlay display settings only. Its color
    // and opacity do not modify the saved pixel-mask channels.
    data.take(10)?;
    if data.u16()? > 100 || data.u8()? != 128 {
        return Err("unsupported Photoshop global mask settings".into());
    }
    data.finish(1)
}

fn resources(mut data: Reader<'_>) -> Result<(), String> {
    while !data.is_empty() {
        if data.take(4)? != b"8BIM" {
            return Err("unsupported Photoshop image resource signature".into());
        }
        let id = data.u16()?;
        data.padded_name(2)?;
        let length = data.size32()?;
        data.take(length)?;
        data.take(padding(length, 2))?;
        if length != 0 {
            match id {
                1039 => return Err("Photoshop embedded ICC color profiles are unsupported".into()),
                1006 | 1045 | 1053 | 1077 => {
                    return Err(
                        "Photoshop documents with separate alpha channels are unsupported".into(),
                    );
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Channel {
    id: i16,
    length: usize,
}

struct Mask {
    bounds: Bounds,
    background: u8,
    enabled: bool,
}

struct Record {
    bounds: Bounds,
    size: Size,
    channels: Vec<Channel>,
    name: Option<String>,
    opacity: u8,
    visible: bool,
    locked: bool,
    blend: Blend,
    mask: Option<Mask>,
}

fn read_layers(
    mut data: Reader<'_>,
    format: PhotoshopFormat,
    document: &mut Document,
) -> Result<i16, String> {
    let signed_count = data.i16()?;
    let count = usize::from(signed_count.unsigned_abs());
    if count > MAX_LAYERS {
        return Err(format!("Photoshop layer count exceeds {MAX_LAYERS}"));
    }
    let mut records = Vec::with_capacity(count);
    let mut pixels = 0;
    for index in 0..count {
        let record = Record::read(&mut data, format)
            .map_err(|error| format!("Photoshop layer {}: {error}", index + 1))?;
        charge(&mut pixels, record.size, record.mask.is_some())?;
        records.push(record);
    }
    for (index, record) in records.into_iter().enumerate() {
        let layer = record
            .into_layer(&mut data, format, document, index + 1)
            .map_err(|error| format!("Photoshop layer {}: {error}", index + 1))?;
        document.append(layer)?;
    }
    data.finish(3)?;
    Ok(signed_count)
}

impl Record {
    fn read(data: &mut Reader<'_>, format: PhotoshopFormat) -> Result<Self, String> {
        let bounds = data.bounds()?;
        let count = usize::from(data.u16()?);
        if !(3..=5).contains(&count) {
            return Err("expected RGB raster channels with optional alpha and pixel mask".into());
        }
        let mut channels = Vec::<Channel>::with_capacity(count);
        for _ in 0..count {
            let id = data.i16()?;
            let length = data.size(format)?;
            if !(-2..=2).contains(&id) || channels.iter().any(|channel| channel.id == id) {
                return Err(format!("unsupported or duplicate Photoshop channel {id}"));
            }
            if length < 2 {
                return Err("Photoshop channel has no compression header".into());
            }
            channels.push(Channel { id, length });
        }
        if !(0..=2).all(|id| channels.iter().any(|channel| channel.id == id)) {
            return Err("layer is missing RGB color channels".into());
        }
        if data.take(4)? != b"8BIM" {
            return Err("invalid Photoshop blend signature".into());
        }
        let key = data.array::<4>()?;
        let opacity = data.u8()?;
        if data.u8()? != 0 {
            return Err("Photoshop clipping layers are unsupported".into());
        }
        let flags = data.u8()?;
        if flags & !0x0b != 0 {
            return Err("unsupported Photoshop layer flags".into());
        }
        if data.u8()? != 0 {
            return Err("invalid Photoshop layer padding".into());
        }
        let mut extra = data.section32()?;
        let mask = layer_mask(extra.section32()?, bounds)?;
        if mask.is_some() != channels.iter().any(|channel| channel.id == -2) {
            return Err("Photoshop mask metadata and channels do not match".into());
        }
        let blend_ranges = extra.section32()?;
        if !blend_ranges.0.len().is_multiple_of(8)
            || blend_ranges
                .0
                .chunks_exact(8)
                .any(|range| range != [0, 0, 255, 255, 0, 0, 255, 255])
        {
            return Err("custom Photoshop blend ranges are unsupported".into());
        }
        let legacy_name = extra.padded_name(4)?;
        let options = layer_blocks(extra, format)?;
        let locked = options.protection.unwrap_or(false);
        if flags & 1 != 0 && !locked {
            return Err("Photoshop transparency-only locks are unsupported".into());
        }
        let name = parse_name(&options.name.unwrap_or_else(|| mac_roman(legacy_name)))?;
        let blend = BLEND_MODES
            .iter()
            .find_map(|&(code, blend)| (code == key).then_some(blend))
            .ok_or_else(|| {
                format!(
                    "unsupported Photoshop blend key {:?}",
                    String::from_utf8_lossy(&key)
                )
            })?;
        let size = bounds.size()?;
        Ok(Self {
            bounds,
            size,
            channels,
            name,
            opacity,
            visible: flags & 2 == 0,
            locked,
            blend,
            mask,
        })
    }

    fn into_layer(
        self,
        data: &mut Reader<'_>,
        format: PhotoshopFormat,
        document: &mut Document,
        number: usize,
    ) -> Result<Layer, String> {
        let mut rgba = vec![255; self.size.pixels() * 4];
        let mut native_mask = None;
        for Channel { id, length } in self.channels {
            let mut channel = data.section(length)?;
            if let Some(mask) = self.mask.as_ref().filter(|_| id == -2) {
                let size = mask.bounds.size()?;
                let pixels = packbits::decode(&mut channel, size, 1, format)?;
                let mut alpha = vec![mask.background; self.size.pixels()];
                let x = mask.bounds.left.abs_diff(self.bounds.left) as usize;
                let y = mask.bounds.top.abs_diff(self.bounds.top) as usize;
                for (row, source) in pixels.chunks_exact(size.width as usize).enumerate() {
                    let start = (row + y) * self.size.width as usize + x;
                    alpha[start..start + source.len()].copy_from_slice(source);
                }
                native_mask = Some((alpha, mask.enabled));
            } else {
                let axis = if id == -1 { 3 } else { id as usize };
                let pixels = packbits::decode(&mut channel, self.size, 1, format)?;
                for (pixel, value) in rgba.chunks_exact_mut(4).zip(pixels) {
                    pixel[axis] = value;
                }
            }
            channel.finish(0)?;
        }
        let raster = document.assets.add_layer_pixels(
            self.size.width,
            self.size.height,
            rgba,
            native_mask,
        )?;
        let mut layer = raster.into_layer(
            format!("layer-{number}"),
            f64::from(self.bounds.left),
            f64::from(self.bounds.top),
        );
        layer.name = self.name;
        layer.opacity = f64::from(self.opacity) / 255.0;
        layer.visible = self.visible;
        layer.locked = self.locked;
        layer.blend = self.blend;
        Ok(layer)
    }
}

fn layer_mask(mut data: Reader<'_>, layer: Bounds) -> Result<Option<Mask>, String> {
    if data.is_empty() {
        return Ok(None);
    }
    let mut bounds = data.bounds()?;
    let background = data.u8()?;
    let flags = data.u8()?;
    if !matches!(background, 0 | 255) || flags & !3 != 0 {
        return Err("unsupported Photoshop mask flags, density, or feather".into());
    }
    data.finish(2)?;
    if flags & 1 != 0 {
        bounds = bounds.shifted(layer)?;
    }
    bounds.size()?;
    if !layer.contains(bounds) {
        return Err("Photoshop mask extends outside the editable raster bounds".into());
    }
    Ok(Some(Mask {
        bounds,
        background,
        enabled: flags & 2 == 0,
    }))
}

// Photoshop uses 64-bit tagged-block lengths in PSB only for these keys.
fn wide_block(key: &[u8; 4]) -> bool {
    matches!(
        key,
        b"LMsk"
            | b"Lr16"
            | b"Lr32"
            | b"Layr"
            | b"Mt16"
            | b"Mt32"
            | b"Mtrn"
            | b"Alph"
            | b"FMsk"
            | b"lnk2"
            | b"lnk3"
            | b"lnkE"
            | b"FEid"
            | b"FXid"
            | b"PxSD"
    )
}

fn tagged_block<'a>(
    data: &mut Reader<'a>,
    format: PhotoshopFormat,
    alignment: usize,
) -> Result<([u8; 4], Reader<'a>), String> {
    let signature = data.array::<4>()?;
    if signature != *b"8BIM" && signature != *b"8B64" {
        return Err("invalid Photoshop tagged-block signature".into());
    }
    let key = data.array::<4>()?;
    let large = signature == *b"8B64" || format == PhotoshopFormat::Psb && wide_block(&key);
    let length = data.size(if large {
        PhotoshopFormat::Psb
    } else {
        PhotoshopFormat::Psd
    })?;
    let contents = data.section(length)?;
    // Layer blocks are padded to even byte counts and global blocks are
    // padded to four. Writers also occur that pad all blocks to four.
    let pad = padding(length, alignment);
    let extra = padding(length + pad, 4);
    data.take(pad)?;
    if extra != 0
        && data
            .0
            .get(..extra)
            .is_some_and(|bytes| bytes.iter().all(|&byte| byte == 0))
        && (data.0.len() == extra || data.0.get(extra..extra + 2) == Some(b"8B"))
    {
        data.take(extra)?;
    }
    Ok((key, contents))
}

#[derive(Default)]
struct LayerOptions {
    name: Option<String>,
    protection: Option<bool>,
}

fn layer_blocks(mut data: Reader<'_>, format: PhotoshopFormat) -> Result<LayerOptions, String> {
    let mut options = LayerOptions::default();
    while !data.is_empty() {
        let (key, mut contents) = tagged_block(&mut data, format, 2)?;
        match &key {
            b"luni" if options.name.is_none() => options.name = Some(unicode_name(contents)?),
            b"lyid" | b"lnsr" | b"lclr" | b"shmd" | b"lyvr" | b"fxrp" => {}
            b"lspf" if options.protection.is_none() => {
                let flags = contents.u32()?;
                let locked = flags & 0x8000_0000 != 0;
                if flags != 0 && (!locked || flags & !0x8000_0007 != 0) {
                    return Err("Photoshop partial layer locks are unsupported".into());
                }
                contents.finish(0)?;
                options.protection = Some(locked);
            }
            b"iOpa" if contents.u8()? == 255 => contents.finish(3)?,
            b"knko" if contents.u8()? == 0 => contents.finish(3)?,
            b"clbl" | b"infx" | b"tsly" | b"lmgm" | b"vmgm" => {}
            _ => return Err(unsupported_block(key)),
        }
    }
    Ok(options)
}

fn global_blocks(
    mut data: Reader<'_>,
    format: PhotoshopFormat,
) -> Result<Option<Reader<'_>>, String> {
    let mut layers = None;
    while !data.is_empty() {
        let (key, contents) = tagged_block(&mut data, format, 4)?;
        match &key {
            b"Layr" if layers.is_none() => layers = Some(contents),
            b"Mtrn" if contents.is_empty() => {}
            _ => return Err(unsupported_block(key)),
        }
    }
    Ok(layers)
}

fn unsupported_block(key: [u8; 4]) -> String {
    format!(
        "unsupported Photoshop layer feature {:?}",
        String::from_utf8_lossy(&key)
    )
}

fn unicode_name(mut data: Reader<'_>) -> Result<String, String> {
    let count = data.size32()?;
    if count > crate::MAX_DISPLAY_NAME_BYTES + 1 {
        return Err("Photoshop Unicode layer name exceeds the display name limit".into());
    }
    let mut utf16 = (0..count)
        .map(|_| data.u16())
        .collect::<Result<Vec<_>, _>>()?;
    while utf16.last() == Some(&0) {
        utf16.pop();
    }
    data.finish(3)?;
    String::from_utf16(&utf16).map_err(|_| "invalid UTF-16 Photoshop layer name".into())
}

fn interleave(planes: &[u8], size: Size, channels: usize) -> Vec<u8> {
    let mut rgba = vec![255; size.pixels() * 4];
    for (axis, plane) in planes
        .chunks_exact(size.pixels())
        .take(channels)
        .enumerate()
    {
        for (pixel, value) in rgba.chunks_exact_mut(4).zip(plane) {
            pixel[axis] = *value;
        }
    }
    if channels == 4 {
        // Photoshop's merged RGB is matted over white. Layer planes use
        // straight RGB and are copied separately in Record::into_layer.
        for pixel in rgba.chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            for value in &mut pixel[..3] {
                *value = if alpha == 0 {
                    0
                } else {
                    let unmatted = u32::from(*value).saturating_sub(255 - alpha) * 255;
                    ((unmatted + alpha / 2) / alpha).min(255) as u8
                };
            }
        }
    }
    rgba
}

fn mac_roman(bytes: &[u8]) -> String {
    const HIGH: [char; 128] = [
        '\u{c4}', '\u{c5}', '\u{c7}', '\u{c9}', '\u{d1}', '\u{d6}', '\u{dc}', '\u{e1}', '\u{e0}',
        '\u{e2}', '\u{e4}', '\u{e3}', '\u{e5}', '\u{e7}', '\u{e9}', '\u{e8}', '\u{ea}', '\u{eb}',
        '\u{ed}', '\u{ec}', '\u{ee}', '\u{ef}', '\u{f1}', '\u{f3}', '\u{f2}', '\u{f4}', '\u{f6}',
        '\u{f5}', '\u{fa}', '\u{f9}', '\u{fb}', '\u{fc}', '\u{2020}', '\u{b0}', '\u{a2}', '\u{a3}',
        '\u{a7}', '\u{2022}', '\u{b6}', '\u{df}', '\u{ae}', '\u{a9}', '\u{2122}', '\u{b4}',
        '\u{a8}', '\u{2260}', '\u{c6}', '\u{d8}', '\u{221e}', '\u{b1}', '\u{2264}', '\u{2265}',
        '\u{a5}', '\u{b5}', '\u{2202}', '\u{2211}', '\u{220f}', '\u{3c0}', '\u{222b}', '\u{aa}',
        '\u{ba}', '\u{3a9}', '\u{e6}', '\u{f8}', '\u{bf}', '\u{a1}', '\u{ac}', '\u{221a}',
        '\u{192}', '\u{2248}', '\u{2206}', '\u{ab}', '\u{bb}', '\u{2026}', '\u{a0}', '\u{c0}',
        '\u{c3}', '\u{d5}', '\u{152}', '\u{153}', '\u{2013}', '\u{2014}', '\u{201c}', '\u{201d}',
        '\u{2018}', '\u{2019}', '\u{f7}', '\u{25ca}', '\u{ff}', '\u{178}', '\u{2044}', '\u{20ac}',
        '\u{2039}', '\u{203a}', '\u{fb01}', '\u{fb02}', '\u{2021}', '\u{b7}', '\u{201a}',
        '\u{201e}', '\u{2030}', '\u{c2}', '\u{ca}', '\u{c1}', '\u{cb}', '\u{c8}', '\u{cd}',
        '\u{ce}', '\u{cf}', '\u{cc}', '\u{d3}', '\u{d4}', '\u{f8ff}', '\u{d2}', '\u{da}', '\u{db}',
        '\u{d9}', '\u{131}', '\u{2c6}', '\u{2dc}', '\u{af}', '\u{2d8}', '\u{2d9}', '\u{2da}',
        '\u{b8}', '\u{2dd}', '\u{2db}', '\u{2c7}',
    ];
    bytes
        .iter()
        .map(|&byte| {
            if byte < 128 {
                char::from(byte)
            } else {
                HIGH[usize::from(byte - 128)]
            }
        })
        .collect()
}
