//! Plan independent editable copies in the shared artwork coordinate space.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Artboard, Document, Group, Layer, Shape,
    bounds::{Extent, layer_extent, parent_transform},
    groups::{Hierarchy, Matrix, Node},
};

const MAX_COPIES: usize = 256;
const MAX_BOARDS: usize = 64;
const MAX_COPY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PasteToArtboards {
    pub source: String,
    pub ids: Vec<String>,
    pub destinations: PasteBoardDestinations,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteBoardDestinations {
    All,
    Others,
    Boards(Vec<String>),
}

#[derive(Serialize)]
struct CopyId {
    source: String,
    id: String,
    name: String,
    root: bool,
}

#[derive(Serialize)]
struct Destination {
    board: String,
    name: String,
    delta: [f64; 2],
    copies: Vec<CopyId>,
}

#[derive(Serialize)]
struct PlanReport {
    source: String,
    roots: Vec<String>,
    local_bounds: [f64; 4],
    destinations: Vec<Destination>,
    copy_count: usize,
}

struct Plan {
    layers: Vec<Layer>,
    groups: Vec<Group>,
    report: PlanReport,
}

impl Plan {
    fn install(self, document: &mut Document) -> PlanReport {
        document.layers.extend(self.layers);
        document.groups.extend(self.groups);
        self.report
    }
}

impl Document {
    pub fn preview_paste_to_artboards(&self, spec: &PasteToArtboards) -> Result<Value, String> {
        let plan = self.plan_paste_to_artboards(spec)?;
        let mut candidate = self.clone();
        let report = plan.install(&mut candidate);
        candidate.validate()?;
        serde_json::to_value(report).map_err(|error| error.to_string())
    }

    pub(super) fn paste_to_artboards(&mut self, spec: &PasteToArtboards) -> Result<(), String> {
        self.plan_paste_to_artboards(spec)?.install(self);
        Ok(())
    }

    fn plan_paste_to_artboards(&self, spec: &PasteToArtboards) -> Result<Plan, String> {
        if self.publication.is_some() || self.timeline.is_some() || self.tracks.is_some() {
            return Err("Choose an ordinary static Draw or Canvas artboard project".into());
        }
        let boards = self.artboards();
        if boards.len() > MAX_BOARDS {
            return Err(format!(
                "Artboard paste reviews at most {MAX_BOARDS} artboards"
            ));
        }
        let source = boards
            .iter()
            .find(|board| board.id == spec.source)
            .ok_or_else(|| format!("Unknown source artboard {:?}", spec.source))?;
        if source.locked {
            return Err(format!("Source artboard {:?} is locked", source.id));
        }
        let destinations = destinations(&boards, source, &spec.destinations)?;
        if spec.ids.is_empty() || spec.ids.len() > MAX_COPIES {
            return Err(format!("Select between 1 and {MAX_COPIES} artwork roots"));
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut requested = BTreeSet::new();
        for id in &spec.ids {
            let id = self.resolve_selection(id)?;
            if !hierarchy.nodes.contains_key(id) {
                return Err(format!("Unknown artwork root {id:?}"));
            }
            if hierarchy.parents.contains_key(id) {
                return Err(format!(
                    "Select the complete top-level group containing {id:?}"
                ));
            }
            if !requested.insert(id) {
                return Err(format!("Artwork root {id:?} was selected more than once"));
            }
        }
        let roots: Vec<_> = hierarchy
            .roots(self)?
            .into_iter()
            .filter(|id| requested.contains(id))
            .collect();
        let mut nodes = BTreeSet::new();
        let mut extent = Extent::empty();
        for id in &roots {
            collect(self, &hierarchy, id, &mut nodes, &mut extent)?;
        }
        let copy_count = nodes.len() * destinations.len();
        if copy_count > MAX_COPIES {
            return Err(format!(
                "This selection and destination set would exceed {MAX_COPIES} copied objects"
            ));
        }
        let mut size = CopySize(MAX_COPY_BYTES / destinations.len());
        for &id in &nodes {
            let measured = match hierarchy.nodes[id] {
                Node::Layer(index) => serde_json::to_writer(&mut size, &self.layers[index]),
                Node::Group(index) => serde_json::to_writer(&mut size, &self.groups[index]),
            };
            measured.map_err(|_| "Artboard paste would exceed the 8 MiB copied artwork budget")?;
        }
        let local_min = [extent.min[0] - source.x, extent.min[1] - source.y];
        let local_max = [extent.max[0] - source.x, extent.max[1] - source.y];
        if !within(source, local_min, local_max) {
            return Err(format!(
                "Selected artwork paint bounds must fit inside source artboard {:?}",
                source.id
            ));
        }
        let local_bounds = [
            local_min[0],
            local_min[1],
            local_max[0] - local_min[0],
            local_max[1] - local_min[1],
        ];
        let mut report = PlanReport {
            source: source.id.clone(),
            roots: roots.iter().map(|id| (*id).to_owned()).collect(),
            local_bounds,
            destinations: Vec::with_capacity(destinations.len()),
            copy_count,
        };
        let mut layers = Vec::new();
        let mut groups = Vec::new();
        let mut used: BTreeSet<_> = hierarchy
            .nodes
            .keys()
            .copied()
            .chain(boards.iter().map(|board| board.id.as_str()))
            .collect();
        used.extend(self.layers.iter().filter_map(|layer| layer.name.as_deref()));
        used.extend(self.groups.iter().filter_map(|group| group.name.as_deref()));
        let mut allocated = BTreeSet::new();
        let mut ordinal = 1;
        for board in destinations {
            if board.locked {
                return Err(format!("Destination artboard {:?} is locked", board.id));
            }
            if !within(board, local_min, local_max) {
                return Err(format!(
                    "Selection does not fit destination artboard {:?}",
                    board.id
                ));
            }
            let delta = [board.x - source.x, board.y - source.y];
            let target_min = [board.x + local_min[0], board.y + local_min[1]];
            let target_max = [board.x + local_max[0], board.y + local_max[1]];
            verify_translation(board, extent, target_min, target_max, delta)?;
            let shift = Matrix([1.0, 0.0, 0.0, 1.0, delta[0], delta[1]]);
            let mut copies = Vec::with_capacity(nodes.len());
            let indices: BTreeMap<_, _> = nodes
                .iter()
                .map(|&id| {
                    let old_name = match hierarchy.nodes[id] {
                        Node::Layer(i) => self.layers[i].name.as_deref(),
                        Node::Group(i) => self.groups[i].name.as_deref(),
                    }
                    .unwrap_or(id);
                    loop {
                        let sequence = ordinal;
                        ordinal += 1;
                        let copy = format!("board-copy-{sequence}");
                        let suffix = format!(" copy {sequence}");
                        let prefix = &old_name[..old_name
                            .floor_char_boundary(crate::MAX_DISPLAY_NAME_BYTES - suffix.len())];
                        let label = format!("{prefix}{suffix}");
                        if !used.contains(copy.as_str())
                            && !used.contains(label.as_str())
                            && !allocated.contains(&copy)
                            && !allocated.contains(&label)
                        {
                            allocated.insert(copy.clone());
                            allocated.insert(label.clone());
                            let index = copies.len();
                            copies.push(CopyId {
                                source: id.into(),
                                id: copy,
                                name: label,
                                root: requested.contains(id),
                            });
                            return (id, index);
                        }
                    }
                })
                .collect();
            for layer in &self.layers {
                let Some(&index) = indices.get(layer.id.as_str()) else {
                    continue;
                };
                let entry = &copies[index];
                let mut copy = layer.clone();
                copy.id = entry.id.clone();
                copy.name = Some(entry.name.clone());
                let parent = parent_transform(self, &hierarchy, &layer.id)?;
                let original = layer_extent(layer, parent)?;
                let placed_parent = if entry.root {
                    if delta != [0.0, 0.0] {
                        crate::clipboard::translated_layer(&mut copy, shift)?;
                    }
                    parent
                } else {
                    shift.compose(parent)?
                };
                let placed = layer_extent(&copy, placed_parent)?;
                if original
                    .min
                    .into_iter()
                    .chain(original.max)
                    .zip(placed.min.into_iter().chain(placed.max))
                    .enumerate()
                    .any(|(i, (before, after))| (after - (before + delta[i % 2])).abs() > 1.0e-7)
                {
                    return Err(format!(
                        "Translation of {:?} would lose geometric precision",
                        layer.id
                    ));
                }
                let paint = paint_extent(&copy, placed_parent, placed)?;
                verify_paint_position(board, &boards, &layer.id, paint)?;
                copy.validate()?;
                layers.push(copy);
            }
            for group in &self.groups {
                let Some(&index) = indices.get(group.id.as_str()) else {
                    continue;
                };
                let entry = &copies[index];
                let mut copy = group.clone();
                copy.id = entry.id.clone();
                copy.name = Some(entry.name.clone());
                copy.members = group
                    .members
                    .iter()
                    .map(|id| copies[indices[id.as_str()]].id.clone())
                    .collect();
                if entry.root && delta != [0.0, 0.0] {
                    copy.transform = shift.compose(copy.transform)?;
                }
                groups.push(copy);
            }
            report.destinations.push(Destination {
                board: board.id.clone(),
                name: board.name.clone(),
                delta,
                copies,
            });
        }
        Ok(Plan {
            layers,
            groups,
            report,
        })
    }
}

fn within(board: &Artboard, min: [f64; 2], max: [f64; 2]) -> bool {
    min.into_iter()
        .zip(max)
        .zip([board.width, board.height])
        .all(|((lo, hi), size)| lo >= 0.0 && hi >= lo && hi <= size)
}

fn verify_translation(
    board: &Artboard,
    source: Extent,
    target_min: [f64; 2],
    target_max: [f64; 2],
    delta: [f64; 2],
) -> Result<(), String> {
    let Extent {
        min: start,
        max: end,
    } = source;
    for axis in 0..2 {
        let lo = start[axis] + delta[axis];
        let hi = end[axis] + delta[axis];
        if ![lo, hi, target_min[axis], target_max[axis]]
            .into_iter()
            .all(f64::is_finite)
            || (lo - target_min[axis]).abs() > 1.0e-7
            || (hi - target_max[axis]).abs() > 1.0e-7
            || (hi - lo - (end[axis] - start[axis])).abs() > 1.0e-7
        {
            return Err(format!(
                "Translation to {:?} would lose artwork precision",
                board.id
            ));
        }
    }
    Ok(())
}

fn verify_paint_position(
    board: &Artboard,
    boards: &[Artboard],
    layer: &str,
    paint: Extent,
) -> Result<(), String> {
    let Extent { min, max } = paint;
    let local_min = [min[0] - board.x, min[1] - board.y];
    let local_max = [max[0] - board.x, max[1] - board.y];
    if !within(board, local_min, local_max) {
        return Err(format!(
            "Paint bounds of {layer:?} do not fit artboard {:?}",
            board.id
        ));
    }
    if let Some(other) = boards.iter().find(|other| {
        other.id != board.id
            && min[0] < other.x + other.width
            && max[0] > other.x
            && min[1] < other.y + other.height
            && max[1] > other.y
    }) {
        return Err(format!(
            "Paint bounds of {layer:?} on artboard {:?} overlap artboard {:?}",
            board.id, other.id
        ));
    }
    Ok(())
}

fn destinations<'a>(
    boards: &'a [Artboard],
    source: &Artboard,
    spec: &PasteBoardDestinations,
) -> Result<Vec<&'a Artboard>, String> {
    let mut explicit = BTreeSet::new();
    if let PasteBoardDestinations::Boards(ids) = spec {
        for id in ids {
            if !explicit.insert(id.as_str()) || !boards.iter().any(|board| board.id == *id) {
                return Err(format!("Unknown or repeated destination artboard {id:?}"));
            }
        }
    }
    let result: Vec<_> = boards
        .iter()
        .filter(|board| match spec {
            PasteBoardDestinations::All => true,
            PasteBoardDestinations::Others => board.id != source.id,
            PasteBoardDestinations::Boards(_) => explicit.contains(board.id.as_str()),
        })
        .collect();
    if result.is_empty() {
        return Err("Choose at least one destination artboard".into());
    }
    Ok(result)
}

