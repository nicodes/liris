use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Value, json};

use crate::Document;

use super::{
    Margins, Side,
    story::{BaselineMode, FirstBaseline, LineSpacing, StoryEdit, tables::Table},
};

mod export;
mod import;
mod native;
pub(super) use native::{SOURCE_CLIPPING_REFUSAL, verify_cached_artwork, verify_cached_artworks};

pub use native::{
    NativeCachedRaster, NativeCachedRasterInfo, NativeInDesignProvenance,
    extract_indesign_cached_raster,
};
mod package;
mod table;

const PT_PER_MM: f64 = 72.0 / 25.4;
const PX_PER_PT: f64 = 96.0 / 72.0;
const NS: &str = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging";
const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const MIME: &str = "application/vnd.adobe.indesign-idml-package";
const NONE: &str = "n";
const BASE_STYLE: &str = "ParagraphStyle/$ID/[No paragraph style]";
const LIRIS_BODY: &str = "ParagraphStyle/LirisBody";

/// Maximum encoded IDML input or output size.
pub const IDML_MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
pub struct IdmlReport {
    pub width_mm: f64,
    pub height_mm: f64,
    pub facing: bool,
    pub pages: usize,
    pub parents: usize,
    pub styles: usize,
    pub stories: usize,
    pub styled_paragraphs: usize,
    pub frames: usize,
    pub artwork: usize,
    #[serde(skip_serializing_if = "zero_count")]
    pub tables: usize,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub recovered: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub linked_assets: Vec<IdmlLinkedAsset>,
}

#[derive(Clone, Debug, Serialize)]
pub struct IdmlLinkedAsset {
    pub name: String,
    pub format: String,
    pub embedded: bool,
    #[serde(skip)]
    pub(crate) match_name: Option<String>,
    #[serde(skip)]
    pub(crate) source_group: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_placement: Option<NativeAssetPlacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idml_placement: Option<IdmlAssetPlacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_rendition: Option<NativeCachedRasterInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) native_image_geometry: Option<crate::raster::NativeImageGeometry>,
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAssetPlacement {
    pub page: usize,
    pub graphic_uid: u32,
    pub frame_uid: u32,
    pub resource_uid: u32,
    pub link_uid: u32,
    pub clip_x_mm: f64,
    pub clip_y_mm: f64,
    pub clip_width_mm: f64,
    pub clip_height_mm: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct IdmlAssetPlacement {
    pub page: usize,
    pub frame: String,
    pub clip_x_mm: f64,
    pub clip_y_mm: f64,
    pub clip_width_mm: f64,
    pub clip_height_mm: f64,
    /// Clockwise rotation of the frame around its page-local top-left anchor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation_degrees: Option<f64>,
    /// Clockwise right-angle turns of the graphic inside the frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_quarter_turns: Option<u8>,
    /// Frame viewport in the oriented image's normalized pixel coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_crop: Option<crate::ImportedImageCrop>,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn zero_count(value: &usize) -> bool {
    *value == 0
}

struct Layout {
    width: f64,
    height: f64,
    facing: bool,
    side: Side,
    start: u32,
    sections: std::collections::BTreeMap<String, super::PublicationSection>,
    margins: Margins,
    parents: Vec<Template>,
    pages: Vec<Page>,
    styles: Vec<Style>,
    stories: Vec<Story>,
    frames: Vec<Frame>,
    art: Vec<Artwork>,
    warnings: BTreeSet<String>,
    recovered: bool,
    native_digest: Option<String>,
    linked_assets: Vec<IdmlLinkedAsset>,
    linked_source_groups: std::collections::BTreeMap<String, u32>,
}

struct Template {
    id: String,
    name: String,
}

struct Page {
    id: String,
    name: String,
    parent: Option<String>,
    margins: Option<Margins>,
}

#[derive(Clone)]
struct Style {
    id: String,
    name: String,
    size: f64,
    leading: f64,
    fixed_leading: Option<f64>,
    automatic_leading: f64,
    align: String,
    fill: String,
}

impl Style {
    fn same_appearance(&self, other: &Self) -> bool {
        self.size == other.size
            && self.leading == other.leading
            && self.fixed_leading == other.fixed_leading
            && self.automatic_leading == other.automatic_leading
            && self.align == other.align
            && self.fill == other.fill
    }
}

struct Story {
    id: String,
    name: String,
    text: String,
    style: String,
    paragraph_styles: BTreeMap<usize, String>,
    runs: Vec<super::story::runs::Run>,
    order: Vec<String>,
    tables: Vec<Table>,
}

impl Story {
    fn uses_style(&self, id: &str) -> bool {
        self.style == id || self.paragraph_styles.values().any(|style| style == id)
    }
}

struct Frame {
    id: String,
    name: String,
    page: String,
    rect: Rect,
    padding: f64,
    first_baseline: Option<FirstBaseline>,
    column_count: usize,
    column_gutter: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Clone, PartialEq)]
