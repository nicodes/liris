use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

mod annotations;
pub mod bates;
mod bookmarks;
pub use bookmarks::{PDF_MAX_BOOKMARK_TITLE_BYTES, PDF_MAX_BOOKMARKS};
mod exchange;
mod extract;
mod form;
mod insert;
pub use insert::{PDF_INSERT_MAX_POINTS, PDF_INSERT_MIN_POINTS};
mod ocr;
pub use ocr::{PDF_OCR_DEFAULT_DPI, PreparedPdfOcr, pdf_ocr_status};
pub(crate) mod outline;
mod placed_text;
mod redaction;
pub use form::{PDF_MAX_FIELD_BYTES, PDF_MAX_FIELD_WIDGETS, PDF_MAX_FIELDS, PdfFieldValue};
pub use redaction::{PDF_MAX_REDACTIONS, PDF_REDACTION_DEFAULT_DPI};
mod page_box;
mod pages;
mod security;
mod signature;
pub use security::{PDF_PASSWORD_MAX_BYTES, PdfPassword, pdf_security_status};
pub use signature::{PDF_IDENTITY_MAX_BYTES, PDF_SIGNATURE_INPUT_MAX_BYTES, verify_pdf_signatures};
mod parse;
mod text;
pub(crate) mod vector;

pub const PDF_IMPORT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const PDF_MAX_PAGES: usize = 256;
pub const PDF_MAX_ANNOTATIONS: usize = 512;
pub const PDF_MAX_LOCATIONS: usize = 128;
pub const PDF_MAX_QUERY_BYTES: usize = 256;
pub const PDF_MAX_NOTE_BYTES: usize = 4096;
const MAX_ASSET_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXPORT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
struct PdfBox([f64; 4]);

impl PdfBox {
    fn checked([x0, y0, x1, y1]: [f64; 4]) -> Result<Self, String> {
        if ![x0, y0, x1, y1]
            .into_iter()
            .all(|value| value.abs() <= 100_000.0)
            || !(0.0001..=20_000.0).contains(&(x1 - x0))
            || !(0.0001..=20_000.0).contains(&(y1 - y0))
        {
            return Err(
                "PDF bounds require finite positive dimensions of at most 20,000 points".into(),
            );
        }
        Ok(Self([x0, y0, x1, y1]))
    }

    fn width(self) -> f64 {
        self.0[2] - self.0[0]
    }
    fn height(self) -> f64 {
        self.0[3] - self.0[1]
    }

    fn intersection(self, other: Self) -> Result<Self, String> {
        let [x0, y0, x1, y1] = self.0;
        let [a0, b0, a1, b1] = other.0;
        Self::checked([x0.max(a0), y0.max(b0), x1.min(a1), y1.min(b1)])
    }

    fn source_bounds(self, pdf: Self) -> Self {
        let [x0, y0, x1, y1] = pdf.0;
        Self([
            x0 - self.0[0],
            self.0[3] - y1,
            x1 - self.0[0],
            self.0[3] - y0,
        ])
    }

    fn pdf_bounds(self, local: Self) -> Self {
        let [x0, y0, x1, y1] = local.0;
        Self([
            self.0[0] + x0,
            self.0[3] - y1,
            self.0[0] + x1,
            self.0[3] - y0,
        ])
    }

    fn local(self) -> Self {
        Self([0.0, 0.0, self.width(), self.height()])
    }

    fn verify_within(self, crop: Self) -> Result<(), String> {
        Self::checked(self.0)?;
        let [x0, y0, x1, y1] = self.0;
        if x0 < -1e-6 || y0 < -1e-6 || x1 > crop.width() + 1e-6 || y1 > crop.height() + 1e-6 {
            return Err("PDF location is outside the unrotated page crop".into());
        }
        Ok(())
    }

    fn transformed(self, m: [f64; 6]) -> Self {
        let [a, b, c, d, e, f] = m;
        let [x0, y0, x1, y1] = self.0;
        let mut result = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for (x, y) in [(x0, y0), (x0, y1), (x1, y0), (x1, y1)] {
            let x_new = a * x + c * y + e;
            let y_new = b * x + d * y + f;
            result = [
                result[0].min(x_new),
                result[1].min(y_new),
                result[2].max(x_new),
                result[3].max(y_new),
            ];
        }
        Self(result)
    }
}

