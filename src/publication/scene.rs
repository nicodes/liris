use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;

use crate::{
    Artboard, Document,
    bounds::node_extent,
    groups::{Hierarchy, Matrix, Node},
    typography::AddText,
};

use super::{
    CSS_PX_PER_MM, MAX_COPIED_NODES, Override, Page, Publication, Side,
    story::Flow,
    wrap::{Obstacle, WrapGeometry},
};

pub(super) struct PublicationScene<'a> {
    document: &'a Document,
    hierarchy: Hierarchy<'a>,
    boards: BTreeMap<String, Artboard>,
    by_board: BTreeMap<String, Vec<&'a str>>,
    story_flow: OnceLock<Result<Arc<Flow>, String>>,
}

impl<'a> PublicationScene<'a> {
    pub(super) fn new(document: &'a Document, layout: &Publication) -> Result<Self, String> {
        let hierarchy = Hierarchy::new(document)?;
        let boards: BTreeMap<_, _> = document
            .artboards()
            .iter()
            .filter(|board| layout.manages(&board.id))
            .map(|board| (board.id.clone(), board.clone()))
            .collect();
        let mut by_board: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        let copies: BTreeMap<_, _> = layout
            .pages
            .iter()
            .flat_map(|page| {
                page.overrides
                    .iter()
                    .map(|item| (item.copy.as_str(), page.id.as_str()))
            })
            .collect();
        for id in hierarchy.roots(document)? {
            if let Some(&page) = copies.get(id) {
                by_board.entry(page.to_owned()).or_default().push(id);
                continue;
            }
            let extent = node_extent(document, &hierarchy, hierarchy.nodes[id], Matrix::IDENTITY)?;
            let center = [
                extent.min[0] / 2.0 + extent.max[0] / 2.0,
                extent.min[1] / 2.0 + extent.max[1] / 2.0,
            ];
            // Stable board slots have space between their trim edges. Keep
            // modest bleed with its board while excluding other artboards.
            if let Some(board) = boards.values().find(|board| {
                (board.x - 160.0..board.x + board.width + 160.0).contains(&center[0])
                    && (board.y - 160.0..board.y + board.height + 160.0).contains(&center[1])
            }) {
                by_board.entry(board.id.clone()).or_default().push(id);
            }
        }
        Ok(Self {
            document,
            hierarchy,
            boards,
            by_board,
            story_flow: OnceLock::new(),
        })
    }

    pub(super) fn roots(&self, board: &str) -> &[&'a str] {
        self.by_board
            .get(board)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn board(&self, id: &str) -> Result<&Artboard, String> {
        self.boards
            .get(id)
            .ok_or_else(|| format!("unknown publication board {id:?}"))
    }

    pub(super) fn has_publication_root(&self, id: &str) -> bool {
        self.by_board.values().any(|roots| roots.contains(&id))
    }

    fn inherited_roots<'scene>(
        &'scene self,
        page: &'scene Page,
    ) -> impl Iterator<Item = (&'a str, &'scene Artboard)> {
        page.parent
            .as_deref()
            .filter(|_| !page.detached)
            .into_iter()
            .flat_map(move |id| {
                self.roots(id)
                    .iter()
                    .copied()
                    .map(move |root| (root, &self.boards[id]))
            })
            .filter(move |(id, _)| !page.overrides.iter().any(|item| item.source == *id))
    }

    pub(super) fn text_wrap(&self, layout: &Publication) -> Result<WrapGeometry, String> {
        let mut geometry = WrapGeometry::default();
        if layout.text_wrap.is_empty() {
            return Ok(geometry);
        }
        for (index, page) in layout.pages.iter().enumerate() {
            let board = self.board(&page.id)?;
            let side = layout.side(index);
            let overrides: BTreeMap<_, _> = page
                .overrides
                .iter()
                .map(|item| (item.copy.as_str(), item.source.as_str()))
                .collect();
            let roots = self.inherited_roots(page).chain(
                self.roots(&page.id)
                    .iter()
                    .copied()
                    .map(|root| (root, board)),
            );
            for (id, origin) in roots {
                let source = if layout.text_wrap.contains_key(id) {
                    id
                } else {
                    overrides.get(id).copied().unwrap_or(id)
                };
                let Some(&rule) = layout.text_wrap.get(source) else {
                    continue;
                };
                if origin.id != page.id && !rule.apply_to_inherited {
                    continue;
                }
                let node = self.hierarchy.nodes[id];
                let visible = match node {
                    Node::Layer(index) => {
                        let layer = &self.document.layers[index];
                        layer.visible && layer.opacity > 0.0
                    }
                    Node::Group(index) => {
                        let group = &self.document.groups[index];
                        group.visible && group.opacity > 0.0
                    }
                };
                if !visible {
                    continue;
                }
                let extent = node_extent(self.document, &self.hierarchy, node, Matrix::IDENTITY)?;
                if let Some(obstacle) = Obstacle::new(rule, side, [origin.x, origin.y], extent) {
                    geometry.add(&page.id, id, source, obstacle);
                }
            }
        }
        Ok(geometry)
    }

