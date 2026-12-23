//! Prepare a page or spread copy without moving any existing board.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Document, MAX_COPIED_NODES, MAX_PAGES, Page, Publication, label, scene::PublicationScene,
    wrap::WrapSide,
};
use crate::{
    bounds::node_extent,
    groups::{Hierarchy, Matrix, Node},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    #[default]
    Page,
    Spread,
}

/// A page or spread duplication request using current publication order and IDs.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationDuplicate {
    pub page: String,
    #[serde(default)]
    scope: Scope,
    #[serde(default)]
    at_end: bool,
    #[serde(default, deserialize_with = "crate::present")]
    at: Option<usize>,
    #[serde(default)]
    new_ids: Vec<String>,
}

pub(super) struct FreshIds {
    used: BTreeSet<String>,
    next: BTreeMap<&'static str, usize>,
}

impl FreshIds {
    fn new(doc: &Document, layout: &Publication) -> Self {
        let mut used: BTreeSet<_> = doc
            .artboards()
            .iter()
            .map(|board| board.id.clone())
            .chain(doc.layers.iter().map(|layer| layer.id.clone()))
            .chain(doc.groups.iter().map(|group| group.id.clone()))
            .collect();
        layout.stories.reserve_copy_ids(&mut used);
        layout.reserve_artwork_copy_ids(&mut used);
        Self {
            used,
            next: BTreeMap::new(),
        }
    }

    pub(super) fn next(&mut self, kind: &'static str) -> String {
        let index = self.next.entry(kind).or_insert(0);
        loop {
            *index += 1;
            let id = format!("copy-{kind}-{index}");
            if self.used.insert(id.clone()) {
                return id;
            }
        }
    }

    fn reserve_page(&mut self, id: &str) -> Result<String, String> {
        if !crate::Artboard::is_valid_id(id) || !self.used.insert(id.to_owned()) {
            return Err(format!(
                "Invalid or already used publication copy ID {id:?}"
            ));
        }
        Ok(id.to_owned())
    }
}

fn copy_name(name: &str) -> String {
    let mut limit = name
        .len()
        .min(crate::presentation::MAX_DISPLAY_NAME_BYTES - 5);
    while !name.is_char_boundary(limit) {
        limit -= 1;
    }
    format!("{} copy", &name[..limit])
}

struct Selection {
    sources: Vec<usize>,
    insert: usize,
}

impl Selection {
    fn read(layout: &Publication, edit: &PublicationDuplicate) -> Result<Self, String> {
        let source = layout.page_index(&edit.page)?;
        let spread = layout
            .spreads()
            .into_iter()
            .find(|spread| spread.iter().any(|page| page.id == edit.page))
            .expect("source spread");
        let sources = if edit.scope == Scope::Spread {
            let start = layout.page_index(&spread[0].id)?;
            (start..start + spread.len()).collect::<Vec<_>>()
        } else {
            vec![source]
        };
        if layout.pages.len() + sources.len() > MAX_PAGES {
            return Err(format!(
                "The copy would exceed the {MAX_PAGES}-page publication limit"
            ));
        }
        if edit.at_end && edit.at.is_some() {
            return Err("Choose either at_end or an explicit insertion position".into());
        }
        let default = sources[sources.len() - 1] + 1;
        let insert = if edit.at_end {
            layout.pages.len()
        } else if let Some(at) = edit.at {
            if !(1..=layout.pages.len() + 1).contains(&at) {
                return Err("The copy position is outside the publication".into());
            }
            at - 1
        } else {
            default
        };
        if edit.scope == Scope::Spread
            && sources.len() == 2
            && layout.side(insert) != layout.side(sources[0])
        {
            return Err("Insert a facing pair at a matching spread boundary. Use an individual page copy for repagination".into());
        }
        if !edit.new_ids.is_empty() && edit.new_ids.len() != sources.len() {
            return Err("Supply exactly one new page ID for each copied page".into());
        }
        Ok(Self { sources, insert })
    }
}

