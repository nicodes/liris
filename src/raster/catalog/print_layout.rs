use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, valid_layer_id};

use super::{PHOTO_MAX_NAME_CHARS, Photo, bounded_list};

pub const PHOTO_PRINT_MAX_PAGES: u16 = 50;
pub const PHOTO_PRINT_MAX_CELLS: usize = 256;
pub const PHOTO_PRINT_MAX_TEMPLATES: usize = 24;
pub const PHOTO_PRINT_TEMPLATE_MAX_BYTES: usize = 256 * 1024;
const PRINT_PAGE_PIXEL_LIMIT: u64 = 24_000_000;
const MIN_CELL: f64 = 0.1;

/// Supported print paper. Custom dimensions are specified in inches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoPrintPaper {
    A4,
    #[default]
    Letter,
    Custom,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoPrintMargins {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Default for PhotoPrintMargins {
    fn default() -> Self {
        Self {
            top: 0.25,
            right: 0.25,
            bottom: 0.25,
            left: 0.25,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoPrintFit {
    #[default]
    Fit,
    Fill,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PhotoPrintSettings {
    pub paper: PhotoPrintPaper,
    pub custom_width: f64,
    pub custom_height: f64,
    pub landscape: bool,
    pub margins: PhotoPrintMargins,
    pub ppi: u16,
    pub fit: PhotoPrintFit,
    pub background: [u8; 3],
}

impl Default for PhotoPrintSettings {
    fn default() -> Self {
        Self {
            paper: PhotoPrintPaper::Letter,
            custom_width: 8.5,
            custom_height: 11.0,
            landscape: false,
            margins: PhotoPrintMargins::default(),
            ppi: 144,
            fit: PhotoPrintFit::Fit,
            background: [255; 3],
        }
    }
}

/// A top-left rectangle in inches.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoPrintRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PhotoPrintRect {
    fn clamp(self, area: Self) -> Result<Self, String> {
        if ![self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite())
            || self.width <= 0.0
            || self.height <= 0.0
        {
            return Err(
                "Print cell coordinates must be finite and its size must be positive".into(),
            );
        }
        let width = self.width.clamp(MIN_CELL, area.width);
        let height = self.height.clamp(MIN_CELL, area.height);
        Ok(Self {
            x: self.x.clamp(area.x, area.x + (area.width - width)),
            y: self.y.clamp(area.y, area.y + (area.height - height)),
            width,
            height,
        })
    }
}

impl PhotoPrintSettings {
    pub fn size_inches(&self) -> [f64; 2] {
        let [width, height] = match self.paper {
            PhotoPrintPaper::A4 => [210.0 / 25.4, 297.0 / 25.4],
            PhotoPrintPaper::Letter => [8.5, 11.0],
            PhotoPrintPaper::Custom => [self.custom_width, self.custom_height],
        };
        if self.landscape {
            [height, width]
        } else {
            [width, height]
        }
    }

    pub fn printable(&self) -> PhotoPrintRect {
        let [width, height] = self.size_inches();
        let margins = self.margins;
        PhotoPrintRect {
            x: margins.left,
            y: margins.top,
            width: width - margins.left - margins.right,
            height: height - margins.top - margins.bottom,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if ![self.custom_width, self.custom_height]
            .iter()
            .all(|size| (1.0..=24.0).contains(size))
        {
            return Err("Custom paper dimensions must be between 1 and 24 inches".into());
        }
        if !(72..=300).contains(&self.ppi) {
            return Err("Photo print resolution must be 72 through 300 ppi".into());
        }
        let margins = self.margins;
        let area = self.printable();
        if ![margins.left, margins.right, margins.top, margins.bottom]
            .iter()
            .all(|margin| *margin >= 0.0 && margin.is_finite())
            || area.width < MIN_CELL
            || area.height < MIN_CELL
        {
            return Err(
                "Print margins must leave at least 0.1 inch of printable width and height".into(),
            );
        }
        let [width, height] = self
            .size_inches()
            .map(|size| (size * f64::from(self.ppi)).round() as u64);
        if width * height > PRINT_PAGE_PIXEL_LIMIT {
            return Err("The paper and resolution exceed the 24-million-pixel page limit".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoPrintCell {
    pub id: String,
    pub page: u16,
    pub rect: PhotoPrintRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
}

fn read_cells<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<PhotoPrintCell>, D::Error> {
    bounded_list::<D, PhotoPrintCell, PHOTO_PRINT_MAX_CELLS>(d)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoPrintLayout {
    pub settings: PhotoPrintSettings,
    pub pages: u16,
    #[serde(deserialize_with = "read_cells")]
    pub cells: Vec<PhotoPrintCell>,
}

impl Default for PhotoPrintLayout {
    fn default() -> Self {
        Self {
            settings: PhotoPrintSettings::default(),
            pages: 1,
            cells: Vec::new(),
        }
    }
}

impl PhotoPrintLayout {
    fn position(&self, id: &str) -> Result<usize, String> {
        self.cells
            .iter()
            .position(|cell| cell.id == id)
            .ok_or_else(|| format!("Unknown print cell {id:?}"))
    }

    fn validate(&self, photo_ids: &HashSet<&str>) -> Result<(), String> {
        self.settings.validate()?;
        if !(1..=PHOTO_PRINT_MAX_PAGES).contains(&self.pages)
            || self.cells.len() > PHOTO_PRINT_MAX_CELLS
        {
            return Err("Print layout exceeds the page or cell limit".into());
        }
        let printable = self.settings.printable();
        let mut ids = HashSet::new();
        for cell in &self.cells {
            if !print_id(&cell.id) || !ids.insert(cell.id.as_str()) {
                return Err("Print cells require distinct valid IDs".into());
            }
            if !(1..=self.pages).contains(&cell.page) {
                return Err(format!("Print layout has {} pages", self.pages));
            }
            if cell.rect.clamp(printable)? != cell.rect {
                return Err(format!(
                    "Print cell {:?} is outside the printable page area",
                    cell.id
                ));
            }
            if let Some(photo) = &cell.photo
                && !photo_ids.contains(photo.as_str())
            {
                return Err(format!(
                    "Print cell {:?} references missing photo {photo:?}",
                    cell.id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoPrintTemplate {
    pub version: u8,
    pub id: String,
    pub name: String,
    pub layout: PhotoPrintLayout,
}

impl PhotoPrintTemplate {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported Photo print template version".into());
        }
        if !print_id(&self.id)
            || self.name.trim().is_empty()
            || self.name.chars().count() > PHOTO_MAX_NAME_CHARS
            || self.name.chars().any(char::is_control)
        {
            return Err("Print templates require a valid ID and a readable name".into());
        }
        self.layout.validate(&HashSet::new())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotoPrintStack {
    ToBack,
    ToFront,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PhotoPrintEdit {
    SetSettings { settings: PhotoPrintSettings },
    AddPage {},
    RemovePage { page: u16 },
    AddCell { cell: PhotoPrintCell },
    SetCell { cell: PhotoPrintCell },
    RemoveCell { id: String },
    StackCell { id: String, order: PhotoPrintStack },
    ClearLayout {},
    SaveTemplate { id: String, name: String },
    ApplyTemplate { id: String },
    RemoveTemplate { id: String },
    ImportTemplate { template: PhotoPrintTemplate },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct PhotoPrints {
    #[serde(skip_serializing_if = "Option::is_none")]
    layout: Option<PhotoPrintLayout>,
    #[serde(
        deserialize_with = "read_templates",
        skip_serializing_if = "Vec::is_empty"
    )]
    templates: Vec<PhotoPrintTemplate>,
}

fn read_templates<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<PhotoPrintTemplate>, D::Error> {
    bounded_list::<D, PhotoPrintTemplate, PHOTO_PRINT_MAX_TEMPLATES>(d)
}

fn print_id(id: &str) -> bool {
    id.len() <= 64 && valid_layer_id(id)
}

impl PhotoPrints {
    pub(super) fn is_empty(&self) -> bool {
        self.layout.is_none() && self.templates.is_empty()
    }

    pub(super) fn validate(&self, photo_ids: &HashSet<&str>) -> Result<(), String> {
        if let Some(layout) = &self.layout {
            layout.validate(photo_ids)?;
        }
        let mut ids = HashSet::new();
        for template in &self.templates {
            template.validate()?;
            if !ids.insert(template.id.as_str()) {
                return Err("Duplicate Photo print template ID".into());
            }
        }
        Ok(())
    }

    fn template_position(&self, id: &str) -> Result<usize, String> {
        self.templates
            .iter()
            .position(|template| template.id == id)
            .ok_or_else(|| format!("Unknown print template {id:?}"))
    }

    fn put_template(&mut self, template: PhotoPrintTemplate, replace: bool) -> Result<(), String> {
        template.validate()?;
        if let Ok(index) = self.template_position(&template.id) {
            if !replace {
                return Err(format!("Print template {:?} already exists", template.id));
            }
            self.templates[index] = template;
        } else {
            if self.templates.len() == PHOTO_PRINT_MAX_TEMPLATES {
                return Err(format!(
                    "Keep at most {PHOTO_PRINT_MAX_TEMPLATES} print templates"
                ));
            }
            self.templates.push(template);
        }
        Ok(())
    }

    pub(super) fn has_photo(&self, id: &str) -> bool {
        self.layout.as_ref().is_some_and(|layout| {
            layout
                .cells
                .iter()
                .any(|cell| cell.photo.as_deref() == Some(id))
        })
    }

    pub(super) fn unassign_photo(&mut self, id: &str) {
        if let Some(layout) = &mut self.layout {
            for cell in &mut layout.cells {
                if cell.photo.as_deref() == Some(id) {
                    cell.photo = None;
                }
            }
        }
    }
}

impl Document {
    pub fn photo_print_layout(&self) -> PhotoPrintLayout {
        self.photo_library.print.layout.clone().unwrap_or_default()
    }

    pub fn photo_print_templates(&self) -> &[PhotoPrintTemplate] {
        &self.photo_library.print.templates
    }

    pub fn photo_print_template(&self, id: &str) -> Result<&PhotoPrintTemplate, String> {
        let print = &self.photo_library.print;
        Ok(&print.templates[print.template_position(id)?])
    }

    pub(crate) fn print_photo(&self, id: &str) -> Result<&Photo, String> {
        Ok(&self.photo_library.photos[self.photo_library.photo_index(id)?])
    }

    pub(crate) fn edit_photo_print(&mut self, edit: PhotoPrintEdit) -> Result<(), String> {
        use PhotoPrintEdit::*;
        let library = &mut self.photo_library;
        let print = &mut library.print;
        match edit {
            SaveTemplate { id, name } => {
                let mut layout = print
                    .layout
                    .clone()
                    .ok_or("Create a print layout before saving a template")?;
                for cell in &mut layout.cells {
                    cell.photo = None;
                }
                return print.put_template(
                    PhotoPrintTemplate {
                        version: 1,
                        id,
                        name,
                        layout,
                    },
                    true,
                );
            }
            ImportTemplate { template } => return print.put_template(template, false),
            ApplyTemplate { id } => {
                print.layout = Some(
                    print.templates[print.template_position(&id)?]
                        .layout
                        .clone(),
                );
                return Ok(());
            }
            RemoveTemplate { id } => {
                print.templates.remove(print.template_position(&id)?);
                return Ok(());
            }
            _ => {}
        }
        let mut layout = print.layout.clone().unwrap_or_default();
        match edit {
            SetSettings { settings } => {
                settings.validate()?;
                let area = settings.printable();
                for cell in &mut layout.cells {
                    cell.rect = cell.rect.clamp(area)?;
                }
                layout.settings = settings;
            }
            AddPage {} => {
                if layout.pages == PHOTO_PRINT_MAX_PAGES {
                    return Err(format!(
                        "Print layouts support at most {PHOTO_PRINT_MAX_PAGES} pages"
                    ));
                }
                layout.pages += 1;
            }
            RemovePage { page } => {
                if layout.pages <= 1 || !(1..=layout.pages).contains(&page) {
                    return Err("Choose an existing page and leave at least one print page".into());
                }
                if layout.cells.iter().any(|cell| cell.page == page) {
                    return Err("Move or remove this page's cells before removing the page".into());
                }
                for cell in &mut layout.cells {
                    if cell.page > page {
                        cell.page -= 1;
                    }
                }
                layout.pages -= 1;
            }
            AddCell { mut cell } => {
                cell.rect = cell.rect.clamp(layout.settings.printable())?;
                layout.cells.push(cell);
            }
            SetCell { mut cell } => {
                let index = layout.position(&cell.id)?;
                cell.rect = cell.rect.clamp(layout.settings.printable())?;
                layout.cells[index] = cell;
            }
            RemoveCell { id } => {
                layout.cells.remove(layout.position(&id)?);
            }
            StackCell { id, order } => {
                let cell = layout.cells.remove(layout.position(&id)?);
                let belongs = |other: &PhotoPrintCell| other.page == cell.page;
                let index = match order {
                    PhotoPrintStack::ToBack => layout.cells.iter().position(belongs).unwrap_or(0),
                    PhotoPrintStack::ToFront => layout
                        .cells
                        .iter()
                        .rposition(belongs)
                        .map_or(layout.cells.len(), |index| index + 1),
                };
                layout.cells.insert(index, cell);
            }
            ClearLayout {} => {
                layout.cells.clear();
                layout.pages = 1;
            }
            SaveTemplate { .. }
            | ImportTemplate { .. }
            | ApplyTemplate { .. }
            | RemoveTemplate { .. } => unreachable!(),
        }
        let photo_ids = library
            .photos
            .iter()
            .map(|photo| photo.id.as_str())
            .collect();
        layout.validate(&photo_ids)?;
        print.layout = Some(layout);
        Ok(())
    }

    pub fn photo_print_view(&self) -> Result<Value, String> {
        let layout = self.photo_print_layout();
        let size = layout.settings.size_inches();
        let printable = layout.settings.printable();
        let cells = layout.cells.iter().map(|cell| {
            let Some(id) = &cell.photo else { return Ok(json!({"cell":cell})) };
            let photo = self.print_photo(id)?;
            let source = f64::from(photo.width) / f64::from(photo.height);
            let target = cell.rect.width / cell.rect.height;
            Ok(json!({"cell":cell,"name":photo.name,
                "cropped":layout.settings.fit == PhotoPrintFit::Fill && (source-target).abs() > 1e-9}))
        }).collect::<Result<Vec<Value>, String>>()?;
        Ok(
            json!({"saved":self.photo_library.print.layout.is_some(),"unit":"in","layout":layout,
            "width":size[0],"height":size[1],"printable":printable,"cells":cells,
            "templates":self.photo_print_templates().iter().map(|template|
                json!({"id":template.id,"name":template.name,"pages":template.layout.pages})
            ).collect::<Vec<_>>() }),
        )
    }
}
