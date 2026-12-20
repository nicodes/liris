use std::{collections::HashSet, io::Cursor};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Deck, Document, Slide,
    artwork::{HEIGHT, WIDTH},
    validate_id,
};

mod chart;
pub(super) mod table;
use super::render::Ink;
use resvg::tiny_skia::{Color, Path};
use table::Table;

pub(in crate::docs::slides) struct ObjectArt {
    pub(in crate::docs::slides) shapes: Vec<(Path, Color)>,
    pub(in crate::docs::slides) text: Vec<Ink>,
}

pub const IMAGE_MAX_BYTES: usize = 4 * 1024 * 1024;
const DECK_IMAGE_MAX_BYTES: usize = 12 * 1024 * 1024;
pub(super) const FRAME_COUNT: usize = 32;
pub(super) const DECK_FRAME_COUNT: usize = 512;
const IMAGE_PIXELS: u64 = 8 * 1024 * 1024;
pub(super) const SLIDE_PIXELS: u64 = 16 * 1024 * 1024;
pub(super) const DECK_PIXELS: u64 = 128 * 1024 * 1024;
const CHART_CATEGORIES: usize = 48;
const CHART_SERIES: usize = 8;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Object {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) bounds: [f32; 4],
    pub(super) content: Content,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum Content {
    Image {
        image: Picture,
        #[serde(default)]
        crop: [f32; 4],
    },
    Chart {
        chart: Chart,
    },
    Rectangle {
        fill: String,
    },
    Table {
        table: Table,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(in crate::docs::slides) enum ImageKind {
    Png,
    Jpeg,
}

impl ImageKind {
    pub(super) const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }

    pub(super) const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::slides) struct Picture {
    kind: ImageKind,
    size: [u32; 2],
    data: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ChartKind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Legend {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
    None,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Chart {
    #[serde(default)]
    pub(super) kind: ChartKind,
    #[serde(default)]
    pub(super) title: String,
    pub(super) categories: Vec<String>,
    pub(super) series: Vec<Series>,
    #[serde(default)]
    pub(super) legend: Legend,
    #[serde(default = "with_gridlines")]
    pub(super) gridlines: bool,
    #[serde(default)]
    pub(super) data_labels: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Series {
    pub(super) name: String,
    pub(super) values: Vec<Option<f64>>,
}

fn with_gridlines() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum MediaEdit {
    PlaceImage {
        slide: String,
        id: String,
        name: String,
        bounds: Option<[f32; 4]>,
        data: String,
    },
    ReplaceImage {
        slide: String,
        id: String,
        data: String,
    },
    SetChart {
        slide: String,
        id: String,
        name: Option<String>,
        bounds: Option<[f32; 4]>,
        chart: Chart,
    },
    AddTable {
        slide: String,
        id: String,
        name: String,
        bounds: [f32; 4],
        rows: usize,
        columns: usize,
        #[serde(default)]
        changes: Vec<table::TableChange>,
    },
    SetTable {
        slide: String,
        id: String,
        changes: Vec<table::TableChange>,
    },
    SetObject {
        slide: String,
        id: String,
        name: Option<String>,
        bounds: Option<[f32; 4]>,
        crop: Option<[f32; 4]>,
    },
    MoveObject {
        slide: String,
        id: String,
        index: usize,
    },
    RemoveObject {
        slide: String,
        id: String,
    },
}

impl Picture {
    pub(super) fn encoded_len(&self) -> usize {
        self.data.len()
    }

    pub(super) fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (kind, size) = image_info(bytes)?;
        let picture = Self {
            kind,
            size,
            data: STANDARD.encode(bytes),
        };
        picture.decode(bytes)?;
        Ok(picture)
    }

    pub(super) fn encoded(&self) -> Result<Vec<u8>, String> {
        if self.data.len() > (IMAGE_MAX_BYTES.div_ceil(3) * 4) {
            return Err("slide picture exceeds the 4 MiB limit".into());
        }
        let bytes = STANDARD
            .decode(&self.data)
            .map_err(|_| "invalid base64 slide picture")?;
        if image_info(&bytes)? != (self.kind, self.size) {
            return Err("slide picture dimensions or format disagree with its asset".into());
        }
        Ok(bytes)
    }

    pub(super) fn kind(&self) -> ImageKind {
        self.kind
    }

    pub(super) fn size(&self) -> [u32; 2] {
        self.size
    }

    pub(super) fn decode(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let pixels = match self.kind {
            ImageKind::Png => crate::raster::decode_rgba(bytes, false)?.2,
            ImageKind::Jpeg => {
                image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg)
                    .decode()
                    .map_err(|error| format!("invalid slide JPEG: {error}"))?
                    .to_rgba8()
                    .into_raw()
            }
        };
        if pixels.len() as u64 != 4 * image_pixels(self.size) {
            return Err("slide picture has inconsistent decoded dimensions".into());
        }
        Ok(pixels)
    }

    fn at_center(&self) -> [f32; 4] {
        let [w, h] = self.size.map(|v| v as f32);
        let scale = 0.75_f32.min(WIDTH as f32 / w).min(HEIGHT as f32 / h);
        let (w, h) = (w * scale, h * scale);
        [(WIDTH as f32 - w) / 2.0, (HEIGHT as f32 - h) / 2.0, w, h]
    }
}

pub(super) fn image_info(bytes: &[u8]) -> Result<(ImageKind, [u32; 2]), String> {
    if bytes.len() > IMAGE_MAX_BYTES {
        return Err("slide picture exceeds the 4 MiB limit".into());
    }
    let (kind, size) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.get(8..16) != Some(b"\0\0\0\rIHDR") || bytes.len() < 33 {
            return Err("invalid slide PNG header".into());
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().expect("PNG width"));
        let height = u32::from_be_bytes(bytes[20..24].try_into().expect("PNG height"));
        (ImageKind::Png, [width, height])
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        let (width, height) =
            image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg)
                .into_dimensions()
                .map_err(|error| format!("invalid slide JPEG header: {error}"))?;
        (ImageKind::Jpeg, [width, height])
    } else {
        return Err("slide pictures support PNG and JPEG".into());
    };
    if image_pixels(size) == 0
        || image_pixels(size) > IMAGE_PIXELS
        || size.iter().any(|v| *v > 8192)
    {
        return Err("slide picture dimensions exceed 8192 pixels per side or 8 megapixels".into());
    }
    Ok((kind, size))
}