    pub(super) fn story_flow(&self, layout: &Publication) -> Result<Arc<Flow>, String> {
        self.story_flow
            .get_or_init(|| {
                let geometry = self.text_wrap(layout)?;
                layout.stories.layout(&self.document.font_assets, geometry)
            })
            .clone()
    }

    pub(super) fn collect(&self, id: &'a str, nodes: &mut BTreeSet<&'a str>) -> Result<(), String> {
        let node = self
            .hierarchy
            .nodes
            .get(id)
            .ok_or_else(|| format!("unknown publication object {id:?}"))?;
        nodes.insert(id);
        if let Node::Group(index) = node {
            for member in &self.document.groups[*index].members {
                self.collect(member, nodes)?;
            }
        }
        Ok(())
    }

    pub(super) fn copy_roots(
        &self,
        roots: &[&'a str],
        offset: [f64; 2],
        names: &BTreeMap<String, String>,
        target: &mut Document,
    ) -> Result<(), String> {
        let mut nodes = BTreeSet::new();
        for id in roots {
            self.collect(id, &mut nodes)?;
        }
        let position = Matrix([1.0, 0.0, 0.0, 1.0, offset[0], offset[1]]);
        let rename = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_owned());
        for source in self
            .document
            .layers
            .iter()
            .filter(|layer| nodes.contains(layer.id.as_str()))
        {
            let mut layer = source.clone();
            layer.id = rename(&source.id);
            if roots.contains(&source.id.as_str()) {
                let matrix = position.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
                layer.transform = (matrix != Matrix::IDENTITY).then_some(matrix);
            }
            target.layers.push(layer);
        }
        for source in self
            .document
            .groups
            .iter()
            .filter(|group| nodes.contains(group.id.as_str()))
        {
            let mut group = source.clone();
            group.id = rename(&source.id);
            if !names.is_empty() {
                group.members = source.members.iter().map(|id| rename(id)).collect();
                group.clip = source.clip.as_ref().map(|id| rename(id));
                group.frame_items = source
                    .frame_items
                    .iter()
                    .map(|(id, rule)| (rename(id), *rule))
                    .collect();
            }
            if roots.contains(&source.id.as_str()) {
                group.transform = position.compose(group.transform)?;
            }
            target.groups.push(group);
        }
        Ok(())
    }

    fn projected_base(&self, board: &Artboard) -> Document {
        let mut result = self.document.clone();
        result.layers.clear();
        result.groups.clear();
        result.interactions.clear();
        result.artwork_guides = Default::default();
        result.artwork_views.clear();
        result.selection = None;
        result.publication = None;
        result.components = Default::default();
        result.compounds.clear();
        // Timed artwork and nested footage on a page still need the source frame rate.
        result.captions = None;
        result.tracks = None;
        result.audio = None;
        result.audio_assets = Default::default();
        result.docs = None;
        result.sketch = None;
        result.sculpt = None;
        result.material_graph = None;
        result.mesh_assets = Default::default();
        result.openraster = None;
        result.artboards = Some(vec![Artboard {
            x: 0.0,
            y: 0.0,
            ..board.clone()
        }]);
        result.retain_board_color_modes();
        result
    }

    pub(super) fn projected(
        &self,
        layout: &Publication,
        board_id: &str,
        parent_only: bool,
    ) -> Result<Document, String> {
        self.project_page(layout, board_id, parent_only, !parent_only, true)
    }

    pub(super) fn artwork(&self, layout: &Publication, board: &str) -> Result<Document, String> {
        self.project_page(layout, board, false, false, false)
    }