fn collect<'a>(
    doc: &'a Document,
    hierarchy: &Hierarchy<'a>,
    id: &'a str,
    nodes: &mut BTreeSet<&'a str>,
    extent: &mut Extent,
) -> Result<(), String> {
    nodes.insert(id);
    if nodes.len() > MAX_COPIES {
        return Err(format!(
            "Selection exceeds the {MAX_COPIES}-object paste limit"
        ));
    }
    if doc.compounds.contains_key(id)
        || doc.components.clipboard_member(id)
        || doc
            .interactions
            .iter()
            .any(|interaction| interaction.id == id)
        || doc.expressions.contains_key(id)
        || doc.motion_controlled_layer(id)
        || doc.has_linked_audio(id)
        || doc.level_controls.contains_key(id)
    {
        return Err(format!(
            "Detach derived or interactive artwork {id:?} before pasting to artboards"
        ));
    }
    match hierarchy.nodes[id] {
        Node::Layer(index) => {
            let layer = &doc.layers[index];
            layer.require_unlocked()?;
            if !layer.visible
                || layer.guide
                || matches!(layer.kind, Shape::Raster)
                || layer.instance.is_some()
                || layer.adjustment.is_some()
                || layer.envelope.is_some()
                || layer.span.is_some()
                || !layer.keyframes.is_empty()
                || !layer.effects.is_empty()
            {
                return Err(format!(
                    "Artboard paste needs visible static vector artwork without live effects on {id:?}"
                ));
            }
            let parent = parent_transform(doc, hierarchy, id)?;
            let paint = paint_extent(layer, parent, layer_extent(layer, parent)?)?;
            extent.include(paint.min)?;
            extent.include(paint.max)?;
        }
        Node::Group(index) => {
            let group = &doc.groups[index];
            if !group.visible
                || group.object_blend.is_some()
                || group.frame.is_some()
                || group.clip.is_some()
                || !group.keyframes.is_empty()
            {
                return Err(format!(
                    "Artboard paste supports visible ordinary groups without keys. Expand or unclip {id:?} first."
                ));
            }
            for child in &group.members {
                collect(doc, hierarchy, child, nodes, extent)?;
            }
        }
    }
    Ok(())
}