pub(super) fn image_pixels([width, height]: [u32; 2]) -> u64 {
    u64::from(width) * u64::from(height)
}

pub(super) fn rectangle_color(fill: &str) -> Result<resvg::tiny_skia::Color, String> {
    let digits = fill
        .strip_prefix('#')
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Rectangle fill requires six RGB hex digits")?;
    let value = u32::from_str_radix(digits, 16).map_err(|_| "Invalid rectangle fill")?;
    Ok(resvg::tiny_skia::Color::from_rgba8(
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
        255,
    ))
}

impl Object {
    pub(super) fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.id.len() > 64 {
            return Err("slide object IDs have at most 64 bytes".into());
        }
        validate_label(&self.name, 256, "slide object name")?;
        validate_bounds(self.bounds)?;
        match &self.content {
            Content::Image { image, crop } => {
                image.encoded()?;
                validate_crop(*crop)
            }
            Content::Chart { chart } => chart.validate(),
            Content::Rectangle { fill } => rectangle_color(fill).map(|_| ()),
            Content::Table { table } => table.validate(self.bounds),
        }
    }

    fn view(&self) -> Value {
        let content = match &self.content {
            Content::Image { image, crop } => json!({
                "kind":"image", "format":image.kind().extension(), "size":image.size(), "crop":crop
            }),
            Content::Chart { chart } => json!({ "kind":"chart", "chart":chart }),
            Content::Rectangle { fill } => json!({"kind":"rectangle","fill":fill}),
            Content::Table { table } => json!({"kind":"table","table":table}),
        };
        json!({"id":self.id,"name":self.name,"bounds":self.bounds,"content":content})
    }
}

