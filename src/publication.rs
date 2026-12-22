use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Artboard, Document, presentation};

mod artwork_relink;
mod booklet;
pub(crate) use artwork_relink::batch::ReviewedArtwork;
pub use artwork_relink::batch::{
    ARTWORK_BATCH_MAX_BYTES, ARTWORK_BATCH_MAX_FILES, ARTWORK_BATCH_MAX_USES, ArtworkSelection,
};
pub use artwork_relink::native::NativeArtworkBatchOptions;
pub use booklet::{
    PublicationBooklet, PublicationBookletKind, PublicationBookletOptions, PublicationBookletPage,
    PublicationBookletSide,
};
mod duplicate;
pub use duplicate::PublicationDuplicate;
pub(crate) mod edition;
pub use artwork_relink::PUBLICATION_ARTWORK_SOURCE_MAX_BYTES;
mod idml;
mod indesign;
mod numbering;
pub use numbering::{
    PublicationNumberStyle, PublicationNumberedPage, PublicationNumbering, PublicationSection,
    PublicationSectionEdit,
};
mod package;
pub use package::{PUBLICATION_PACKAGE_MAX_BYTES, PublicationPackageOptions};
mod press;
pub use edition::{PublicationEditionFormat, PublicationEditionOptions, PublicationEditionReport};
mod proof;
pub use idml::{
    IDML_MAX_BYTES, IdmlReport, NativeCachedRaster, NativeCachedRasterInfo,
    NativeInDesignProvenance, PreparedIdml, extract_indesign_cached_raster,
};
pub use indesign::{
    InDesignInspection, inspect_indesign, inspect_indesign_page, is_indesign_binary,
};
mod scene;
mod story;
mod wrap;
use story::StoryBook;
pub(super) use story::{StoryEdit, index::IndexEdit};
use wrap::WrapRule;

pub use press::{PRESS_PROFILE_MAX_BYTES, PublicationPressOptions, PublicationPressReport};
pub use proof::{PublicationProof, PublicationProofOptions};
pub use story::PublicationOverset;