fn has_spine_wrap(layout: &Publication, scene: &PublicationScene<'_>, page: &Page) -> bool {
    let side = |rule: &super::WrapRule| {
        matches!(rule.side, WrapSide::TowardSpine | WrapSide::AwayFromSpine)
    };
    if scene
        .roots(&page.id)
        .iter()
        .any(|id| layout.text_wrap.get(*id).is_some_and(side))
    {
        return true;
    }
    if page.detached && page.overrides.is_empty() {
        return false;
    }
    page.parent.as_deref().is_some_and(|parent| {
        scene.roots(parent).iter().any(|id| {
            if let Some(item) = page.overrides.iter().find(|item| item.source == *id) {
                return !layout.text_wrap.contains_key(&item.copy)
                    && layout.text_wrap.get(*id).is_some_and(side);
            }
            !page.detached
                && layout
                    .text_wrap
                    .get(*id)
                    .is_some_and(|rule| rule.apply_to_inherited && side(rule))
        })
    })
}

fn check_nodes(
    doc: &Document,
    hierarchy: &Hierarchy<'_>,
    selected: &BTreeSet<&str>,
) -> Result<(), String> {
    for &id in selected {
        if doc.compounds.contains_key(id) || doc.components.clipboard_member(id) {
            return Err(format!(
                "Duplicate would lose the saved compound or component linkage of {id:?}"
            ));
        }
        if doc.expressions.contains_key(id)
            || doc.motion_controlled_layer(id)
            || doc.has_linked_audio(id)
            || doc.level_controls.contains_key(id)
        {
            return Err(format!(
                "Duplicate cannot transfer timeline relationships for {id:?}"
            ));
        }
        match hierarchy.nodes[id] {
            Node::Layer(index) => {
                let layer = &doc.layers[index];
                if layer.instance.is_some()
                    || layer.span.is_some()
                    || !layer.keyframes.is_empty()
                    || layer.adjustment.is_some()
                {
                    return Err(format!(
                        "Duplicate requires static publication artwork on {id:?}"
                    ));
                }
            }
            Node::Group(index) if doc.groups[index].object_blend.is_some() => {
                return Err(format!(
                    "Expand the editable object blend {id:?} before copying this page"
                ));
            }
            Node::Group(index) if !doc.groups[index].keyframes.is_empty() => {
                return Err(format!(
                    "Duplicate requires static publication artwork on {id:?}"
                ));
            }
            Node::Group(_) => {}
        }
    }
    Ok(())
}