fn paint_extent(layer: &Layer, parent: Matrix, bounds: Extent) -> Result<Extent, String> {
    let mut paint = Extent::empty();
    let pad =
        if layer.stroke_width > 0.0 && (layer.stroke != "none" || layer.stroke_token.is_some()) {
            let world = parent.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
            let [a, b, c, d, ..] = world.0;
            let scale = 1.0_f64.max(a.abs() + c.abs()).max(b.abs() + d.abs());
            let path_scale = layer
                .view_width
                .zip(layer.view_height)
                .map_or(1.0, |(w, h)| {
                    1.0_f64.max(layer.width / w).max(layer.height / h)
                });
            layer.stroke_width
                * layer.ink_reach()
                * layer.stroke_style.miter_limit.max(2.0)
                * 0.5
                * scale
                * path_scale
        } else {
            0.0
        };
    paint.include(bounds.min.map(|value| value - pad))?;
    paint.include(bounds.max.map(|value| value + pad))?;
    Ok(paint)
}

struct CopySize(usize);

impl std::io::Write for CopySize {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other("copy budget"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Document {
        let mut doc = Document::new(120, 74).unwrap();
        doc.edit(&[
            json!({"op":"add_board","id":"wide","name":"Wide","x":160,"y":35,"width":120,"height":74}),
            json!({"op":"add_board","id":"narrow","name":"Narrow","x":-140,"y":96,"width":70,"height":50}),
            json!({"op":"create","id":"a","kind":"rectangle","x":12,"y":18,"width":26,"height":16,"fill":"#aa6633"}),
            json!({"op":"create","id":"b","kind":"ellipse","x":42,"y":26,"width":12,"height":10,"fill":"#225566"}),
            json!({"op":"group","id":"pair","members":["a","b"]}),
            json!({"op":"create","id":"board-copy-1","kind":"rectangle","x":110,"y":0,"width":1,"height":1}),
            json!({"op":"set","id":"board-copy-1","name":"a copy 2"}),
        ]).unwrap();
        doc
    }

    #[test]
    fn plans_unique_ids_and_clones_a_group_on_each_non_source_board() {
        let mut doc = fixture();
        let initial = doc.inspect();
        let spec = json!({"source":"main","ids":["pair"],"destinations":"others"});
        let plan = doc
            .preview_paste_to_artboards(&serde_json::from_value(spec.clone()).unwrap())
            .unwrap();
        assert_eq!(doc.inspect(), initial);
        assert_eq!(plan["copy_count"], 6);
        assert_eq!(plan["local_bounds"], json!([12.0, 18.0, 42.0, 18.0]));
        assert_eq!(plan["destinations"][0]["delta"], json!([160.0, 35.0]));
        assert_eq!(plan["destinations"][1]["delta"], json!([-140.0, 96.0]));
        assert_eq!(plan["destinations"][0]["copies"][0]["id"], "board-copy-3");
        doc.edit(&[json!({"op":"paste_to_artboards","spec":spec})])
            .unwrap();
        let reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        let name = plan["destinations"][0]["copies"][0]["id"].as_str().unwrap();
        assert_eq!(reopened.bounds(name).unwrap().x, 172.0);
        assert_eq!(reopened.bounds(name).unwrap().y, 53.0);
        assert_eq!(reopened.bounds("a").unwrap().x, 12.0);
        let group = plan["destinations"][1]["copies"][2]["id"].as_str().unwrap();
        assert_eq!(reopened.bounds(group).unwrap().x, -128.0);
        assert_eq!(reopened.bounds(group).unwrap().y, 114.0);
        doc.edit(&[json!({"op":"set","id":name,"fill":"#101010"})])
            .unwrap();
        assert_eq!(doc.layers[0].fill, "#aa6633");
    }

    #[test]
    fn preview_and_apply_refuse_the_same_aggregate_dash_budget() {
        let mut doc = Document::from_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                <rect id="a" x="10" y="10" width="50" height="50" fill="#aa0000"
                      stroke="#000000" stroke-width="1" stroke-dasharray="0.002 0.002"/>
            </svg>"##,
        )
        .unwrap();
        doc.edit(&[json!({"op":"add_board","id":"target","name":"Target","x":220,"y":0,"width":100,"height":100})]).unwrap();
        let spec = json!({"source":"main","ids":["a"],"destinations":"others"});
        let before = doc.inspect();
        let preview = doc
            .preview_paste_to_artboards(&serde_json::from_value(spec.clone()).unwrap())
            .unwrap_err();
        let applied = doc
            .edit(&[json!({"op":"paste_to_artboards","spec":spec})])
            .unwrap_err();
        assert!(preview.contains("stroke dash work exceeds"));
        assert_eq!(preview, applied);
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn nested_group_gap_is_safe_but_a_leaf_touching_another_board_is_refused() {
        let mut doc = Document::new(100, 100).unwrap();
        doc.edit(&[
            json!({"op":"add_board","id":"target","name":"Target","x":200,"y":0,"width":100,"height":100}),
            json!({"op":"add_board","id":"gap","name":"Gap","x":245,"y":35,"width":10,"height":20}),
            json!({"op":"create","id":"a","kind":"rectangle","x":2,"y":40,"width":6,"height":6,"fill":"#aa0000"}),
            json!({"op":"create","id":"b","kind":"rectangle","x":90,"y":40,"width":6,"height":6,"fill":"#0000aa"}),
            json!({"op":"create","id":"c","kind":"rectangle","x":11,"y":42,"width":6,"height":6,"fill":"#008800"}),
            json!({"op":"group","id":"child","members":["a","c"]}),
            json!({"op":"group","id":"parent","members":["child","b"]}),
        ]).unwrap();
        let spec = json!({"source":"main","ids":["parent"],"destinations":{"boards":["target"]}});
        let review = doc
            .preview_paste_to_artboards(&serde_json::from_value(spec.clone()).unwrap())
            .unwrap();
        assert_eq!(review["copy_count"], 5);
        let mut edited = doc.clone();
        edited
            .edit(&[json!({"op":"paste_to_artboards","spec":spec.clone()})])
            .unwrap();
        let map: BTreeMap<_, _> = review["destinations"][0]["copies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["source"].as_str().unwrap(),
                    entry["id"].as_str().unwrap(),
                )
            })
            .collect();
        let groups: BTreeMap<_, _> = edited
            .groups
            .iter()
            .map(|group| {
                (
                    group.id.as_str(),
                    group.members.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect();
        // Grouping follows the existing paint order, independent of selection order.
        assert_eq!(groups["parent"], ["b", "child"]);
        assert_eq!(groups[map["parent"]], [map["b"], map["child"]]);
        assert_eq!(groups[map["child"]], [map["a"], map["c"]]);

        doc.edit(&[json!({"op":"set_board","id":"gap","x":205})])
            .unwrap();
        let before = doc.inspect();
        let error = doc
            .preview_paste_to_artboards(&serde_json::from_value(spec.clone()).unwrap())
            .unwrap_err();
        assert_eq!(
            error,
            "Paint bounds of \"a\" on artboard \"target\" overlap artboard \"gap\""
        );
        assert_eq!(
            doc.edit(&[json!({"op":"paste_to_artboards","spec":spec})])
                .unwrap_err(),
            format!("change 1: {error}")
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn locked_spilling_repeated_and_overlapping_targets_fail_atomically() {
        let mut doc = fixture();
        doc.edit(&[json!({"op":"set_board","id":"narrow","locked":true})])
            .unwrap();
        let before = doc.inspect();
        let all = json!({"source":"main","ids":["pair"],"destinations":"all"});
        let locked = doc
            .edit(&[json!({"op":"paste_to_artboards","spec":all.clone()})])
            .unwrap_err();
        assert!(locked.contains("locked"));
        assert_eq!(doc.inspect(), before);
        let resize = doc
            .edit(&[json!({"op":"set_board","id":"narrow","locked":false,"width":45})])
            .unwrap_err();
        assert!(resize.contains("locked"));
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"set_board","id":"narrow","locked":false})])
            .unwrap();
        doc.edit(&[json!({"op":"set_board","id":"narrow","width":45})])
            .unwrap();
        let before = doc.inspect();
        let small = doc
            .edit(&[json!({"op":"paste_to_artboards","spec":all.clone()})])
            .unwrap_err();
        assert!(small.contains("does not fit"));
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"set_board","id":"narrow","width":70,"x":160,"y":35})])
            .unwrap();
        let overlap = doc
            .edit(&[json!({"op":"paste_to_artboards","spec":all})])
            .unwrap_err();
        assert!(overlap.contains("overlap artboard"));
        for spec in [
            json!({"source":"main","ids":["a"],"destinations":"others"}),
            json!({"source":"main","ids":["pair","pair"],"destinations":"others"}),
            json!({"source":"main","ids":["pair"],"destinations":{"boards":["wide","wide"]}}),
        ] {
            assert!(
                doc.preview_paste_to_artboards(&serde_json::from_value(spec).unwrap())
                    .is_err()
            );
        }
    }
}