impl Chart {
    pub(super) fn validate(&self) -> Result<(), String> {
        validate_label(&self.title, 256, "chart title")?;
        if !(1..=CHART_CATEGORIES).contains(&self.categories.len())
            || !(1..=CHART_SERIES).contains(&self.series.len())
        {
            return Err("slide charts require 1–48 categories and 1–8 series".into());
        }
        for label in &self.categories {
            validate_label(label, 128, "chart category")?;
        }
        for series in &self.series {
            validate_label(&series.name, 128, "series name")?;
            if series.values.len() != self.categories.len()
                || series
                    .values
                    .iter()
                    .flatten()
                    .any(|v| !v.is_finite() || v.abs() > 1e100)
            {
                return Err("each chart series requires one finite number or null per category (magnitude at most 1e100)".into());
            }
        }
        Ok(())
    }
}

fn validate_label(value: &str, max: usize, label: &str) -> Result<(), String> {
    if value.len() > max
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
    {
        return Err(format!(
            "{label} requires at most {max} printable UTF-8 bytes"
        ));
    }
    Ok(())
}

pub(super) fn validate_bounds([x, y, w, h]: [f32; 4]) -> Result<(), String> {
    if ![x, y, w, h].into_iter().all(f32::is_finite)
        || x < 0.0
        || y < 0.0
        || w < 0.5
        || h < 0.5
        || x + w > WIDTH as f32
        || y + h > HEIGHT as f32
    {
        return Err("slide object bounds must fit on the 960 × 540 point slide, with width and height at least 0.5 points".into());
    }
    Ok(())
}

fn validate_crop([left, top, right, bottom]: [f32; 4]) -> Result<(), String> {
    if ![left, top, right, bottom]
        .into_iter()
        .all(|v| (0.0..1.0).contains(&v))
        || left + right > 0.999
        || top + bottom > 0.999
    {
        return Err("picture crop accepts left, top, right and bottom fractions with at least 0.1% remaining on each axis".into());
    }
    Ok(())
}

pub(super) fn validate_slide(slide: &Slide) -> Result<(), String> {
    if slide.objects.len() > FRAME_COUNT {
        return Err("slides support up to 32 pictures and charts per slide".into());
    }
    let mut ids = HashSet::new();
    let mut pixels = 0;
    for object in &slide.objects {
        if !ids.insert(object.id.as_str()) {
            return Err(format!("duplicate slide object ID {:?}", object.id));
        }
        object.validate()?;
        if let Content::Image { image, .. } = &object.content {
            pixels += image_pixels(image.size);
            if pixels > SLIDE_PIXELS {
                return Err("slide pictures exceed the combined 16 megapixel budget".into());
            }
        }
    }
    Ok(())
}