impl Document {
    fn plan_publication_duplicate(
        &self,
        edit: &PublicationDuplicate,
    ) -> Result<(Self, Value), String> {
        let original = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let selection = Selection::read(original, edit)?;
        let scene = PublicationScene::new(self, original)?;
        if original.facing
            && (selection
                .sources
                .iter()
                .enumerate()
                .any(|(offset, &source)| {
                    original.side(source) != original.side(selection.insert + offset)
                        && has_spine_wrap(original, &scene, &original.pages[source])
                })
                || (selection.sources.len() % 2 == 1
                    && original.pages[selection.insert..]
                        .iter()
                        .any(|page| has_spine_wrap(original, &scene, page))))
        {
            return Err("This insertion would flip a page with spine-dependent text wrap".into());
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut nodes = BTreeSet::new();
        for &source in &selection.sources {
            let id = &original.pages[source].id;
            let board = scene.board(id)?;
            for root in scene.roots(id) {
                let extent =
                    node_extent(self, &hierarchy, hierarchy.nodes[*root], Matrix::IDENTITY)?;
                if extent.min[0] < board.x - 160.0
                    || extent.min[1] < board.y - 160.0
                    || extent.max[0] > board.x + board.width + 160.0
                    || extent.max[1] > board.y + board.height + 160.0
                {
                    return Err(format!(
                        "Artwork {root:?} crosses the page's manageable bleed area"
                    ));
                }
                scene.collect(root, &mut nodes)?;
            }
        }
        if nodes.len() > MAX_COPIED_NODES {
            return Err(format!(
                "The selected pages exceed the {MAX_COPIED_NODES}-object copy limit"
            ));
        }
        check_nodes(self, &hierarchy, &nodes)?;
        if self.interactions.iter().any(|item| {
            nodes.contains(item.id.as_str())
                || selection
                    .sources
                    .iter()
                    .any(|&source| original.pages[source].id == item.board)
        }) {
            return Err(
                "Copy does not transfer interactive prototype links on the selected pages".into(),
            );
        }

        let mut ids = FreshIds::new(self, original);
        let mut page_map = BTreeMap::new();
        for (i, &source) in selection.sources.iter().enumerate() {
            let copy = match edit.new_ids.get(i) {
                Some(id) => ids.reserve_page(id)?,
                None => ids.next("page"),
            };
            page_map.insert(original.pages[source].id.clone(), copy);
        }
        let names: BTreeMap<_, _> = nodes
            .into_iter()
            .map(|id| (id.to_owned(), ids.next("object")))
            .collect();
        let mut candidate = self.clone();
        let mut layout = original.clone();
        let stories = layout
            .stories
            .duplicate_publication_threads(&page_map, &mut ids)?;
        let artwork_slots = layout.duplicate_artwork_slots(&page_map, &names, &mut ids)?;
        let mut copies = Vec::new();
        for &index in &selection.sources {
            let source = &original.pages[index];
            let mut page = source.clone();
            page.id = page_map[&source.id].clone();
            page.name = copy_name(&source.name);
            label(&page.name)?;
            let board = candidate.publication_board(&page.id, &page.name, layout.board_size())?;
            let origin = scene.board(&source.id)?;
            candidate.add_board(board.clone())?;
            scene.copy_roots(
                scene.roots(&source.id),
                [board.x - origin.x, board.y - origin.y],
                &names,
                &mut candidate,
            )?;
            if let Some(mode) = self.board_color_modes.get(&source.id) {
                candidate
                    .board_color_modes
                    .insert(page.id.clone(), mode.clone());
            }
            if let Some(guides) = self.artwork_guides.get(&source.id) {
                Arc::make_mut(&mut candidate.artwork_guides)
                    .insert(page.id.clone(), guides.clone());
            }
            for item in &mut page.overrides {
                let lookup = |id: &str| {
                    names
                        .get(id)
                        .cloned()
                        .ok_or("The page has a stale inherited artwork override")
                };
                item.copy = lookup(&item.copy)?;
                item.nodes = item
                    .nodes
                    .iter()
                    .map(|id| lookup(id))
                    .collect::<Result<Vec<_>, _>>()?;
            }
            copies.push(page);
        }
        for (source, copy) in &names {
            if let Some(rule) = original.text_wrap.get(source) {
                layout.text_wrap.insert(copy.clone(), *rule);
            }
        }
        let ordered_copies = copies
            .iter()
            .map(|page| page.id.clone())
            .collect::<Vec<_>>();
        layout
            .pages
            .splice(selection.insert..selection.insert, copies);
        candidate.publication = Some(layout);
        candidate.validate()?;
        let layout = candidate.publication.as_ref().expect("copied publication");
        let new_scene = PublicationScene::new(&candidate, layout)?;
        new_scene.story_flow(layout)?;
        for (from, to) in &page_map {
            let expected = scene
                .roots(from)
                .iter()
                .map(|id| names[*id].as_str())
                .collect::<Vec<_>>();
            if expected != new_scene.roots(to) {
                return Err("Copied artwork cannot retain its original page-local stacking".into());
            }
        }
        if original
            .pages
            .iter()
            .any(|page| scene.roots(&page.id) != new_scene.roots(&page.id))
        {
            return Err(
                "A copied board would change the artwork belonging to an existing page".into(),
            );
        }
        let order = layout
            .pages
            .iter()
            .enumerate()
            .map(|(i, page)| {
                json!({"id":page.id,"index":i+1,"name":page.name,"parent":page.parent,
                "side":if layout.facing { json!(layout.side(i)) } else { json!("single") },
                "number":layout.folio(i),"copied":ordered_copies.contains(&page.id)})
            })
            .collect::<Vec<_>>();
        let shifts = original
            .pages
            .iter()
            .enumerate()
            .filter_map(|(from, page)| {
                let to = if from >= selection.insert {
                    from + ordered_copies.len()
                } else {
                    from
                };
                (from != to).then(|| {
                    json!({"id":page.id,"from":from+1,"to":to+1,
                "side_changed":original.facing && original.side(from)!=layout.side(to),
                "folio_before":original.folio(from),"folio_after":layout.folio(to)})
                })
            })
            .collect::<Vec<_>>();
        let report = json!({
            "scope":edit.scope,"insert_at":selection.insert+1,"pages":page_map,
            "source_pages":selection.sources.iter().map(|&i| &original.pages[i].id).collect::<Vec<_>>(),
            "copy_pages":ordered_copies,"page_order":order,"original_page_shifts":shifts,
            "object_ids":names,"text":stories,"artwork_slots":artwork_slots,
            "embedded_assets":"Copied layers reuse saved embedded asset bytes. No external files are followed.",
            "index_refresh":original.stories.has_index(),
        });
        Ok((candidate, report))
    }

    /// Plans an insertion, ID mappings and new page order without writing the project.
    pub fn preview_publication_duplicate(
        &self,
        edit: &PublicationDuplicate,
    ) -> Result<Value, String> {
        self.plan_publication_duplicate(edit)
            .map(|(_, report)| report)
    }

    pub(crate) fn apply_publication_duplicate(
        &mut self,
        edit: &PublicationDuplicate,
    ) -> Result<(), String> {
        let (project, _) = self.plan_publication_duplicate(edit)?;
        *self = project;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};

    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::new(64, 64).unwrap();
        doc.edit(&[
            json!({"op":"publication","edit":{"action":"start","width_mm":90,"height_mm":65}}),
            json!({"op":"publication","edit":{"action":"set_parent","id":"parent-a","folios":false}}),
            json!({"op":"publication","edit":{"action":"add_page","id":"left","name":"Left","parent":"parent-a"}}),
            json!({"op":"publication","edit":{"action":"add_page","id":"right","name":"Right","parent":"parent-a"}}),
            json!({"op":"publication","edit":{"action":"add_page","id":"later","name":"Later","parent":"parent-a"}}),
            json!({"op":"story","edit":{"action":"add_story","id":"article","name":"Pier notes","text":"Pier notes for a small exhibit."}}),
            json!({"op":"story","edit":{"action":"add_frame","id":"f-left","name":"Leading","story":"article","page":"left","rect":{"x_mm":9,"y_mm":12,"width_mm":62,"height_mm":32}}}),
            json!({"op":"story","edit":{"action":"add_frame","id":"f-right","name":"Continuation","story":"article","page":"right","rect":{"x_mm":9,"y_mm":12,"width_mm":55,"height_mm":32}}}),
        ]).unwrap();
        let board = doc
            .artboards()
            .iter()
            .find(|board| board.id == "parent-a")
            .unwrap()
            .clone();
        doc.edit(&[
            json!({"op":"create","id":"band","kind":"rectangle","x":board.x+12.0,"y":board.y+12.0,
                "width":80,"height":6,"fill":"#336589"}),
            json!({"op":"publication","edit":{"action":"override_item","page":"left","source":"band"}}),
        ]).unwrap();
        doc.publication.as_mut().unwrap().imported_artwork.push(serde_json::from_value(json!({
            "id":"imported-mark","name":"mark.png","format":"PNG","source_frame":"Native frame 12",
            "match_name":"mark.png","placement":{"page":"right","x_mm":63,"y_mm":16,"width_mm":18,"height_mm":18},
        })).unwrap());
        let png = crate::png_render::encode_png(2, 2, [215, 79, 52, 255].repeat(4)).unwrap();
        doc.edit(&[json!({"op":"relink_publication_artwork","id":"imported-mark","image_data":STANDARD.encode(png)})]).unwrap();
        doc
    }