    fn project_page(
        &self,
        layout: &Publication,
        board_id: &str,
        parent_only: bool,
        stories: bool,
        folios: bool,
    ) -> Result<Document, String> {
        let board = self.board(board_id)?;
        let mut result = self.projected_base(board);
        let names = BTreeMap::new();
        if let Ok(index) = layout.page_index(board_id) {
            let page = &layout.pages[index];
            if !page.detached
                && let Some(id) = &page.parent
            {
                let parent = self.board(id)?;
                let inherited: Vec<_> = self.inherited_roots(page).map(|(id, _)| id).collect();
                self.copy_roots(&inherited, [-parent.x, -parent.y], &names, &mut result)?;
            }
            if let Some(number) = layout.folio_label(index).filter(|_| folios) {
                let margin = page.margins.unwrap_or(layout.margins);
                result.add_publication_folio(
                    &number,
                    layout.side(index),
                    board.width,
                    board.height,
                    margin.outside,
                    margin.bottom,
                )?;
            }
            if !parent_only {
                self.copy_roots(
                    self.roots(board_id),
                    [-board.x, -board.y],
                    &names,
                    &mut result,
                )?;
            }
            if stories {
                self.story_flow(layout)?.paint(board_id, &mut result)?;
            }
        } else {
            self.copy_roots(
                self.roots(board_id),
                [-board.x, -board.y],
                &names,
                &mut result,
            )?;
        }
        result.font_assets = self.document.font_assets.clone();
        result.assets =
            result
                .assets
                .referenced_by(result.picture_layers(), None, &result.photo_library)?;
        result.smart_assets = result.smart_assets.referenced_by(&result.layers)?;
        Ok(result)
    }

    fn story_overlay(&self, layout: &Publication, board: &str) -> Result<Document, String> {
        layout.page_index(board)?;
        let mut result = self.projected_base(self.board(board)?);
        result.symbols = None;
        result.smart_assets = Default::default();
        result.photo_library = Default::default();
        result.assets = Default::default();
        self.story_flow(layout)?.paint(board, &mut result)?;
        Ok(result)
    }

    fn gather_override(
        &self,
        page: &str,
        parent: &str,
        source: &str,
    ) -> Result<(Override, Document), String> {
        let source = *self
            .roots(parent)
            .iter()
            .find(|&&id| id == source)
            .ok_or_else(|| format!("inherited root {source:?} is not on parent {parent:?}"))?;
        let mut nodes = BTreeSet::new();
        self.collect(source, &mut nodes)?;
        if nodes.len() > MAX_COPIED_NODES {
            return Err("inherited artwork exceeds the per-item copy limit".into());
        }
        let names: BTreeMap<_, _> = nodes
            .into_iter()
            .map(|id| {
                (
                    id.to_owned(),
                    format!("publication-copy-{}", uuid::Uuid::new_v4().simple()),
                )
            })
            .collect();
        let parent = self.board(parent)?;
        let board = self.board(page)?;
        let mut target = Document::new(1, 1)?;
        self.copy_roots(
            &[source],
            [board.x - parent.x, board.y - parent.y],
            &names,
            &mut target,
        )?;
        let item = Override {
            source: source.to_owned(),
            copy: names[source].clone(),
            nodes: names.into_values().collect(),
        };
        Ok((item, target))
    }
}

impl Document {
    pub(crate) fn publication_projection(
        &self,
        board: Option<&str>,
    ) -> Result<Option<Document>, String> {
        let Some((layout, board)) = self.publication.as_ref().zip(board) else {
            return Ok(None);
        };
        if !layout.manages(board) {
            return Ok(None);
        }
        PublicationScene::new(self, layout)?
            .projected(layout, board, false)
            .map(Some)
    }