impl Deck {
    pub(super) fn validate_media(&self) -> Result<(), String> {
        let mut count = 0;
        let mut bytes = 0;
        let mut pixels = 0;
        for object in self.slides.iter().flat_map(|slide| &slide.objects) {
            count += 1;
            if let Content::Image { image, .. } = &object.content {
                bytes += image.data.len();
                pixels += image_pixels(image.size);
            }
            if count > DECK_FRAME_COUNT
                || bytes > DECK_IMAGE_MAX_BYTES.div_ceil(3) * 4
                || pixels > DECK_PIXELS
            {
                return Err(
                    "deck media exceeds 512 objects, 12 MiB of embedded pictures or 128 megapixels"
                        .into(),
                );
            }
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn edit_slide_media(&mut self, edit: MediaEdit) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let target = match &edit {
            MediaEdit::PlaceImage { slide, .. }
            | MediaEdit::ReplaceImage { slide, .. }
            | MediaEdit::SetChart { slide, .. }
            | MediaEdit::AddTable { slide, .. }
            | MediaEdit::SetTable { slide, .. }
            | MediaEdit::SetObject { slide, .. }
            | MediaEdit::MoveObject { slide, .. }
            | MediaEdit::RemoveObject { slide, .. } => slide,
        };
        let index = deck.index(target)?;
        let slide = &mut deck.slides[index];
        match edit {
            MediaEdit::PlaceImage {
                id,
                name,
                bounds,
                data,
                ..
            } => {
                if slide.objects.iter().any(|item| item.id == id) {
                    return Err("slide object ID already exists".into());
                }
                let image = decode_input(&data)?;
                slide.objects.push(Object {
                    id,
                    name,
                    bounds: bounds.unwrap_or_else(|| image.at_center()),
                    content: Content::Image {
                        image,
                        crop: [0.0; 4],
                    },
                });
            }
            MediaEdit::ReplaceImage { id, data, .. } => {
                let index = object_index(slide, &id)?;
                let object = &mut slide.objects[index];
                let Content::Image { image, .. } = &mut object.content else {
                    return Err("selected slide object is not a picture".into());
                };
                *image = decode_input(&data)?;
            }
            MediaEdit::SetChart {
                id,
                name,
                bounds,
                chart,
                ..
            } => {
                if let Some(object) = slide.objects.iter_mut().find(|object| object.id == id) {
                    let Content::Chart { chart: previous } = &mut object.content else {
                        return Err("selected slide object is not a chart".into());
                    };
                    *previous = chart;
                    if let Some(name) = name {
                        object.name = name;
                    }
                    if let Some(bounds) = bounds {
                        object.bounds = bounds;
                    }
                } else {
                    slide.objects.push(Object {
                        id,
                        name: name.unwrap_or_else(|| chart.title.clone()),
                        bounds: bounds.unwrap_or([144.0, 81.0, 672.0, 378.0]),
                        content: Content::Chart { chart },
                    });
                }
            }
            MediaEdit::AddTable {
                id,
                name,
                mut bounds,
                rows,
                columns,
                changes,
                ..
            } => {
                if slide.objects.iter().any(|item| item.id == id) {
                    return Err("slide object ID already exists".into());
                }
                let mut table = Table::new(rows, columns, bounds)?;
                if !changes.is_empty() {
                    table.edit(&mut bounds, changes)?;
                }
                slide.objects.push(Object {
                    id,
                    name,
                    bounds,
                    content: Content::Table { table },
                });
            }
            MediaEdit::SetTable { id, changes, .. } => {
                let index = object_index(slide, &id)?;
                let object = &mut slide.objects[index];
                let Content::Table { table } = &mut object.content else {
                    return Err("selected slide object is not a table".into());
                };
                table.edit(&mut object.bounds, changes)?;
            }
            MediaEdit::SetObject {
                id,
                name,
                bounds,
                crop,
                ..
            } => {
                let index = object_index(slide, &id)?;
                let object = &mut slide.objects[index];
                if let Some(name) = name {
                    object.name = name;
                }
                if let Some(bounds) = bounds {
                    if let Content::Table { table } = &mut object.content {
                        table.resize_frame(object.bounds, bounds)?;
                    }
                    object.bounds = bounds;
                }
                if let Some(crop) = crop {
                    let Content::Image { crop: before, .. } = &mut object.content else {
                        return Err("crop requires a slide picture".into());
                    };
                    *before = crop;
                }
            }
            MediaEdit::MoveObject { id, index, .. } => {
                if index >= slide.objects.len() {
                    return Err("slide object index is outside its stack".into());
                }
                let previous = object_index(slide, &id)?;
                let object = slide.objects.remove(previous);
                slide.objects.insert(index, object);
            }
            MediaEdit::RemoveObject { id, .. } => {
                let index = object_index(slide, &id)?;
                slide.objects.remove(index);
                slide.playback.effects.retain(|effect| effect.object != id);
                slide.links.retain(|link| !matches!(&link.target, super::links::Target::Shape { object } if *object == id));
            }
        }
        validate_slide(slide)?;
        deck.validate_media()
    }

    /// Inspects editable slide pictures and charts without exposing image bytes.
    pub fn read_slide_media(&self, id: &str) -> Result<Value, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(id)?];
        Ok(json!({
            "slide":id,"size":[WIDTH,HEIGHT],"objects":slide.objects.iter().map(Object::view).collect::<Vec<_>>()
        }))
    }
}