struct Artwork {
    id: String,
    name: String,
    board: String,
    rect: Rect,
    kind: &'static str,
    fill: String,
    stroke: String,
    stroke_width: f64,
    visible: bool,
    locked: bool,
}

impl Layout {
    fn report(&self) -> IdmlReport {
        IdmlReport {
            width_mm: self.width / PT_PER_MM,
            height_mm: self.height / PT_PER_MM,
            facing: self.facing,
            pages: self.pages.len(),
            parents: self.parents.len(),
            styles: self.styles.len(),
            stories: self.stories.len(),
            styled_paragraphs: self
                .stories
                .iter()
                .map(|story| story.paragraph_styles.len())
                .sum(),
            frames: self.frames.len(),
            artwork: self.art.len(),
            tables: self.stories.iter().map(|story| story.tables.len()).sum(),
            warnings: self.warnings.iter().cloned().collect(),
            recovered: self.recovered,
            linked_assets: self.linked_assets.clone(),
        }
    }

    fn allow(&self, allow_loss: bool) -> Result<(), String> {
        if !allow_loss && !self.warnings.is_empty() {
            return Err(format!(
                "IDML exchange requires explicit loss acknowledgement: {}",
                self.warnings.iter().cloned().collect::<Vec<_>>().join(" ")
            ));
        }
        Ok(())
    }
}

/// Validated IDML input that can create a publication in a new or existing project.
pub struct PreparedIdml(Layout);