    /// Renders a managed publication page at one CSS pixel per pixel against white.
    pub fn publication_page_preview_png(&self, board: &str) -> Result<Vec<u8>, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        layout.page_index(board)?;
        self.render_png(Some(board), 1, Some("#ffffff"))
    }

    /// Renders just laid-out story text above the editable publication artwork.
    pub fn publication_story_svg(&self, board: &str) -> Result<String, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        PublicationScene::new(self, layout)?
            .story_overlay(layout, board)?
            .svg()
    }

    /// Renders just the inherited parent composition and folio for editing a page.
    pub fn publication_overlay_svg(&self, board: &str) -> Result<String, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        layout.page_index(board)?;
        PublicationScene::new(self, layout)?
            .projected(layout, board, true)?
            // The editor overlay uses the same rendered pixels as a PNG preview.
            // Editable SVG export separately checks for embedded source layers.
            .svg_viewport(None, None)
    }

    fn add_publication_folio(
        &mut self,
        number: &str,
        side: Side,
        width: f64,
        height: f64,
        outside_mm: f64,
        bottom_mm: f64,
    ) -> Result<(), String> {
        static FONT: OnceLock<String> = OnceLock::new();
        let font = FONT
            .get_or_init(|| STANDARD.encode(include_bytes!("../docs/slides/fonts/DejaVuSans.ttf")));
        let id = (0..)
            .map(|index| format!("publication-folio-{index}"))
            .find(|id| {
                !self.layers.iter().any(|layer| &layer.id == id)
                    && !self.groups.iter().any(|group| &group.id == id)
            })
            .expect("there are finitely many layers");
        let size = 12.0;
        let y = height - (bottom_mm * CSS_PX_PER_MM / 2.0).max(size * 1.2) - size / 2.0;
        let mut work = 0;
        let font = self.font_assets.add_base64(font)?;
        let args: AddText = serde_json::from_value(json!({
            "id":id, "text":number, "font":font, "x":0.0, "y":y, "size":size, "fill":"#24292e"
        }))
        .map_err(|error| error.to_string())?;
        self.add_text(args, &mut work)?;
        self.outline_text(&id)?;
        let layer = self.layers.last_mut().expect("folio layer");
        let outside = (outside_mm * CSS_PX_PER_MM).max(6.0);
        layer.x = match side {
            Side::Left => outside,
            Side::Right => width - outside - layer.width,
        };
        self.selection = None;
        Ok(())
    }

    pub(super) fn override_publication_item(
        &mut self,
        layout: &mut Publication,
        page_id: &str,
        source: &str,
    ) -> Result<(), String> {
        let index = layout.page_index(page_id)?;
        let page = &layout.pages[index];
        if page.detached || page.overrides.iter().any(|item| item.source == source) {
            return Err("this inherited item already has an editable copy".into());
        }
        let parent = page
            .parent
            .as_deref()
            .ok_or("page has no assigned parent")?;
        let (item, mut copies) =
            PublicationScene::new(self, layout)?.gather_override(page_id, parent, source)?;
        self.layers.append(&mut copies.layers);
        self.groups.append(&mut copies.groups);
        self.selection = self.layers.last().map(|layer| layer.id.clone());
        layout.pages[index].overrides.push(item);
        Ok(())
    }

    pub(super) fn detach_publication_page(
        &mut self,
        layout: &mut Publication,
        id: &str,
    ) -> Result<(), String> {
        let index = layout.page_index(id)?;
        let page = &layout.pages[index];
        if page.detached {
            return Err("page is already detached".into());
        }
        let parent = page
            .parent
            .as_deref()
            .ok_or("page has no assigned parent")?;
        let scene = PublicationScene::new(self, layout)?;
        let copies = scene
            .roots(parent)
            .iter()
            .filter(|&&id| !page.overrides.iter().any(|item| item.source == id))
            .map(|id_root| scene.gather_override(id, parent, id_root))
            .collect::<Result<Vec<_>, _>>()?;
        let page = &mut layout.pages[index];
        for (item, mut copies) in copies {
            self.layers.append(&mut copies.layers);
            self.groups.append(&mut copies.groups);
            page.overrides.push(item);
        }
        page.detached = true;
        Ok(())
    }

    pub(super) fn revert_publication_item(
        &mut self,
        layout: &mut Publication,
        id: &str,
        source: Option<&str>,
    ) -> Result<(), String> {
        let index = layout.page_index(id)?;
        let page = &mut layout.pages[index];
        if source.is_some() && page.detached {
            return Err("revert the detached page to restore parent inheritance".into());
        }
        let items: Vec<_> = page
            .overrides
            .iter()
            .filter(|item| source.is_none_or(|source| item.source == source))
            .collect();
        if items.is_empty() && !page.detached {
            return Err("page has no matching inherited item override".into());
        }
        let copies: BTreeSet<_> = items.iter().flat_map(|item| &item.nodes).cloned().collect();
        for group in &self.groups {
            let is_copy = copies.contains(&group.id);
            if group
                .members
                .iter()
                .any(|id| copies.contains(id) != is_copy)
            {
                return Err("ungroup mixed local and inherited copies before reverting".into());
            }
        }
        self.layers.retain(|layer| !copies.contains(&layer.id));
        self.groups.retain(|group| !copies.contains(&group.id));
        self.interactions.retain(|item| !copies.contains(&item.id));
        if self
            .selection
            .as_ref()
            .is_some_and(|id| copies.contains(id))
        {
            self.selection = None;
        }
        page.overrides
            .retain(|item| source.is_some_and(|source| item.source != source));
        page.detached = false;
        Ok(())
    }
}
