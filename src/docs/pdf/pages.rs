use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use super::{
    PDF_MAX_PAGES, PdfAnnotation, PdfBox, PdfKind,
    annotations::{self, Markup},
    parse::{self, Dict, File, Value, get},
};

#[derive(Clone, Debug)]
pub(super) struct Page {
    pub(super) object: usize,
    pub(super) media: PdfBox,
    pub(super) crop: PdfBox,
    pub(super) rotation: i32,
    pub(super) resources: Arc<Value>,
    pub(super) contents: Vec<usize>,
    pub(super) extras: Dict,
    pub(super) annotations: Vec<PdfAnnotation>,
    pub(super) annotation_markup: BTreeMap<String, Markup>,
    pub(super) widgets: Vec<usize>,
}

#[derive(Clone, Default)]
struct Inherited {
    media: Option<PdfBox>,
    crop: Option<PdfBox>,
    rotation: i32,
    resources: Option<Arc<Value>>,
}

pub(super) fn collect(file: &File) -> Result<Vec<Page>, String> {
    let catalog = file.dict(file.root)?;
    let root = get(catalog, b"Pages")
        .and_then(Value::reference)
        .ok_or("PDF catalog has no page tree")?;
    let mut visitor = Visitor {
        file,
        visited: BTreeSet::new(),
        pages: Vec::new(),
        annotations: BTreeSet::new(),
        markup_quads: 0,
    };
    visitor.walk(root, None, &Inherited::default(), 0)?;
    if visitor.pages.is_empty() {
        return Err("PDF has no usable pages".into());
    }
    Ok(visitor.pages)
}

struct Visitor<'a> {
    file: &'a File,
    visited: BTreeSet<usize>,
    pages: Vec<Page>,
    annotations: BTreeSet<String>,
    markup_quads: usize,
}

