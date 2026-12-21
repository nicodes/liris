use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{PDF_MAX_PAGES, PageEdit, Pdf, PdfBox, Source, pages::Page, parse};

pub(super) const FIRST_NEW_PAGE: usize = 1_000_000;
pub(super) const LAST_NEW_PAGE: usize = u32::MAX as usize - 1;
pub const PDF_INSERT_MIN_POINTS: f64 = 1.0;
pub const PDF_INSERT_MAX_POINTS: f64 = 2000.0;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum PageBacking {
    Blank { width: f64, height: f64 },
    Duplicate { source: usize },
}

impl PageEdit {
    pub(super) fn source_id(&self) -> Option<usize> {
        match self.backing {
            None => Some(self.id),
            Some(PageBacking::Duplicate { source }) => Some(source),
            Some(PageBacking::Blank { .. }) => None,
        }
    }

    pub(super) fn artwork<'a>(&self, source: &'a Source) -> Result<Cow<'a, Page>, String> {
        let mut page = self.source_artwork(source)?;
        if let Some(crop) = self.crop {
            crop.check_in_media(page.media)?;
            if crop != page.crop {
                page.to_mut().crop = crop;
            }
        }
        Ok(page)
    }

    pub(super) fn source_artwork<'a>(&self, source: &'a Source) -> Result<Cow<'a, Page>, String> {
        if let Some(id) = self.source_id() {
            return source.page(id).map(Cow::Borrowed);
        }
        let Some(PageBacking::Blank { width, height }) = self.backing else {
            return Err("PDF page backing is missing".into());
        };
        let bounds = blank_bounds(width, height)?;
        Ok(Cow::Owned(Page {
            object: self.id,
            media: bounds,
            crop: bounds,
            rotation: 0,
            resources: Arc::new(parse::Value::Dict(BTreeMap::new())),
            contents: Vec::new(),
            extras: BTreeMap::new(),
            annotations: Vec::new(),
            annotation_markup: BTreeMap::new(),
            widgets: Vec::new(),
        }))
    }

    pub(super) fn validate_backing(
        &self,
        source: &Source,
        last_page: Option<usize>,
    ) -> Result<(), String> {
        if self.backing.is_some()
            && (!(FIRST_NEW_PAGE..=LAST_NEW_PAGE).contains(&self.id)
                || last_page.is_none_or(|last| self.id > last))
        {
            return Err("invalid PDF inserted page identity".into());
        }
        let original = self.source_artwork(source)?;
        if let Some(crop) = self.crop {
            crop.check_in_media(original.media)?;
        }
        Ok(())
    }

    pub(super) fn backing_report(&self) -> Value {
        match self.backing {
            None => json!({"type":"source"}),
            Some(PageBacking::Blank { .. }) => json!({"type":"blank"}),
            Some(PageBacking::Duplicate { source }) => {
                json!({"type":"duplicate","source":super::page_id(source)})
            }
        }
    }
}

fn blank_bounds(width: f64, height: f64) -> Result<PdfBox, String> {
    if [width, height]
        .iter()
        .any(|axis| !(PDF_INSERT_MIN_POINTS..=PDF_INSERT_MAX_POINTS).contains(axis))
    {
        return Err(format!(
            "Blank PDF page dimensions must be {PDF_INSERT_MIN_POINTS}–{PDF_INSERT_MAX_POINTS} points"
        ));
    }
    PdfBox::checked([0.0, 0.0, width, height])
}

impl Pdf {
    pub(super) fn page<'a>(&self, source: &'a Source, id: usize) -> Result<Cow<'a, Page>, String> {
        self.pages
            .iter()
            .find(|edit| edit.id == id)
            .ok_or_else(|| format!("unknown PDF page {}", super::page_id(id)))?
            .artwork(source)
    }

    pub(super) fn original_page<'a>(
        &self,
        source: &'a Source,
        id: usize,
    ) -> Result<Cow<'a, Page>, String> {
        self.pages
            .iter()
            .find(|edit| edit.id == id)
            .ok_or_else(|| format!("unknown PDF page {}", super::page_id(id)))?
            .source_artwork(source)
    }

    pub(super) fn insert_blank(
        &mut self,
        at: usize,
        width: f64,
        height: f64,
    ) -> Result<(), String> {
        blank_bounds(width, height)?;
        self.insert_page(at, 0, PageBacking::Blank { width, height }, None)
    }

    pub(super) fn duplicate_page(
        &mut self,
        source: &Source,
        page: &str,
        at: usize,
    ) -> Result<(), String> {
        let edit = &self.pages[self.position(page)?];
        let artwork = edit.artwork(source)?;
        if !artwork.widgets.is_empty()
            || self
                .authored_fields
                .iter()
                .any(|field| field.page == edit.id)
        {
            return Err("Cannot duplicate a PDF page with interactive form widgets".into());
        }
        if self.placed_text.iter().any(|item| item.page == edit.id) {
            return Err("Cannot duplicate a PDF page with editable placed text".into());
        }
        if self.annotations.iter().any(|item| item.page == edit.id)
            || self.ocr.contains_key(&edit.id)
        {
            return Err("Cannot duplicate a PDF page with annotations or saved recognition".into());
        }
        if self.redactions.iter().any(|region| region.page == edit.id) {
            return Err("Cannot duplicate a PDF page with pending redaction regions".into());
        }
        let backing = edit
            .backing
            .unwrap_or(PageBacking::Duplicate { source: edit.id });
        self.insert_page(at, edit.rotation, backing, edit.crop)
    }

    fn insert_page(
        &mut self,
        at: usize,
        rotation: i32,
        backing: PageBacking,
        crop: Option<PdfBox>,
    ) -> Result<(), String> {
        if self.pages.len() == PDF_MAX_PAGES {
            return Err(format!(
                "PDF document already has the maximum of {PDF_MAX_PAGES} pages"
            ));
        }
        if !(1..=self.pages.len() + 1).contains(&at) {
            return Err(
                "PDF insertion position must be between 1 and one past the final page".into(),
            );
        }
        let id = self.last_new_page.map_or(FIRST_NEW_PAGE, |last| last + 1);
        if id > LAST_NEW_PAGE {
            return Err("PDF inserted page identity limit reached".into());
        }
        self.pages.insert(
            at - 1,
            PageEdit {
                id,
                rotation,
                backing: Some(backing),
                crop,
            },
        );
        self.last_new_page = Some(id);
        Ok(())
    }

    pub(super) fn check_shared_stream_redaction(
        &self,
        source: &Source,
        id: usize,
    ) -> Result<(), String> {
        self.check_redaction_backing(id)?;
        let page = self.page(source, id)?;
        if !page.contents.is_empty() {
            for other in self.pages.iter().filter(|edit| edit.id != id) {
                if other.artwork(source)?.contents == page.contents {
                    return Err(
                        "Remove the other copies of this PDF artwork before marking a redaction"
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn check_redaction_backing(&self, id: usize) -> Result<(), String> {
        let backing = self
            .pages
            .iter()
            .find(|page| page.id == id)
            .and_then(PageEdit::source_id);
        if backing.is_some()
            && self
                .pages
                .iter()
                .any(|page| page.id != id && page.source_id() == backing)
        {
            return Err(
                "Remove the other copies of this PDF artwork before marking a redaction".into(),
            );
        }
        Ok(())
    }
}