impl PreparedIdml {
    /// Validates package structure and resolves the supported IDML publication model.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        Self::read_with_recovery(bytes, false)
    }

    /// Opts into bounded text recovery when the source uses unsupported IDML layout features.
    pub fn read_with_recovery(bytes: &[u8], recover: bool) -> Result<Self, String> {
        if super::is_indesign_binary(bytes) {
            return Err("Editable opening requires an IDML export. Use inspect-indd to review any embedded metadata and preview.".into());
        }
        import::read(bytes, recover).map(Self)
    }

    /// Recovers editable text and supported frame geometry from an approved native format profile.
    pub fn read_native(bytes: &[u8]) -> Result<(Self, NativeInDesignProvenance), String> {
        native::recover(bytes)
            .map(|(mut layout, provenance)| {
                layout.native_digest = Some(super::artwork_relink::native::digest(bytes));
                (Self(layout), provenance)
            })
            .map_err(str::to_owned)
    }

    /// Returns supported item counts and all known conversion losses.
    pub fn report(&self) -> IdmlReport {
        self.0.report()
    }

    /// Checks that the exchange model fits the limits of a native publication.
    pub fn validate(&self) -> Result<(), String> {
        let mut document = self.blank()?;
        self.apply(&mut document, true)
    }

    fn blank(&self) -> Result<Document, String> {
        Document::new_sized(self.0.width * PX_PER_PT, self.0.height * PX_PER_PT)
    }

    /// Creates an editable publication with the imported IDML pages, frames and artwork.
    pub fn document(self, allow_loss: bool) -> Result<Document, String> {
        let mut document = self.blank()?;
        self.apply(&mut document, allow_loss)?;
        Ok(document)
    }

    pub(crate) fn apply(&self, document: &mut Document, allow_loss: bool) -> Result<(), String> {
        let model = &self.0;
        model.allow(allow_loss)?;
        if document.publication.is_some() {
            return Err(
                "open IDML as a new project or place it in a project without a publication".into(),
            );
        }
        let mut board_map = std::collections::BTreeMap::new();
        let mut edits = vec![pub_edit(json!({
            "action":"start","width_mm":model.width/PT_PER_MM,"height_mm":model.height/PT_PER_MM,
            "facing":model.facing,"start_side":model.side,"start_number":model.start,"margins":model.margins
        }))];
        for (index, parent) in model.parents.iter().enumerate() {
            let id = if index == 0 {
                "parent-a".into()
            } else {
                format!("idml-parent-{}", index + 1)
            };
            board_map.insert(parent.id.clone(), id.clone());
            edits.push(pub_edit(json!({
                "action":if index==0 {"set_parent"}else{"add_parent"},"id":id,"name":parent.name,"folios":false
            })));
        }
        if model.parents.is_empty() {
            edits.push(pub_edit(
                json!({"action":"set_parent","id":"parent-a","folios":false}),
            ));
        }
        for (index, page) in model.pages.iter().enumerate() {
            let id = format!("page-{}", index + 1);
            board_map.insert(page.id.clone(), id.clone());
            let parent = page.parent.as_ref().and_then(|key| board_map.get(key));
            if index == 0 {
                let mut patch =
                    json!({"action":"set_page","id":id,"name":page.name,"folio":"hidden"});
                if let Some(parent) = parent {
                    patch["parent"] = json!(parent);
                } else {
                    patch["clear_parent"] = json!(true);
                }
                if let Some(margins) = page.margins {
                    patch["margins"] = json!(margins);
                }
                edits.push(pub_edit(patch));
            } else {
                edits.push(pub_edit(
                    json!({"action":"add_page","id":id,"name":page.name,"parent":parent}),
                ));
                let mut patch = json!({"action":"set_page","id":id,"folio":"hidden"});
                if let Some(margins) = page.margins {
                    patch["margins"] = json!(margins);
                }
                edits.push(pub_edit(patch));
            }
        }
        document.edit(&edits)?;
        let sections = model
            .sections
            .iter()
            .map(|(page, section)| {
                let mapped = board_map
                    .get(page)
                    .ok_or("IDML section has no mapped page")?;
                Ok((mapped.clone(), section.clone()))
            })
            .collect::<Result<_, String>>()?;
        let layout = document
            .publication
            .as_mut()
            .expect("created IDML publication");
        layout.sections = sections;
        layout.validate_sections()?;
        let mut edits = Vec::new();
        let mut style_map = std::collections::BTreeMap::new();
        for (index, style) in model.styles.iter().enumerate() {
            let native_body = style.id == LIRIS_BODY
                || style.id == BASE_STYLE
                    && !model.styles.iter().any(|style| style.id == LIRIS_BODY);
            let id = if native_body {
                "body".to_owned()
            } else {
                format!("idml-style-{}", index + 1)
            };
            style_map.insert(style.id.clone(), id.clone());
            let mut edit = json!({
                "action":if native_body {"set_style"} else {"add_style"},"id":id,"name":style.name,"size":style.size*PX_PER_PT,
                "leading":style.leading,"align":style.align,"fill":style.fill
            });
            if let Some(leading) = style.fixed_leading {
                edit["fixed_leading"] = json!(leading * PX_PER_PT);
                edit["leading"] = json!(style.automatic_leading.clamp(0.8, 3.0));
            }
            edits.push(story_edit(edit));
        }
        let mut frames = std::collections::BTreeMap::new();
        for (index, frame) in model.frames.iter().enumerate() {
            let r = frame.rect;
            let id = format!("idml-frame-{}", index + 1);
            frames.insert(frame.id.clone(), id.clone());
            let mut edit = json!({"action":"add_frame","id":id,"name":frame.name,
                "page":board_map[&frame.page],
                "line_spacing":LineSpacing::Leading,
                "column_count":frame.column_count,
                "rect":{"x_mm":r.x/PT_PER_MM,"y_mm":r.y/PT_PER_MM,"width_mm":r.w/PT_PER_MM,"height_mm":r.h/PT_PER_MM,"padding_mm":frame.padding/PT_PER_MM}
            });
            edit["column_gutter_mm"] = json!(frame.column_gutter / PT_PER_MM);
            if let Some(baseline) = frame.first_baseline {
                edit["first_baseline"] = json!(baseline);
            }
            edits.push(story_edit(edit));
        }
        let mut imported_tables = Vec::new();
        for (index, story) in model.stories.iter().enumerate() {
            let id = format!("idml-story-{}", index + 1);
            let style = style_map
                .get(&story.style)
                .cloned()
                .unwrap_or_else(|| "body".into());
            let paragraph_styles = story
                .paragraph_styles
                .iter()
                .filter_map(|(&paragraph, id)| {
                    style_map.get(id).map(|style| (paragraph, style.clone()))
                })
                .collect();
            edits.push(StoryEdit::AddStory {
                id: id.clone(),
                name: story.name.clone(),
                text: story.text.clone(),
                style,
                paragraph_styles,
                runs: story.runs.clone(),
            });
            for table in &story.tables {
                let mut table = table.clone();
                table.id = format!("idml-table-{}", imported_tables.len() + 1);
                table.story = id.clone();
                imported_tables.push(table);
            }
            for frame in &story.order {
                edits.push(story_edit(
                    json!({"action":"attach_frame","story":id,"id":frames[frame]}),
                ));
            }
        }
        if !imported_tables.is_empty() {
            document
                .publication
                .as_mut()
                .expect("IDML publication")
                .stories
                .install_exchange_tables(imported_tables);
        }
        document.edit_publication_story_batch(edits)?;
        let mut edits = Vec::new();
        let boards = document
            .artboards()
            .iter()
            .map(|board| (board.id.clone(), (board.x, board.y)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let occupied: BTreeSet<_> = document
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .chain(document.groups.iter().map(|group| group.id.as_str()))
            .collect();
        let ids = (1..)
            .map(|index| format!("idml-art-{index}"))
            .filter(|id| !occupied.contains(id.as_str()));
        for (art, id) in model.art.iter().zip(ids) {
            let (x, y) = boards[&board_map[&art.board]];
            let r = art.rect;
            edits.push(json!({"op":"create","id":id,"kind":art.kind,"x":x+r.x*PX_PER_PT,"y":y+r.y*PX_PER_PT,
                "width":r.w*PX_PER_PT,"height":r.h*PX_PER_PT,"fill":art.fill,"stroke":art.stroke,
                "stroke_width":art.stroke_width*PX_PER_PT,"visible":art.visible
            }));
            edits.push(json!({"op":"set","id":id,"name":art.name,"locked":art.locked}));
        }
        document.edit(&edits)?;
        let layout = document.publication.as_mut().expect("IDML publication");
        layout.imported_artwork = super::artwork_relink::ArtworkSlot::from_import(
            layout,
            &model.linked_assets,
            model.native_digest.as_deref(),
        );
        document
            .publication
            .as_ref()
            .expect("IDML publication")
            .validate(document)
    }
}

fn pub_edit(edit: Value) -> Value {
    json!({"op":"publication","edit":edit})
}
fn story_edit(edit: Value) -> StoryEdit {
    serde_json::from_value(edit).expect("valid IDML story edit structure")
}

impl Document {
    /// Validates the publication against IDML exchange limits and reports portable parts.
    pub fn idml_export_report(&self) -> Result<IdmlReport, String> {
        export::model(self).map(|layout| layout.report())
    }

    /// Writes a self-contained, standards-structured publication IDML package.
    pub fn export_idml(&self, allow_loss: bool) -> Result<(Vec<u8>, IdmlReport), String> {
        let layout = export::model(self)?;
        layout.allow(allow_loss)?;
        let bytes = export::write(&layout)?;
        Ok((bytes, layout.report()))
    }
}

fn mm_edges(margins: Margins) -> [f64; 4] {
    [
        margins.top * PT_PER_MM,
        margins.bottom * PT_PER_MM,
        margins.inside * PT_PER_MM,
        margins.outside * PT_PER_MM,
    ]
}

fn esc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(ch),
        }
    }
    out
}