const CSS_PX_PER_MM: f64 = 96.0 / 25.4;
const MAX_PAGES: usize = 64;
const MAX_PARENTS: usize = 12;
const MAX_OVERRIDES: usize = 96;
const MAX_COPIED_NODES: usize = 256;
const SLOT: f64 = 3072.0;
const FACE_ORIGIN: f64 = 4096.0;
const SLOTS_PER_ROW: usize = 8;
const MAX_SLOTS: usize = 256;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Side {
    Left,
    #[default]
    Right,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Margins {
    top: f64,
    bottom: f64,
    inside: f64,
    outside: f64,
}

impl Default for Margins {
    fn default() -> Self {
        Self {
            top: 12.0,
            bottom: 15.0,
            inside: 18.0,
            outside: 12.0,
        }
    }
}

impl Margins {
    fn validate(self, width: f64, height: f64) -> Result<(), String> {
        if [self.top, self.bottom, self.inside, self.outside]
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
            || self.inside + self.outside >= width
            || self.top + self.bottom >= height
        {
            return Err(
                "publication margins must be nonnegative and leave a positive content area".into(),
            );
        }
        Ok(())
    }

    fn resolved(self, side: Side) -> Value {
        let [left, right] = match side {
            Side::Left => [self.outside, self.inside],
            Side::Right => [self.inside, self.outside],
        };
        json!({"top":self.top, "right":right, "bottom":self.bottom, "left":left})
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Folio {
    #[default]
    Inherit,
    Hidden,
    Number(u32),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Parent {
    id: String,
    name: String,
    folios: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Override {
    source: String,
    copy: String,
    nodes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Page {
    id: String,
    name: String,
    parent: Option<String>,
    margins: Option<Margins>,
    #[serde(default)]
    folio: Folio,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    detached: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    overrides: Vec<Override>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Publication {
    width_mm: f64,
    height_mm: f64,
    facing: bool,
    start_side: Side,
    start_number: u32,
    margins: Margins,
    parents: Vec<Parent>,
    pages: Vec<Page>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sections: BTreeMap<String, PublicationSection>,
    #[serde(default, skip_serializing_if = "StoryBook::is_empty")]
    stories: StoryBook,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    text_wrap: BTreeMap<String, WrapRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    imported_artwork: Vec<artwork_relink::ArtworkSlot>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum PublicationEdit {
    Start {
        width_mm: f64,
        height_mm: f64,
        #[serde(default = "facing_default")]
        facing: bool,
        #[serde(default)]
        start_side: Side,
        #[serde(default = "number_default")]
        start_number: u32,
        #[serde(default)]
        margins: Margins,
    },
    SetLayout {
        #[serde(default, deserialize_with = "crate::present")]
        facing: Option<bool>,
        #[serde(default, deserialize_with = "crate::present")]
        start_side: Option<Side>,
        #[serde(default, deserialize_with = "crate::present")]
        start_number: Option<u32>,
        #[serde(default, deserialize_with = "crate::present")]
        margins: Option<Margins>,
    },
    AddParent {
        id: String,
        name: String,
        #[serde(default = "facing_default")]
        folios: bool,
    },
    SetParent {
        id: String,
        #[serde(default, deserialize_with = "crate::present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        folios: Option<bool>,
    },
    AddPage {
        id: String,
        name: String,
        parent: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        at: Option<usize>,
    },
    SetPage {
        id: String,
        #[serde(default, deserialize_with = "crate::present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        parent: Option<String>,
        #[serde(default)]
        clear_parent: bool,
        #[serde(default, deserialize_with = "crate::present")]
        folio: Option<Folio>,
        #[serde(default, deserialize_with = "crate::present")]
        margins: Option<Margins>,
        #[serde(default)]
        inherit_margins: bool,
    },
    MovePage {
        id: String,
        at: usize,
    },
    RemovePage {
        id: String,
    },
    OverrideItem {
        page: String,
        source: String,
    },
    RevertItem {
        page: String,
        source: String,
    },
    DetachPage {
        id: String,
    },
    RevertPage {
        id: String,
    },
    SetTextWrap {
        id: String,
        rule: WrapRule,
    },
    ClearTextWrap {
        id: String,
    },
}

fn facing_default() -> bool {
    true
}

fn number_default() -> u32 {
    1
}

fn label(name: &str) -> Result<(), String> {
    presentation::validate_name(name)?;
    if name.trim().is_empty() {
        return Err("publication names must contain text".into());
    }
    Ok(())
}

impl Publication {
    fn board_size(&self) -> (f64, f64) {
        (
            self.width_mm * CSS_PX_PER_MM,
            self.height_mm * CSS_PX_PER_MM,
        )
    }

    fn page_index(&self, id: &str) -> Result<usize, String> {
        self.pages
            .iter()
            .position(|page| page.id == id)
            .ok_or_else(|| format!("unknown publication page {id:?}"))
    }

    fn parent(&self, id: &str) -> Result<&Parent, String> {
        self.parents
            .iter()
            .find(|parent| parent.id == id)
            .ok_or_else(|| format!("unknown publication parent {id:?}"))
    }

    fn side(&self, index: usize) -> Side {
        if !self.facing || index.is_multiple_of(2) {
            self.start_side
        } else {
            self.start_side.opposite()
        }
    }

    fn folio(&self, index: usize) -> Option<u32> {
        let page = &self.pages[index];
        match page.folio {
            Folio::Hidden => None,
            Folio::Number(number) => Some(number),
            Folio::Inherit => page
                .parent
                .as_deref()
                .and_then(|id| self.parent(id).ok())
                .filter(|parent| parent.folios)
                .map(|_| self.logical_number(index)),
        }
    }

    fn spreads(&self) -> Vec<&[Page]> {
        if !self.facing {
            return self.pages.chunks(1).collect();
        }
        let opening = usize::from(self.start_side == Side::Right);
        let (first, rest) = self.pages.split_at(opening);
        first.chunks(1).chain(rest.chunks(2)).collect()
    }

    fn manages(&self, id: &str) -> bool {
        self.pages.iter().any(|page| page.id == id)
            || self.parents.iter().any(|parent| parent.id == id)
    }

    pub(super) fn story_fonts(&self) -> impl Iterator<Item = &str> {
        self.stories.fonts()
    }

    fn retain_wraps(&mut self, document: &Document) {
        if !self.text_wrap.is_empty() {
            let nodes: BTreeSet<_> = document
                .layers
                .iter()
                .map(|layer| layer.id.as_str())
                .chain(document.groups.iter().map(|group| group.id.as_str()))
                .collect();
            self.text_wrap.retain(|id, _| nodes.contains(id.as_str()));
        }
    }

    pub(super) fn validate(&self, document: &Document) -> Result<(), String> {
        self.stories.validate(self, &document.font_assets)?;
        artwork_relink::ArtworkSlot::verify(self, document)?;
        if self.text_wrap.len() > wrap::MAX_RULES {
            return Err(format!(
                "publication supports up to {} text wrap rules",
                wrap::MAX_RULES
            ));
        }
        for (id, rule) in &self.text_wrap {
            if !crate::valid_layer_id(id)
                || !document.layers.iter().any(|layer| &layer.id == id)
                    && !document.groups.iter().any(|group| &group.id == id)
            {
                return Err(format!("unknown publication text wrap object {id:?}"));
            }
            rule.validate()?;
        }
        if !(25.0..=420.0).contains(&self.width_mm) || !(25.0..=420.0).contains(&self.height_mm) {
            return Err("publication dimensions must be between 25 and 420 mm".into());
        }
        self.margins.validate(self.width_mm, self.height_mm)?;
        if self.pages.is_empty() || self.pages.len() > MAX_PAGES || self.parents.len() > MAX_PARENTS
        {
            return Err(format!(
                "publication requires 1 to {MAX_PAGES} pages and supports up to {MAX_PARENTS} parents"
            ));
        }
        if !(1..=9999).contains(&self.start_number) {
            return Err("publication start number must be from 1 through 9999".into());
        }
        self.validate_sections()?;
        let size = self.board_size();
        let boards = document.artboards();
        let mut ids = BTreeSet::new();
        for (id, name) in self
            .parents
            .iter()
            .map(|parent| (&parent.id, &parent.name))
            .chain(self.pages.iter().map(|page| (&page.id, &page.name)))
        {
            label(name)?;
            let board = boards
                .iter()
                .find(|board| &board.id == id)
                .ok_or_else(|| format!("publication board {id:?} is missing"))?;
            if !ids.insert(id)
                || (board.width, board.height) != size
                || &board.name != name
                || board.locked
            {
                return Err(format!("publication board {id:?} has invalid metadata"));
            }
        }
        for board in boards.iter().filter(|board| ids.contains(&board.id)) {
            if boards
                .iter()
                .any(|other| board.id != other.id && overlaps(board, other, 0.0))
            {
                return Err(format!(
                    "publication board {:?} overlaps another artboard",
                    board.id
                ));
            }
        }
        let mut copies = BTreeSet::new();
        for page in &self.pages {
            if let Some(id) = &page.parent {
                self.parent(id)?;
            } else if page.detached || !page.overrides.is_empty() {
                return Err("an overridden page needs a parent assignment".into());
            }
            if let Some(margins) = page.margins {
                margins.validate(self.width_mm, self.height_mm)?;
            }
            if matches!(page.folio, Folio::Number(number) if !(1..=9999).contains(&number)) {
                return Err("page folio must be from 1 through 9999".into());
            }
            let mut sources = BTreeSet::new();
            if page.overrides.len() > MAX_OVERRIDES {
                return Err("page exceeds the inherited item override limit".into());
            }
            for item in &page.overrides {
                if !crate::valid_layer_id(&item.source)
                    || !sources.insert(&item.source)
                    || item.nodes.is_empty()
                    || item.nodes.len() > MAX_COPIED_NODES
                    || !item.nodes.contains(&item.copy)
                    || item
                        .nodes
                        .iter()
                        .any(|id| !crate::valid_layer_id(id) || !copies.insert(id))
                {
                    return Err("invalid publication item override".into());
                }
            }
        }
        Ok(())
    }
}

fn overlaps(left: &Artboard, right: &Artboard, gutter: f64) -> bool {
    left.x < right.x + right.width + gutter
        && right.x < left.x + left.width + gutter
        && left.y < right.y + right.height + gutter
        && right.y < left.y + left.height + gutter
}

impl Document {
    pub(super) fn managed_publication_board(&self, id: &str) -> bool {
        self.publication
            .as_ref()
            .is_some_and(|layout| layout.manages(id))
    }

    fn publication_board(
        &self,
        id: &str,
        name: &str,
        size: (f64, f64),
    ) -> Result<Artboard, String> {
        use crate::{
            bounds::node_extent,
            groups::{Hierarchy, Matrix},
        };
        let boards = self.artboards();
        let hierarchy = Hierarchy::new(self)?;
        let artwork = hierarchy
            .roots(self)?
            .iter()
            .map(|id| node_extent(self, &hierarchy, hierarchy.nodes[*id], Matrix::IDENTITY))
            .collect::<Result<Vec<_>, _>>()?;
        let mut board = Artboard {
            id: id.to_owned(),
            name: name.to_owned(),
            x: 0.0,
            y: 0.0,
            width: size.0,
            height: size.1,
            locked: false,
        };
        for slot in 0..MAX_SLOTS {
            board.x = (slot % SLOTS_PER_ROW) as f64 * SLOT;
            board.y = FACE_ORIGIN + (slot / SLOTS_PER_ROW) as f64 * SLOT;
            if !boards.iter().any(|other| overlaps(&board, other, 320.0))
                && !artwork.iter().any(|extent| {
                    extent.min[0] < board.x + board.width + 160.0
                        && extent.max[0] > board.x - 160.0
                        && extent.min[1] < board.y + board.height + 160.0
                        && extent.max[1] > board.y - 160.0
                })
            {
                return Ok(board);
            }
        }
        Err("no clear publication board slots remain".into())
    }

    /// Returns the publication model, inherited objects, page guides, and spread order.
    pub fn publication_info(&self) -> Result<Value, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let scene = scene::PublicationScene::new(self, layout)?;
        let mut pages = Vec::new();
        let group_by_id: BTreeMap<_, _> = self
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group.name.as_deref()))
            .collect();
        let layer_by_id: BTreeMap<_, _> = self
            .layers
            .iter()
            .map(|layer| (layer.id.as_str(), layer.name.as_deref()))
            .collect();
        for (index, page) in layout.pages.iter().enumerate() {
            let side = layout.side(index);
            let inherited: Vec<_> = page.parent.as_deref().into_iter().flat_map(|id| scene.roots(id).iter().copied())
                .map(|id| {
                    let name = group_by_id.get(&id).or_else(|| layer_by_id.get(&id))
                        .and_then(|name| *name).unwrap_or(id);
                    json!({"id":id,"name":name,"overridden":page.overrides.iter().any(|item| item.source == id)})
                }).collect();
            let mut view = serde_json::to_value(page).expect("page is serializable");
            view["board"] = json!(scene.board(&page.id)?);
            view["artwork"] = json!(scene.roots(&page.id));
            view["side"] = if layout.facing {
                json!(side)
            } else {
                json!("single")
            };
            view["index"] = json!(index + 1);
            view["artwork"] = json!(scene.roots(&page.id));
            view["number"] = json!(layout.folio(index));
            if !layout.sections.is_empty() {
                view["label"] = json!(layout.logical_label(index));
                view["folio_label"] = json!(layout.folio_label(index));
            }
            view["resolved_margins"] = page.margins.unwrap_or(layout.margins).resolved(side);
            view["inherited"] = json!(inherited);
            pages.push(view);
        }
        let parents = layout.parents.iter().map(|parent| {
            Ok(json!({"id":parent.id,"name":parent.name,"folios":parent.folios,"board":scene.board(&parent.id)?,"artwork":scene.roots(&parent.id)}))
        }).collect::<Result<Vec<_>,String>>()?;
        Ok(json!({
            "width_mm":layout.width_mm, "height_mm":layout.height_mm,
            "facing":layout.facing, "start_side":layout.start_side, "start_number":layout.start_number,
            "margins":layout.margins, "parents":parents, "pages":pages,
            "text_wrap":layout.text_wrap,
            "imported_artwork":layout.imported_artwork_report(),
            "story":layout.stories.inspect(layout, scene.story_flow(layout)?.as_ref()),
            "spreads":layout.spreads().iter().map(|pages| pages.iter().map(|page| &page.id).collect::<Vec<_>>()).collect::<Vec<_>>()
        }))
    }

    /// Returns explicit wrap rules and the effective page-local text exclusion bounds.
    pub fn publication_wrap_info(&self) -> Result<Value, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let scene = scene::PublicationScene::new(self, layout)?;
        let geometry = scene.text_wrap(layout)?;
        Ok(json!({"rules":layout.text_wrap,"pages":geometry.report()}))
    }

    pub(super) fn edit_publication(&mut self, edit: PublicationEdit) -> Result<(), String> {
        if let PublicationEdit::Start {
            width_mm,
            height_mm,
            facing,
            start_side,
            start_number,
            margins,
        } = edit
        {
            if self.publication.is_some() {
                return Err("project already has a publication".into());
            }
            let layout = Publication {
                width_mm,
                height_mm,
                facing,
                start_side,
                start_number,
                margins,
                sections: BTreeMap::new(),
                parents: vec![Parent {
                    id: "parent-a".into(),
                    name: "Parent A".into(),
                    folios: true,
                }],
                stories: StoryBook::default(),
                text_wrap: BTreeMap::new(),
                imported_artwork: Vec::new(),
                pages: vec![Page {
                    id: "page-1".into(),
                    name: "Page 1".into(),
                    parent: Some("parent-a".into()),
                    margins: None,
                    folio: Folio::Inherit,
                    detached: false,
                    overrides: Vec::new(),
                }],
            };
            for (id, name) in [("parent-a", "Parent A"), ("page-1", "Page 1")] {
                let board = self.publication_board(id, name, layout.board_size())?;
                self.add_board(board)?;
            }
            layout.validate(self)?;
            self.publication = Some(layout);
            return Ok(());
        }
        let mut layout = self
            .publication
            .take()
            .ok_or("project has no publication")?;
        match edit {
            PublicationEdit::SetLayout {
                facing,
                start_side,
                start_number,
                margins,
            } => {
                if let Some(value) = facing {
                    layout.facing = value;
                }
                if let Some(value) = start_side {
                    layout.start_side = value;
                }
                if let Some(value) = start_number {
                    layout.start_number = value;
                }
                if let Some(value) = margins {
                    layout.margins = value;
                }
            }
            PublicationEdit::AddParent { id, name, folios } => {
                let board = self.publication_board(&id, &name, layout.board_size())?;
                self.add_board(board)?;
                layout.parents.push(Parent { id, name, folios });
            }
            PublicationEdit::SetParent { id, name, folios } => {
                let parent = layout
                    .parents
                    .iter_mut()
                    .find(|parent| parent.id == id)
                    .ok_or_else(|| format!("unknown publication parent {id:?}"))?;
                if let Some(name) = name {
                    self.rename_publication_board(&id, &name)?;
                    parent.name = name;
                }
                if let Some(value) = folios {
                    parent.folios = value;
                }
            }
            PublicationEdit::AddPage {
                id,
                name,
                parent,
                at,
            } => {
                let index = at.unwrap_or(layout.pages.len() + 1);
                if !(1..=layout.pages.len() + 1).contains(&index) {
                    return Err("page position is out of range".into());
                }
                let board = self.publication_board(&id, &name, layout.board_size())?;
                self.add_board(board)?;
                layout.pages.insert(
                    index - 1,
                    Page {
                        id,
                        name,
                        parent,
                        margins: None,
                        folio: Folio::Inherit,
                        detached: false,
                        overrides: Vec::new(),
                    },
                );
            }
            PublicationEdit::SetPage {
                id,
                name,
                parent,
                clear_parent,
                folio,
                margins,
                inherit_margins,
            } => {
                let index = layout.page_index(&id)?;
                let page = &mut layout.pages[index];
                if parent.is_some() && clear_parent || margins.is_some() && inherit_margins {
                    return Err("choose one parent and one margin setting".into());
                }
                if parent.is_some() || clear_parent {
                    if page.detached || !page.overrides.is_empty() {
                        return Err(
                            "revert inherited item overrides before changing the page parent"
                                .into(),
                        );
                    }
                    page.parent = parent;
                }
                if let Some(name) = name {
                    self.rename_publication_board(&id, &name)?;
                    page.name = name;
                }
                if let Some(value) = folio {
                    page.folio = value;
                }
                if margins.is_some() || inherit_margins {
                    page.margins = margins;
                }
            }
            PublicationEdit::MovePage { id, at } => {
                let index = layout.page_index(&id)?;
                if !(1..=layout.pages.len()).contains(&at) {
                    return Err("page position is out of range".into());
                }
                let page = layout.pages.remove(index);
                layout.pages.insert(at - 1, page);
            }
            PublicationEdit::RemovePage { id } => {
                let index = layout.page_index(&id)?;
                if layout.sections.contains_key(&id) {
                    return Err(
                        "Remove the numbering section before deleting its anchor page".into(),
                    );
                }
                if layout.uses_imported_artwork_page(&id) {
                    return Err(
                        "This imported page retains artwork frame records and cannot be removed"
                            .into(),
                    );
                }
                if layout.stories.has_page_frames(&id) {
                    return Err("move or remove the page's story frames before removing the page; manuscripts remain saved".into());
                }
                let scene = scene::PublicationScene::new(self, &layout)?;
                if !scene.roots(&id).is_empty() || !layout.pages[index].overrides.is_empty() {
                    return Err(
                        "clear this page's local artwork and overrides before removing the page"
                            .into(),
                    );
                }
                self.remove_board(&id)?;
                layout.pages.remove(index);
            }
            PublicationEdit::OverrideItem { page, source } => {
                self.override_publication_item(&mut layout, &page, &source)?
            }
            PublicationEdit::RevertItem { page, source } => {
                self.revert_publication_item(&mut layout, &page, Some(&source))?
            }
            PublicationEdit::DetachPage { id } => self.detach_publication_page(&mut layout, &id)?,
            PublicationEdit::RevertPage { id } => {
                self.revert_publication_item(&mut layout, &id, None)?
            }
            PublicationEdit::SetTextWrap { id, rule } => {
                let id = self.resolve_selection(&id)?.to_owned();
                let scene = scene::PublicationScene::new(self, &layout)?;
                if !scene.has_publication_root(&id) {
                    return Err("text wrap requires top-level artwork on a publication page or parent board".into());
                }
                layout.text_wrap.insert(id, rule);
            }
            PublicationEdit::ClearTextWrap { id } => {
                let id = self.resolve_selection(&id)?;
                if layout.text_wrap.remove(id).is_none() {
                    return Err(format!("no explicit text wrap rule for {id:?}"));
                }
            }
            PublicationEdit::Start { .. } => unreachable!(),
        }
        layout.retain_wraps(self);
        layout.validate(self)?;
        self.publication = Some(layout);
        Ok(())
    }

    pub(super) fn validate_publication_wrap_flow(&self) -> Result<(), String> {
        if let Some(layout) = &self.publication
            && !layout.text_wrap.is_empty()
        {
            scene::PublicationScene::new(self, layout)?.story_flow(layout)?;
        }
        Ok(())
    }

    pub(super) fn retain_publication_references(&mut self) {
        if let Some(mut layout) = self.publication.take() {
            layout.retain_wraps(self);
            layout.retain_artwork_layers(self);
            self.publication = Some(layout);
        }
    }

    fn rename_publication_board(&mut self, id: &str, name: &str) -> Result<(), String> {
        label(name)?;
        self.set_board(
            id,
            crate::BoardPatch {
                name: Some(name.to_owned()),
                x: None,
                y: None,
                width: None,
                height: None,
                locked: None,
            },
        )
    }
}