impl Document {
    /// Reads one slide table with its point tracks and editable cells.
    pub fn read_slide_table(&self, slide: &str, id: &str) -> Result<Value, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(slide)?];
        let object = &slide.objects[object_index(slide, id)?];
        if !matches!(&object.content, Content::Table { .. }) {
            return Err("selected slide object is not a table".into());
        }
        Ok(json!({"slide":slide.id,"size":[WIDTH,HEIGHT],"object":object.view()}))
    }
}

fn object_index(slide: &Slide, id: &str) -> Result<usize, String> {
    validate_id(id)?;
    slide
        .objects
        .iter()
        .position(|item| item.id == id)
        .ok_or_else(|| format!("unknown slide object {id:?}"))
}

fn decode_input(data: &str) -> Result<Picture, String> {
    if data.len() > IMAGE_MAX_BYTES.div_ceil(3) * 4 {
        return Err("slide picture exceeds the 4 MiB limit".into());
    }
    let decoded = STANDARD
        .decode(data)
        .map_err(|_| "invalid base64 slide picture")?;
    Picture::from_bytes(&decoded)
}

pub(super) fn object_art(object: &Object) -> Result<ObjectArt, String> {
    match &object.content {
        Content::Chart { chart } => chart::render(chart, object.bounds),
        Content::Table { table } => table.art(object.bounds),
        _ => unreachable!("only vector objects have shape and text artwork"),
    }
}

pub(super) fn paint(
    object: &Object,
    dst: &mut resvg::tiny_skia::Pixmap,
    scale: f32,
) -> Result<(), String> {
    use resvg::tiny_skia::{
        FillRule, FilterQuality, IntSize, Paint, Pattern, Pixmap, Rect, SpreadMode, Transform,
    };

    let transform = Transform::from_scale(scale, scale);
    match &object.content {
        Content::Image { image, crop } => {
            let [width, height] = image.size();
            let rgba = image.decode(&image.encoded()?)?;
            let mut data = rgba;
            for pixel in data.chunks_exact_mut(4) {
                let alpha = u16::from(pixel[3]);
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
                }
            }
            let source = IntSize::from_wh(width, height)
                .and_then(|size| Pixmap::from_vec(data, size))
                .ok_or("cannot prepare slide picture pixels")?;
            let [x, y, w, h] = object.bounds;
            let [u, v, a, b] = image_frame(object.bounds, *crop);
            let projection =
                Transform::from_row(a / width as f32, 0.0, 0.0, b / height as f32, u, v);
            let shader = Pattern::new(
                source.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                1.0,
                projection,
            );
            let paint = Paint {
                shader,
                ..Paint::default()
            };
            let rect = Rect::from_xywh(x, y, w, h).ok_or("invalid slide picture frame")?;
            dst.fill_rect(rect, &paint, transform, None);
        }
        Content::Rectangle { fill } => {
            let [x, y, w, h] = object.bounds;
            let rect = Rect::from_xywh(x, y, w, h).ok_or("invalid slide rectangle")?;
            let mut paint = Paint::default();
            paint.set_color(rectangle_color(fill)?);
            dst.fill_rect(rect, &paint, transform, None);
        }
        Content::Chart { .. } | Content::Table { .. } => {
            let art = object_art(object)?;
            for (path, color) in art.shapes {
                let mut paint = Paint::default();
                paint.set_color(color);
                dst.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
            for ink in art.text {
                let Some(path) = &ink.text.path else {
                    continue;
                };
                let mut paint = Paint::default();
                paint.set_color(ink.color);
                dst.fill_path(
                    path,
                    &paint,
                    FillRule::Winding,
                    Transform::from_row(scale, 0.0, 0.0, scale, ink.x * scale, ink.y * scale),
                    None,
                );
            }
        }
    }
    Ok(())
}