impl Visitor<'_> {
    fn walk(
        &mut self,
        id: usize,
        parent: Option<usize>,
        inherited: &Inherited,
        depth: usize,
    ) -> Result<usize, String> {
        if depth >= 24 || !self.visited.insert(id) {
            return Err(
                "PDF page tree contains a cycle, repeated page, or excessive nesting".into(),
            );
        }
        let dict = self.file.dict(id)?;
        if let Some(parent) = parent
            && get(dict, b"Parent").and_then(Value::reference) != Some(parent)
        {
            return Err("PDF page has an inconsistent parent".into());
        }
        let mut resolved = inherited.clone();
        if let Some(media) = get(dict, b"MediaBox") {
            resolved.media = Some(rect(self.file, media)?);
        }
        if let Some(crop) = get(dict, b"CropBox") {
            resolved.crop = Some(rect(self.file, crop)?);
        }
        if let Some(rotation) = get(dict, b"Rotate") {
            let rotation = self
                .file
                .resolve(rotation)?
                .number()
                .ok_or("invalid PDF page rotation")?;
            if rotation.fract() != 0.0 || rotation.abs() > 360_000.0 || rotation % 90.0 != 0.0 {
                return Err("PDF page rotation must be a multiple of 90 degrees".into());
            }
            resolved.rotation = (rotation as i32).rem_euclid(360);
        }
        if let Some(unit) = get(dict, b"UserUnit")
            && self.file.resolve(unit)?.number() != Some(1.0)
        {
            return Err("PDF UserUnit other than one is unsupported".into());
        }
        if let Some(resources) = get(dict, b"Resources") {
            if self.file.resolve(resources)?.dict().is_none() {
                return Err("invalid PDF page resources".into());
            }
            resolved.resources = Some(Arc::new(resources.clone()));
        }

        match get(dict, b"Type").and_then(Value::name) {
            Some(b"Pages") => {
                let kids = get(dict, b"Kids").ok_or("PDF page tree is missing its children")?;
                let kids = self
                    .file
                    .resolve(kids)?
                    .array()
                    .ok_or("invalid PDF page children")?;
                if kids.len() > PDF_MAX_PAGES * 2 {
                    return Err("PDF page tree exceeds its limit".into());
                }
                let mut count = 0usize;
                for kid in kids {
                    let child = kid
                        .reference()
                        .ok_or("PDF page child must be a reference")?;
                    count += self.walk(child, Some(id), &resolved, depth + 1)?;
                }
                if get(dict, b"Count").and_then(Value::integer) != Some(count) {
                    return Err("PDF page count disagrees with its page tree".into());
                }
                Ok(count)
            }
            Some(b"Page") if parent.is_some() => {
                if self.pages.len() == PDF_MAX_PAGES {
                    return Err(format!("PDF exceeds {PDF_MAX_PAGES} pages"));
                }
                let media = resolved.media.ok_or("PDF page has no MediaBox")?;
                let crop = resolved.crop.unwrap_or(media).intersection(media)?;
                let resources = resolved
                    .resources
                    .unwrap_or_else(|| Arc::new(Value::Dict(Dict::new())));
                let contents = self.contents(dict)?;
                let AnnotationSet {
                    annotations,
                    markup,
                    widgets,
                } = self.annotations(dict, crop, id)?;
                let extras = [b"BleedBox".as_slice(), b"TrimBox", b"ArtBox", b"Group"]
                    .into_iter()
                    .filter_map(|key| get(dict, key).map(|value| (key.to_vec(), value.clone())))
                    .collect::<BTreeMap<_, _>>();
                self.pages.push(Page {
                    object: id,
                    media,
                    crop,
                    rotation: resolved.rotation,
                    resources,
                    contents,
                    extras,
                    annotations,
                    annotation_markup: markup,
                    widgets,
                });
                Ok(1)
            }
            _ => Err("unsupported PDF page tree object".into()),
        }
    }

    fn contents(&self, page: &Dict) -> Result<Vec<usize>, String> {
        let Some(value) = get(page, b"Contents") else {
            return Ok(Vec::new());
        };
        let stream = |item: &Value| {
            let id = item
                .reference()
                .ok_or("PDF page contents must reference streams")?;
            if self.file.object(id)?.stream.is_none() {
                return Err("PDF page content object is not a stream".into());
            }
            Ok(id)
        };
        match self.file.resolve(value)? {
            Value::Array(items) if items.len() <= 64 => items.iter().map(stream).collect(),
            Value::Dict(_) => Ok(vec![stream(value)?]),
            Value::Null => Ok(Vec::new()),
            _ => Err("invalid PDF page contents or too many page streams".into()),
        }
    }

    fn annotations(
        &mut self,
        page: &Dict,
        crop: PdfBox,
        page_id: usize,
    ) -> Result<AnnotationSet, String> {
        let Some(annots) = get(page, b"Annots") else {
            return Ok(AnnotationSet::default());
        };
        let items = self
            .file
            .resolve(annots)?
            .array()
            .ok_or("invalid PDF annotations array")?;
        if items.len() > super::PDF_MAX_ANNOTATIONS {
            return Err("PDF annotations exceed the page limit".into());
        }
        let mut result = Vec::new();
        let mut widgets = Vec::new();
        let mut objects = BTreeMap::new();
        let mut pending = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let dict = self
                .file
                .resolve(item)?
                .dict()
                .ok_or("invalid PDF annotation dictionary")?;
            let kind = match get(dict, b"Subtype").and_then(Value::name) {
                Some(b"Widget") => {
                    widgets.push(
                        item.reference()
                            .ok_or("PDF widgets must be indirect objects")?,
                    );
                    continue;
                }
                Some(b"Text") => PdfKind::Note,
                Some(b"Highlight") => PdfKind::Highlight,
                _ => return Err("PDF import supports Text notes and Highlight annotations".into()),
            };
            let rect = rect(
                self.file,
                get(dict, b"Rect").ok_or("PDF annotation has no rectangle")?,
            )?;
            let bounds = crop.source_bounds(rect);
            let text = get(dict, b"Contents")
                .map(|value| {
                    self.file
                        .resolve(value)?
                        .string()
                        .ok_or_else(|| "invalid PDF annotation contents".to_owned())
                        .and_then(decode_string)
                })
                .transpose()?
                .unwrap_or_default();
            let source_id = get(dict, b"NM")
                .and_then(Value::string)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .filter(|id| super::valid_id(id) && !self.annotations.contains(*id));
            let mut id = source_id
                .map(str::to_owned)
                .unwrap_or_else(|| format!("ann-{page_id}-{}", index + 1));
            while self.annotations.contains(&id) {
                id.push('-');
            }
            self.annotations.insert(id.clone());
            if let Some(object) = item.reference()
                && objects.insert(object, id.clone()).is_some()
            {
                return Err("PDF page lists the same annotation object twice".into());
            }
            let markup = annotations::parse(self.file, dict, crop, bounds, kind)?;
            self.markup_quads += markup.markup.quads.len();
            if self.markup_quads > annotations::MAX_SOURCE_QUADS {
                return Err("PDF highlight geometry exceeds its document limit".into());
            }
            pending.push((id.clone(), markup));
            let annotation = PdfAnnotation {
                id,
                page: page_id,
                kind,
                bounds,
                text,
                source_annotation: None,
            };
            annotation.validate(crop)?;
            result.push(annotation);
        }
        Ok(AnnotationSet {
            annotations: result,
            markup: annotations::resolve(pending, &objects)?,
            widgets,
        })
    }
}

#[derive(Default)]
struct AnnotationSet {
    annotations: Vec<PdfAnnotation>,
    markup: BTreeMap<String, Markup>,
    widgets: Vec<usize>,
}

pub(super) fn rect(file: &File, item: &Value) -> Result<PdfBox, String> {
    let array = file
        .resolve(item)?
        .array()
        .filter(|array| array.len() == 4)
        .ok_or("PDF rectangle requires four coordinates")?;
    let mut coordinates = [0.0; 4];
    for (value, item) in coordinates.iter_mut().zip(array) {
        *value = file
            .resolve(item)?
            .number()
            .ok_or("invalid PDF rectangle coordinate")?;
    }
    PdfBox::checked(coordinates)
}

pub(super) fn decode_string(bytes: &[u8]) -> Result<String, String> {
    if let Some(utf16) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        if !utf16.len().is_multiple_of(2) {
            return Err("invalid UTF-16BE PDF string".into());
        }
        return String::from_utf16(
            &utf16
                .chunks_exact(2)
                .map(|p| u16::from_be_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|_| "invalid UTF-16BE PDF string".into());
    }
    Ok(bytes.iter().copied().map(super::text::win_ansi).collect())
}

pub(super) fn encode_string(value: &str) -> String {
    let mut data = vec![0xFE, 0xFF];
    for codepoint in value.encode_utf16() {
        data.extend_from_slice(&codepoint.to_be_bytes());
    }
    let mut encoded = String::new();
    parse::write_hex(&mut encoded, &data);
    encoded
}