    #[test]
    fn copy_entire_spread_keeps_paint_geometry_and_independent_threads() {
        let mut doc = fixture();
        let spec = json!({"page":"left","scope":"spread","new_ids":["left-copy","right-copy"]});
        let edit = serde_json::from_value(spec.clone()).unwrap();
        let state = doc.inspect();
        let left = doc.publication_page_preview_png("left").unwrap();
        let right = doc.publication_page_preview_png("right").unwrap();
        let plan = doc.preview_publication_duplicate(&edit).unwrap();
        assert_eq!(doc.inspect(), state);
        assert_eq!(plan["source_pages"], json!(["left", "right"]));
        assert_eq!(plan["copy_pages"], json!(["left-copy", "right-copy"]));
        assert_eq!(plan["insert_at"], 4);
        assert_eq!(doc.preview_publication_duplicate(&edit).unwrap(), plan);
        doc.edit(&[json!({"op":"publication_duplicate","edit":spec})])
            .unwrap();
        assert_eq!(doc.publication_page_preview_png("left").unwrap(), left);
        assert_eq!(doc.publication_page_preview_png("right").unwrap(), right);
        assert_eq!(doc.publication_page_preview_png("left-copy").unwrap(), left);
        assert_eq!(
            doc.publication_page_preview_png("right-copy").unwrap(),
            right
        );
        let report = doc.publication_info().unwrap();
        assert_eq!(report["spreads"][2], json!(["left-copy", "right-copy"]));
        assert_eq!(report["pages"][3]["parent"], "parent-a");
        assert_ne!(
            report["pages"][3]["overrides"][0]["copy"],
            report["pages"][1]["overrides"][0]["copy"]
        );
        let artwork = doc.publication_imported_artwork().unwrap();
        assert_eq!(artwork["artwork"][0]["status"], "resolved");
        assert_eq!(artwork["artwork"][1]["status"], "resolved");
        let old = artwork["artwork"][0]["layer"].as_str().unwrap();
        let new = artwork["artwork"][1]["layer"].as_str().unwrap();
        assert_ne!(old, new);
        let layer = |id| {
            doc.layers
                .iter()
                .find(|layer| layer.id == id)
                .unwrap()
                .raster
                .as_ref()
                .unwrap()
        };
        assert_eq!(layer(old).asset, layer(new).asset);
        let copied_story = plan["text"]["stories"]["article"].as_str().unwrap();
        doc.edit(&[json!({"op":"story","edit":{"action":"set_story","id":copied_story,"text":"A new independent headline."}})]).unwrap();
        assert_ne!(doc.publication_page_preview_png("left-copy").unwrap(), left);
        assert_eq!(doc.publication_page_preview_png("left").unwrap(), left);
    }

    #[test]
    fn copy_refuses_partial_threads_nonboundary_pairs_collisions_and_missing_art() {
        let mut doc = fixture();
        let inspect = doc.inspect();
        for (spec, reason) in [
            (json!({"page":"left"}), "threaded outside"),
            (
                json!({"page":"left","scope":"spread","at_end":true}),
                "matching spread boundary",
            ),
            (
                json!({"page":"left","scope":"spread","new_ids":["right","unused"]}),
                "already used",
            ),
        ] {
            let edit = serde_json::from_value(spec.clone()).unwrap();
            assert!(
                doc.preview_publication_duplicate(&edit)
                    .unwrap_err()
                    .contains(reason)
            );
            assert!(
                doc.edit(&[json!({"op":"publication_duplicate","edit":spec})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), inspect);
        }
        let id = doc.publication_imported_artwork().unwrap()["artwork"][0]["layer"]
            .as_str()
            .unwrap()
            .to_owned();
        doc.edit(&[json!({"op":"delete","id":id})]).unwrap();
        let edit = serde_json::from_value(json!({"page":"left","scope":"spread"})).unwrap();
        assert!(
            doc.preview_publication_duplicate(&edit)
                .unwrap_err()
                .contains("imported artwork")
        );
    }
}