pub(super) fn image_frame([x, y, w, h]: [f32; 4], [l, t, r, b]: [f32; 4]) -> [f32; 4] {
    let width = w / (1.0 - l - r);
    let height = h / (1.0 - t - b);
    [x - width * l, y - height * t, width, height]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PowerPointFormat, SlideImageFormat, SlidePdfOptions};
    use resvg::tiny_skia::Pixmap;

    fn fixture() -> Document {
        let mut doc = Document::new_docs().unwrap();
        let mut rgba = vec![0; 4 * 8 * 4];
        for (x, pixel) in rgba.chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(if x % 8 < 4 {
                &[211, 40, 57, 255]
            } else {
                &[21, 164, 103, 255]
            });
        }
        let bytes = crate::png_render::encode_png(8, 4, rgba).unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"ridge","layout":"blank"}),
            json!({"op":"edit_slide_media","edit":{"kind":"place-image","slide":"ridge","id":"picture","name":"Ridge photo","bounds":[40,70,160,80],"data":STANDARD.encode(&bytes)}}),
            json!({"op":"edit_slide_media","edit":{"kind":"set-chart","slide":"ridge","id":"chart","name":"Visits","bounds":[250,80,600,340],"chart":{"kind":"column","title":"Visits","categories":["Mar","Apr","May"],"series":[{"name":"North","values":[12,null,-2]},{"name":"South","values":[9,11,15]}]}}}),
        ]).unwrap();
        doc
    }

    #[test]
    fn slide_media_crop_is_nondestructive_and_applies_to_the_original_picture() {
        let mut doc = fixture();
        let point = |doc: &Document| {
            Pixmap::decode_png(&doc.render_slide("ridge", 1, SlideImageFormat::Png).unwrap())
                .unwrap()
                .pixel(85, 85)
                .unwrap()
                .red()
        };
        assert_eq!(point(&doc), 211);
        doc.edit(&[json!({"op":"edit_slide_media","edit":{"kind":"set-object","slide":"ridge","id":"picture","crop":[0.5,0,0,0]}})]).unwrap();
        assert_eq!(point(&doc), 21);
        let exported = doc.export_slides_pdf(SlidePdfOptions::default()).unwrap();
        let stream = String::from_utf8_lossy(&exported);
        assert!(stream.contains("/Subtype /Image"));
        assert!(stream.contains("40.00000 70.00000 160.00000 80.00000 re W n"));
        let before = doc.read_slide_media("ridge").unwrap();
        assert!(doc.edit(&[json!({"op":"edit_slide_media","edit":{"kind":"set-object","slide":"ridge","id":"picture","crop":[0.7,0,0.4,0]}})]).is_err());
        assert_eq!(doc.read_slide_media("ridge").unwrap(), before);
        assert!(
            doc.inspect()["docs"]["deck"]["slides"][0]
                .get("objects")
                .is_none()
        );
    }

    #[test]
    fn slide_media_exchange_keeps_chart_blanks_and_picture_data_in_real_parts() {
        let doc = fixture();
        for kind in [
            PowerPointFormat::Presentation,
            PowerPointFormat::Template,
            PowerPointFormat::Show,
        ] {
            let file = doc.export_powerpoint(false, kind).unwrap();
            assert_eq!(file, doc.export_powerpoint(false, kind).unwrap());
            let mut archive = zip::ZipArchive::new(Cursor::new(&file)).unwrap();
            assert!(archive.by_name("ppt/embeddings/chart-data1.xlsx").is_ok());
            assert!(archive.by_name("ppt/media/slide-image1.png").is_ok());
            let restored = Document::from_pptx(&file).unwrap();
            let expected = doc.read_slide_media("ridge").unwrap();
            let actual = restored.read_slide_media("slide-1").unwrap();
            assert_eq!(actual["objects"], expected["objects"]);
        }
    }
}