fn display(crop: PdfBox, rotation: i32) -> [f64; 6] {
    let (w, h) = (crop.width(), crop.height());
    match rotation {
        90 => [0.0, 1.0, -1.0, 0.0, h, 0.0],
        180 => [-1.0, 0.0, 0.0, -1.0, w, h],
        270 => [0.0, -1.0, 1.0, 0.0, 0.0, w],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfKind {
    Note,
    Highlight,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PdfAnnotation {
    id: String,
    page: usize,
    kind: PdfKind,
    bounds: PdfBox,
    text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    source_annotation: Option<bool>,
}

impl PdfAnnotation {
    fn validate(&self, crop: PdfBox) -> Result<(), String> {
        self.validate_bounds(self.bounds, crop)
    }

    fn validate_bounds(&self, bounds: PdfBox, crop: PdfBox) -> Result<(), String> {
        if !valid_id(&self.id) || !valid_text(&self.text, PDF_MAX_NOTE_BYTES) {
            return Err("invalid PDF annotation ID or text".into());
        }
        bounds.verify_within(crop)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PdfLocation {
    id: String,
    page: usize,
    query: String,
    bounds: PdfBox,
    #[serde(default, skip_serializing_if = "is_false")]
    recognized: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PageEdit {
    id: usize,
    rotation: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backing: Option<insert::PageBacking>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::present"
    )]
    crop: Option<PdfBox>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pdf {
    asset: String,
    pages: Vec<PageEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_new_page: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    annotations: Vec<PdfAnnotation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    locations: Vec<PdfLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bookmarks: Option<Vec<bookmarks::Bookmark>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    form_values: BTreeMap<String, PdfFieldValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    authored_fields: Vec<form::AuthoredField>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    placed_text: Vec<placed_text::Label>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    redactions: Vec<redaction::Redaction>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    ocr: ocr::Layers,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PdfEdit {
    Bookmark {
        edit: bookmarks::BookmarkEdit,
    },
    CorrectOcr {
        page: String,
        word: usize,
        text: String,
    },
    SetRedaction {
        id: String,
        page: String,
        bounds: [f64; 4],
    },
    RemoveRedaction {
        id: String,
    },
    AddField {
        field: form::AddField,
    },
    SetField {
        id: String,
        value: PdfFieldValue,
    },
    InsertBlankPage {
        at: usize,
        width: f64,
        height: f64,
    },
    DuplicatePage {
        page: String,
        at: usize,
    },
    MovePage {
        page: String,
        to: usize,
    },
    RotatePage {
        page: String,
        degrees: i32,
    },
    RemovePage {
        page: String,
    },
    SetPageCrop {
        page: String,
        bounds: [f64; 4],
    },
    ResetPageCrop {
        page: String,
    },
    SetPageText {
        id: String,
        page: String,
        at: [f64; 2],
        size: f64,
        text: String,
    },
    RemovePageText {
        id: String,
    },
    SetAnnotation {
        id: String,
        page: String,
        annotation: PdfKind,
        bounds: [f64; 4],
        #[serde(default)]
        text: String,
    },
    RemoveAnnotation {
        id: String,
    },
    SaveLocation {
        id: String,
        query: String,
        #[serde(default)]
        page: Option<String>,
        hit: usize,
    },
    RemoveLocation {
        id: String,
    },
}

fn is_false(value: &bool) -> bool {
    !value
}

fn valid_id(value: &str) -> bool {
    value.len() <= 80 && crate::valid_layer_id(value)
}

fn valid_text(value: &str, limit: usize) -> bool {
    value.len() <= limit
        && value
            .chars()
            .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
}

fn check_query(query: &str) -> Result<(), String> {
    if query.trim().is_empty() || !valid_text(query, PDF_MAX_QUERY_BYTES) {
        return Err(format!(
            "provide a nonempty PDF search of up to {PDF_MAX_QUERY_BYTES} bytes"
        ));
    }
    Ok(())
}

fn page_id(id: usize) -> String {
    format!("page-{id}")
}

#[derive(Debug)]
pub(crate) struct Source {
    id: String,
    file: parse::File,
    pages: Vec<pages::Page>,
    form: form::Form,
    bookmarks: Result<Vec<bookmarks::Bookmark>, String>,
}

impl Source {
    fn read(bytes: Vec<u8>) -> Result<Self, String> {
        let id = format!("{:x}", Sha256::digest(&bytes));
        let file = parse::File::read(Arc::from(bytes))?;
        let pages = pages::collect(&file)?;
        let form = form::Form::read(&file, &pages)?;
        let bookmarks = bookmarks::read(&file, &pages);
        Ok(Self {
            id,
            file,
            pages,
            form,
            bookmarks,
        })
    }

    fn page(&self, id: usize) -> Result<&pages::Page, String> {
        self.pages
            .iter()
            .find(|page| page.object == id)
            .ok_or_else(|| format!("unknown source PDF page {id}"))
    }
}

/// A checked offline PDF source ready to attach to a native project.
pub struct PdfInput(Arc<Source>);

impl PdfInput {
    pub(crate) fn from_base64(encoded: &str) -> Result<Self, String> {
        if encoded.len() > base64::encoded_len(PDF_IMPORT_MAX_BYTES, true).unwrap() {
            return Err("encoded PDF exceeds the import limit".into());
        }
        Self::read(
            STANDARD
                .decode(encoded)
                .map_err(|_| "invalid PDF base64 input")?,
        )
    }

    pub fn read(bytes: Vec<u8>) -> Result<Self, String> {
        Source::read(bytes).map(Arc::new).map(Self)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PdfPool(BTreeMap<String, Arc<Source>>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PdfRecord {
    id: String,
    data: String,
}

impl Serialize for PdfPool {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            id: &'a str,
            data: String,
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for (id, source) in &self.0 {
            seq.serialize_element(&Record {
                id,
                data: STANDARD.encode(&source.file.bytes),
            })?;
        }
        seq.end()
    }
}

impl PdfPool {
    pub(crate) fn from_records(records: Vec<PdfRecord>) -> Result<Self, String> {
        let mut result = Self::default();
        let mut total = 0;
        for record in records {
            if record.data.len() > base64::encoded_len(PDF_IMPORT_MAX_BYTES, true).unwrap() {
                return Err("encoded PDF asset exceeds the import limit".into());
            }
            let data = STANDARD
                .decode(record.data)
                .map_err(|_| "invalid PDF asset encoding")?;
            total += data.len();
            if data.len() > PDF_IMPORT_MAX_BYTES || total > MAX_ASSET_BYTES {
                return Err("embedded PDFs exceed the asset budget".into());
            }
            let source = Source::read(data)?;
            if record.id != source.id || result.0.insert(record.id, Arc::new(source)).is_some() {
                return Err("invalid or duplicate PDF asset digest".into());
            }
        }
        Ok(result)
    }

    pub(crate) fn referenced_by(&self, pdf: Option<&Pdf>) -> Result<Self, String> {
        let Some(pdf) = pdf else {
            return Ok(Self::default());
        };
        let asset = self
            .0
            .get(&pdf.asset)
            .ok_or("PDF source asset is missing")?;
        pdf.validate(asset)?;
        Ok(Self(BTreeMap::from([(
            pdf.asset.clone(),
            Arc::clone(asset),
        )])))
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (id, source) in &other.0 {
            self.0
                .entry(id.clone())
                .or_insert_with(|| Arc::clone(source));
        }
    }
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn within_limits(&self) -> bool {
        self.0
            .values()
            .map(|source| source.file.bytes.len())
            .sum::<usize>()
            <= MAX_ASSET_BYTES
    }
    pub(crate) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        br#","pdf_assets":[]"#.len() + self.0.len() - 1
            + self
                .0
                .iter()
                .map(|(id, source)| {
                    br#"{"id":"","data":""}"#.len()
                        + id.len()
                        + base64::encoded_len(source.file.bytes.len(), true).unwrap()
                })
                .sum::<usize>()
    }
}

impl Pdf {
    fn validate(&self, source: &Source) -> Result<(), String> {
        if self.pages.is_empty()
            || self.pages.len() > PDF_MAX_PAGES
            || self.annotations.len() > PDF_MAX_ANNOTATIONS
            || self.locations.len() > PDF_MAX_LOCATIONS
            || self.redactions.len() > PDF_MAX_REDACTIONS
            || self.last_new_page.is_some_and(|last| {
                !(insert::FIRST_NEW_PAGE..=insert::LAST_NEW_PAGE).contains(&last)
            })
        {
            return Err("PDF edit state exceeds its limits".into());
        }
        let mut pages = BTreeSet::new();
        for edit in &self.pages {
            edit.validate_backing(source, self.last_new_page)?;
            if !pages.insert(edit.id) || !matches!(edit.rotation, 0 | 90 | 180 | 270) {
                return Err("duplicate PDF page or invalid quarter-turn rotation".into());
            }
        }
        if let Some(items) = &self.bookmarks {
            bookmarks::validate(items, &pages)?;
        }
        let mut ids = BTreeSet::new();
        for item in &self.annotations {
            if !pages.contains(&item.page) || !ids.insert(&item.id) {
                return Err("duplicate PDF annotation or annotation on an absent page".into());
            }
            let (original, crop) = self.crop_geometry(source, item.page)?;
            item.validate_bounds(original.translate_crop_bounds(item.bounds, crop), crop)?;
        }
        ids.clear();
        for item in &self.locations {
            if !pages.contains(&item.page) || !valid_id(&item.id) || !ids.insert(&item.id) {
                return Err("duplicate or invalid PDF search location".into());
            }
            check_query(&item.query)?;
            let (original, crop) = self.crop_geometry(source, item.page)?;
            original
                .translate_crop_bounds(item.bounds, crop)
                .verify_within(crop)?;
        }
        ids.clear();
        for item in &self.redactions {
            if !pages.contains(&item.page) || !valid_id(&item.id) || !ids.insert(&item.id) {
                return Err("duplicate or invalid PDF redaction region".into());
            }
            self.check_redaction_backing(item.page)?;
            item.bounds
                .verify_within(self.page(source, item.page)?.crop)?;
        }
        self.validate_authored_fields(source)?;
        for (id, value) in &self.form_values {
            let field = source.form.effective_field(self, source, id)?;
            if field.read_only()
                || !field
                    .widgets
                    .iter()
                    .any(|widget| pages.contains(&widget.page))
            {
                return Err("PDF field edit targets a read-only or absent field".into());
            }
            field.validate(value)?;
        }
        for edit in &self.pages {
            if let Some(crop) = edit.crop {
                self.check_page_crop(source, edit.id, crop)?;
            }
        }
        self.validate_placed_text(source)?;
        ocr::validate(self, source)
    }

    fn position(&self, id: &str) -> Result<usize, String> {
        self.pages
            .iter()
            .position(|page| page_id(page.id) == id)
            .ok_or_else(|| format!("unknown PDF page {id:?}"))
    }

    fn apply(&mut self, source: &Source, edit: PdfEdit) -> Result<(), String> {
        match edit {
            PdfEdit::Bookmark { edit } => self.apply_bookmark(source, edit)?,
            PdfEdit::CorrectOcr { page, word, text } => {
                let id = self.pages[self.position(&page)?].id;
                if let Some(bounds) = ocr::correct(self.ocr.get_mut(&id), word, text)? {
                    self.locations.retain(|item| {
                        item.page != id || !item.recognized || !ocr::overlaps(item.bounds, bounds)
                    });
                }
            }
            PdfEdit::SetRedaction { id, page, bounds } => {
                if !self.authored_fields.is_empty() {
                    return Err(
                        "Pending redactions cannot be combined with authored PDF form fields"
                            .into(),
                    );
                }
                let page = self.pages[self.position(&page)?].id;
                self.check_shared_stream_redaction(source, page)?;
                let item = redaction::Redaction {
                    id,
                    page,
                    bounds: PdfBox::checked(bounds)?,
                };
                if let Some(layer) = self.ocr.get_mut(&page) {
                    layer
                        .words
                        .retain(|word| !ocr::overlaps(word.bounds, item.bounds));
                }
                self.locations.retain(|location| {
                    !location.recognized
                        || location.page != page
                        || !ocr::overlaps(location.bounds, item.bounds)
                });
                if let Some(existing) = self
                    .redactions
                    .iter_mut()
                    .find(|existing| existing.id == item.id)
                {
                    *existing = item;
                } else {
                    self.redactions.push(item);
                }
            }
            PdfEdit::RemoveRedaction { id } => {
                remove(&mut self.redactions, &id, |entry| &entry.id)?
            }
            PdfEdit::AddField { field } => self.add_authored_field(source, field)?,
            PdfEdit::SetField { id, value } => {
                let field = source.form.effective_field(self, source, &id)?;
                if field.read_only() {
                    return Err("PDF field is read-only".into());
                }
                field.validate(&value)?;
                self.form_values.insert(id, value);
            }
            PdfEdit::InsertBlankPage { at, width, height } => {
                self.insert_blank(at, width, height)?
            }
            PdfEdit::DuplicatePage { page, at } => self.duplicate_page(source, &page, at)?,
            PdfEdit::MovePage { page, to } => {
                let from = self.position(&page)?;
                if !(1..=self.pages.len()).contains(&to) {
                    return Err("PDF target page position is out of range".into());
                }
                let item = self.pages.remove(from);
                self.pages.insert(to - 1, item);
            }
            PdfEdit::RotatePage { page, degrees } => {
                let index = self.position(&page)?;
                if degrees % 90 != 0 {
                    return Err("PDF rotation must be a multiple of 90 degrees".into());
                }
                self.pages[index].rotation =
                    (self.pages[index].rotation + degrees.rem_euclid(360)).rem_euclid(360);
            }
            PdfEdit::SetPageCrop { page, bounds } => {
                self.set_page_crop(source, &page, Some(bounds))?
            }
            PdfEdit::ResetPageCrop { page } => self.set_page_crop(source, &page, None)?,
            PdfEdit::RemovePage { page } => {
                let index = self.position(&page)?;
                if self.pages.len() == 1 {
                    return Err("the PDF needs at least one page".into());
                }
                let page = self.pages.remove(index).id;
                self.annotations.retain(|item| item.page != page);
                self.locations.retain(|item| item.page != page);
                if let Some(items) = &mut self.bookmarks {
                    items.retain(|item| item.page != page);
                }
                self.redactions.retain(|item| item.page != page);
                self.placed_text.retain(|item| item.page != page);
                self.ocr.remove(&page);
                self.authored_fields.retain(|field| field.page != page);
                self.form_values.retain(|id, _| {
                    self.authored_fields.iter().any(|field| field.id == *id)
                        || source.form.field(id).is_ok_and(|field| {
                            field
                                .widgets
                                .iter()
                                .any(|widget| self.pages.iter().any(|page| page.id == widget.page))
                        })
                });
            }
            PdfEdit::SetPageText {
                id,
                page,
                at,
                size,
                text,
            } => {
                self.set_placed_text(source, id, &page, at, size, text)?;
            }
            PdfEdit::RemovePageText { id } => {
                remove(&mut self.placed_text, &id, |item| &item.id)?;
            }
            PdfEdit::SetAnnotation {
                id,
                page,
                annotation,
                bounds,
                text,
            } => {
                let page = self.pages[self.position(&page)?].id;
                let mut item = PdfAnnotation {
                    id,
                    page,
                    kind: annotation,
                    bounds: PdfBox::checked(bounds)?,
                    text,
                    source_annotation: None,
                };
                let (basis, crop) = self.crop_geometry(source, page)?;
                item.validate(crop)?;
                item.bounds = crop.translate_crop_bounds(item.bounds, basis);
                if let Some(index) = self
                    .annotations
                    .iter()
                    .position(|existing| existing.id == item.id)
                {
                    let existing = &self.annotations[index];
                    let original_page = self.original_page(source, existing.page)?;
                    if annotations::anchored(existing, &original_page).is_some()
                        || annotations::has_replies(&original_page, existing, &self.annotations)
                    {
                        if existing.page != item.page
                            || existing.kind != item.kind
                            || !annotations::same_bounds(existing.bounds, item.bounds)
                        {
                            return Err("Imported annotation geometry and threaded identity must be kept. Edit its text or create a separate annotation.".into());
                        }
                        item.bounds = existing.bounds;
                        item.source_annotation = Some(true);
                    } else {
                        item.source_annotation = existing.source_annotation.or(Some(false));
                    }
                    self.annotations[index] = item;
                } else {
                    if source
                        .pages
                        .iter()
                        .any(|page| page.annotations.iter().any(|prior| prior.id == item.id))
                    {
                        item.source_annotation = Some(false);
                    }
                    self.annotations.push(item);
                }
            }
            PdfEdit::RemoveAnnotation { id } => {
                if self.annotations.iter().any(|item| {
                    self.original_page(source, item.page).is_ok_and(|page| {
                        annotations::anchored(item, &page)
                            .is_some_and(|markup| markup.reply_to.as_deref() == Some(id.as_str()))
                            && annotations::linked_parent(&self.annotations, &page, &id).is_some()
                    })
                }) {
                    return Err(
                        "Remove the annotation's replies before removing their parent.".into(),
                    );
                }
                remove(&mut self.annotations, &id, |entry| &entry.id)?
            }
            PdfEdit::SaveLocation {
                id,
                query,
                page,
                hit,
            } => {
                check_query(&query)?;
                let results = self.search(source, &query, page.as_deref())?;
                let result = hit
                    .checked_sub(1)
                    .and_then(|index| results.hits.get(index))
                    .ok_or("PDF search hit number is out of range")?;
                let item = PdfLocation {
                    id,
                    page: result.page,
                    query,
                    bounds: self.page(source, result.page)?.crop.translate_crop_bounds(
                        result.bounds,
                        self.original_page(source, result.page)?.crop,
                    ),
                    recognized: result.recognized,
                };
                if let Some(existing) = self
                    .locations
                    .iter_mut()
                    .find(|existing| existing.id == item.id)
                {
                    *existing = item;
                } else {
                    self.locations.push(item);
                }
            }
            PdfEdit::RemoveLocation { id } => remove(&mut self.locations, &id, |entry| &entry.id)?,
        }
        self.validate(source)
    }

    fn page_view(&self, source: &Source, position: usize) -> Result<Value, String> {
        let edit = &self.pages[position];
        let original = edit.source_artwork(source)?;
        let crop = edit.crop.unwrap_or(original.crop);
        let matrix = display(crop, edit.rotation);
        let stable_matrix = original.crop.display_in(crop, edit.rotation);
        let bounds = crop.local().transformed(matrix);
        let mut info = json!({"id":page_id(edit.id),"position":position+1,"rotation":edit.rotation,"backing":edit.backing_report(),
            "media_box":original.media,"crop_box":crop,"source_crop_box":original.crop,"crop_edited":edit.crop.is_some(),
            "crop_locked":self.ocr.contains_key(&edit.id) || self.redactions.iter().any(|item| item.page == edit.id),
            "source_width":crop.width(),
            "source_height":crop.height(),"width":bounds.width(),"height":bounds.height(),
            "source_to_display":matrix});
        info["placed_text"] = json!(
            self.placed_on(edit.id)
                .iter()
                .map(|item| item.report(crop, matrix))
                .collect::<Vec<_>>()
        );
        info["annotations"] = self
            .annotations
            .iter()
            .filter(|item| item.page == edit.id)
            .map(|item| {
                let mut annotation = json!({"id":item.id,"kind":item.kind,"text":item.text,
                    "bounds":original.crop.translate_crop_bounds(item.bounds,crop),
                    "display_bounds":item.bounds.transformed(stable_matrix)});
                let preserved = annotations::anchored(item, &original);
                let has_replies = annotations::has_replies(&original, item, &self.annotations);
                if preserved.is_some() || has_replies {
                    annotation["geometry_locked"] = json!(true);
                }
                if has_replies {
                    annotation["has_replies"] = json!(true);
                }
                if let Some(markup) = preserved {
                    let orphaned = markup.reply_to.as_deref().is_some_and(|parent| {
                        annotations::linked_parent(&self.annotations, &original, parent).is_none()
                    });
                    markup.view(
                        &mut annotation,
                        stable_matrix,
                        original.crop.crop_offset(crop),
                        orphaned,
                    );
                }
                annotation
            })
            .collect();
        info["redactions"]=self.redactions.iter().filter(|item|item.page==edit.id).map(|item|{
            json!({"id":item.id,"bounds":item.bounds,"display_bounds":item.bounds.transformed(matrix)})
        }).collect();
        Ok(info)
    }

    fn search(&self, source: &Source, query: &str, page: Option<&str>) -> Result<Search, String> {
        check_query(query)?;
        let selected = page.map(|id| self.position(id)).transpose()?;
        let mut result = Search {
            hits: Vec::new(),
            incomplete: Vec::new(),
        };
        let mut decoded = 0;
        for (index, edit) in self.pages.iter().enumerate() {
            if selected.is_some_and(|only| index != only) {
                continue;
            }
            let page = edit.artwork(source)?;
            if decoded >= 64 * 1024 * 1024 {
                return Err(
                    "PDF search exceeds its decoded content budget; search one page at a time"
                        .into(),
                );
            }
            match text::interpret_with_placed(&source.file, &page, &self.placed_on(edit.id)) {
                Ok(view) => {
                    decoded += view.decoded_bytes;
                    if !view.warnings.is_empty() {
                        result
                            .incomplete
                            .push(json!({"page":page_id(edit.id), "warnings":view.warnings}));
                    }
                    for (bounds, snippet) in text::find(&view, query) {
                        result.hits.push(Hit {
                            page: edit.id,
                            number: index + 1,
                            bounds,
                            display_bounds: bounds.transformed(display(page.crop, edit.rotation)),
                            snippet,
                            recognized: false,
                        });
                        if result.hits.len() == 4096 {
                            return Err("PDF search exceeds 4,096 hits; use a narrower query or single page".into());
                        }
                    }
                }
                Err(reason) => result
                    .incomplete
                    .push(json!({"page":page_id(edit.id),"warnings":[reason]})),
            }
            if let Some(layer) = self.ocr.get(&edit.id) {
                for (bounds, snippet) in ocr::find(layer, query) {
                    result.hits.push(Hit {
                        page: edit.id,
                        number: index + 1,
                        bounds,
                        display_bounds: bounds.transformed(display(page.crop, edit.rotation)),
                        snippet,
                        recognized: true,
                    });
                    if result.hits.len() == 4096 {
                        return Err(
                            "PDF search exceeds 4,096 hits; use a narrower query or single page"
                                .into(),
                        );
                    }
                }
            }
        }
        Ok(result)
    }
}

fn remove<T>(items: &mut Vec<T>, id: &str, key: impl Fn(&T) -> &str) -> Result<(), String> {
    let index = items
        .iter()
        .position(|item| key(item) == id)
        .ok_or_else(|| format!("unknown PDF item {id:?}"))?;
    items.remove(index);
    Ok(())
}

struct Hit {
    page: usize,
    number: usize,
    bounds: PdfBox,
    display_bounds: PdfBox,
    snippet: String,
    recognized: bool,
}
struct Search {
    hits: Vec<Hit>,
    incomplete: Vec<Value>,
}

impl crate::Document {
    pub fn from_pdf(input: PdfInput) -> Result<Self, String> {
        let mut document = Self::new_docs()?;
        document.attach_pdf(input, false)?;
        Ok(document)
    }

    pub(crate) fn attach_pdf(
        &mut self,
        PdfInput(source): PdfInput,
        replace: bool,
    ) -> Result<(), String> {
        if self.pdf.is_some() && !replace {
            return Err("project already has a PDF; choose explicit replacement".into());
        }
        let pdf = Pdf {
            asset: source.id.clone(),
            pages: source
                .pages
                .iter()
                .map(|page| PageEdit {
                    id: page.object,
                    rotation: page.rotation,
                    backing: None,
                    crop: None,
                })
                .collect(),
            last_new_page: None,
            annotations: source
                .pages
                .iter()
                .flat_map(|page| page.annotations.iter().cloned())
                .collect(),
            locations: Vec::new(),
            bookmarks: None,
            placed_text: Vec::new(),
            form_values: BTreeMap::new(),
            authored_fields: Vec::new(),
            redactions: Vec::new(),
            ocr: BTreeMap::new(),
        };
        pdf.validate(&source)?;
        self.pdf_assets = PdfPool(BTreeMap::from([(source.id.clone(), source)]));
        self.pdf = Some(Arc::new(pdf));
        Ok(())
    }

    pub(crate) fn edit_pdf(&mut self, edit: PdfEdit) -> Result<(), String> {
        let pdf = self.pdf.as_mut().ok_or("project has no PDF")?;
        let source = self
            .pdf_assets
            .0
            .get(&pdf.asset)
            .ok_or("PDF source asset is missing")?;
        Arc::make_mut(pdf).apply(source, edit)
    }

    fn pdf_work(&self) -> Result<(&Pdf, &Source), String> {
        let pdf = self.pdf.as_deref().ok_or("project has no PDF")?;
        let source = self
            .pdf_assets
            .0
            .get(&pdf.asset)
            .ok_or("PDF source asset is missing")?;
        Ok((pdf, source))
    }

    pub fn read_pdf(&self, page: Option<&str>) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        let pages = (0..pdf.pages.len())
            .map(|index| pdf.page_view(source, index))
            .collect::<Result<Vec<_>, _>>()?;
        let mut locations = Vec::new();
        for location in &pdf.locations {
            let id = page_id(location.page);
            let position = pdf.position(&id)?;
            let (basis, crop) = pdf.crop_geometry(source, location.page)?;
            locations.push(json!({"id":location.id,"page":id,"position":position+1,
                "query":location.query,"bounds":basis.translate_crop_bounds(location.bounds,crop),
                "display_bounds":location.bounds.transformed(basis.display_in(crop,pdf.pages[position].rotation))}));
        }
        let mut result = json!({"unit":"pt","coordinate_space":"unrotated_crop_top_left_y_down",
            "pages":pages,"locations":locations,"pending_redactions":pdf.redactions.len(),
            "form_fields":source.form.views(pdf,source,None)?,"outline":pdf.bookmark_report(source)});
        if let Some(page) = page {
            let position = pdf.position(page)?;
            let mut selected = pdf.page_view(source, position)?;
            let artwork = pdf.pages[position].artwork(source)?;
            match text::interpret_with_placed(
                &source.file,
                &artwork,
                &pdf.placed_on(pdf.pages[position].id),
            ) {
                Ok(view) => {
                    selected["text"] = json!(view.text());
                    selected["warnings"] = json!(view.warnings);
                }
                Err(reason) => {
                    selected["warnings"] = json!([reason]);
                }
            }
            result["selected"] = selected;
        }
        Ok(result)
    }

    /// Resolves a one-based saved PDF page position to its stable native ID.
    pub fn pdf_page_id_at(&self, position: usize) -> Option<String> {
        let index = position.checked_sub(1)?;
        Some(page_id(self.pdf.as_deref()?.pages.get(index)?.id))
    }

    /// Lists the ordered local PDF outline with current target page positions.
    pub fn read_pdf_bookmarks(&self) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        Ok(pdf.bookmark_report(source))
    }

    pub fn read_pdf_form(&self, page: Option<&str>) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        let page = page
            .map(|id| pdf.position(id).map(|idx| pdf.pages[idx].id))
            .transpose()?;
        Ok(json!({"unit":"pt","fields":source.form.views(pdf,source,page)?}))
    }

    pub fn search_pdf(&self, query: &str, page: Option<&str>) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        let result = pdf.search(source, query, page)?;
        let hits = result.hits.iter().enumerate().map(|(index, hit)| json!({
            "hit":index+1,"page":page_id(hit.page),"position":hit.number,"bounds":hit.bounds,
            "display_bounds":hit.display_bounds,"snippet":hit.snippet,"recognized":hit.recognized
        })).collect::<Vec<_>>();
        Ok(
            json!({"query":query,"unit":"pt","coordinate_space":"unrotated_crop_top_left_y_down",
            "hits":hits,"incomplete_pages":result.incomplete}),
        )
    }

    pub fn preview_pdf(&self, page: &str) -> Result<String, String> {
        let (pdf, source) = self.pdf_work()?;
        let edit = &pdf.pages[pdf.position(page)?];
        let original = edit.artwork(source)?;
        let matrix = display(original.crop, edit.rotation);
        let output = original.crop.local().transformed(matrix);
        text::interpret_with_placed(&source.file, &original, &pdf.placed_on(edit.id))?.svg(
            original.crop,
            matrix,
            output.width(),
            output.height(),
        )
    }

    pub fn review_pdf_redaction(&self, dpi: u32) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        redaction::review(pdf, source, dpi)
    }

    pub fn export_redacted_pdf(&self, dpi: u32) -> Result<Vec<u8>, String> {
        let (pdf, source) = self.pdf_work()?;
        redaction::export(pdf, source, dpi)
    }

    /// Reviews the exact ordered stable IDs and checks the output before download.
    pub fn review_pdf_extraction(&self, ids: &[String]) -> Result<Value, String> {
        let (pdf, source) = self.pdf_work()?;
        extract::extract(pdf, source, ids).map(|(_, report)| report)
    }

    /// Writes an editable standalone PDF containing only the chosen saved pages.
    pub fn extract_pdf_pages(&self, ids: &[String]) -> Result<Vec<u8>, String> {
        let (pdf, source) = self.pdf_work()?;
        extract::extract(pdf, source, ids).map(|(bytes, _)| bytes)
    }

    pub fn export_pdf_document(&self) -> Result<Vec<u8>, String> {
        self.export_editable_pdf(false)
    }

    /// Editable copies can reveal the original content of every marked region.
    pub fn export_editable_pdf(&self, allow_unredacted: bool) -> Result<Vec<u8>, String> {
        let (pdf, source) = self.pdf_work()?;
        if !allow_unredacted && !pdf.redactions.is_empty() {
            return Err("Pending redactions would expose original content. Export a flattened redacted copy or explicitly allow the unredacted PDF.".into());
        }
        exchange::write(pdf, source)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod annotations_tests;
