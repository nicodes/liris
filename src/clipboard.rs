use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{
    AssetRecord, Assets, Document, FontPool, FontRecord, Group, Layer, LayoutValidation,
    bounds::{node_extent, parent_transform},
    groups::{Hierarchy, Matrix, Node},
};

pub const MAX_SELECTION_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_NODES: usize = 512;
const FORMAT: &str = "liris-selection";

#[derive(Serialize)]
struct Selection<'a> {
    format: &'static str,
    version: u32,
    roots: &'a [String],
    layers: &'a [Layer],
    groups: &'a [Group],
    assets: &'a Assets,
    fonts: &'a FontPool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionData {
    format: String,
    version: u32,
    roots: Vec<String>,
    layers: Vec<Layer>,
    groups: Vec<Group>,
    assets: Vec<AssetRecord>,
    fonts: Vec<FontRecord>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct PastedSelection {
    /// The destination revision on which the paste is based.
    pub revision: u64,
    /// The saved revision produced by applying this plan.
    pub next_revision: u64,
    pub ids: BTreeMap<String, String>,
    pub roots: Vec<String>,
    pub bounds: [f64; 4],
    pub layers: usize,
}

fn check_layer(layer: &Layer) -> Result<(), String> {
    let dependency = if layer.fill_token.is_some() || layer.stroke_token.is_some() {
        "linked colors; unlink the layer colors first"
    } else if layer.pattern.is_some() || !layer.effects.is_empty() || layer.envelope.is_some() {
        "a live pattern, envelope or effect; choose static artwork"
    } else if layer.instance.is_some()
        || layer.guide
        || layer.span.is_some()
        || layer.keep_area
        || !layer.keyframes.is_empty()
        || layer
            .raster
            .as_ref()
            .is_some_and(|raster| raster.is_timed() || raster.is_smart())
    {
        "a timed, guided, symbol or Smart Object layer; choose static artwork"
    } else {
        return Ok(());
    };
    Err(format!("Layer {:?} uses {dependency}", layer.id))
}

fn check_size(layers: &[Layer], groups: &[Group]) -> Result<(), String> {
    if layers.is_empty() || layers.len() + groups.len() > MAX_NODES {
        return Err(format!(
            "Copy a selection containing 1 to {MAX_NODES} layers and groups"
        ));
    }
    if layers.iter().any(|layer| layer.id.len() > 128)
        || groups.iter().any(|group| group.id.len() > 128)
    {
        return Err("Selection IDs must be at most 128 bytes".into());
    }
    Ok(())
}

pub(super) fn collect<'a>(
    document: &'a Document,
    hierarchy: &Hierarchy<'a>,
    id: &'a str,
    nodes: &mut HashSet<&'a str>,
) {
    nodes.insert(id);
    if let Node::Group(index) = hierarchy.nodes[id] {
        for member in &document.groups[index].members {
            collect(document, hierarchy, member, nodes);
        }
    }
}

pub(super) fn translated_layer(layer: &mut Layer, transform: Matrix) -> Result<(), String> {
    let matrix = transform.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
    layer.transform = (matrix != Matrix::IDENTITY).then_some(matrix);
    Ok(())
}

impl Document {
    pub(crate) fn selection_bundle(&self, requested: &[String]) -> Result<Vec<u8>, String> {
        if self.publication.is_some() {
            return Err("Copy static artwork from a document outside Publication layout".into());
        }
        let hierarchy = Hierarchy::new(self)?;
        let ids = if requested.is_empty() {
            self.selection.as_slice()
        } else {
            requested
        };
        if ids.is_empty() || ids.len() > MAX_NODES {
            return Err("Select at least one layer or group to copy".into());
        }
        let requested: HashSet<_> = ids.iter().map(|id| self.whole_id(id)).collect();
        let mut roots = HashSet::new();
        for id in requested.iter().copied() {
            if !hierarchy.nodes.contains_key(id) {
                return Err(format!("Unknown layer or group {id:?}"));
            }
            let mut child = id;
            let mut covered = false;
            while let Some(&index) = hierarchy.parents.get(child) {
                let parent = &self.groups[index];
                if requested.contains(parent.id.as_str()) {
                    covered = true;
                    break;
                }
                if parent.clip.is_some()
                    || !parent.visible
                    || parent.opacity != 1.0
                    || parent.blend != crate::Blend::pass_through()
                    || self.compounds.contains_key(&parent.id)
                    || self.components.clipboard_member(&parent.id)
                {
                    return Err(format!(
                        "Copy parent group {:?} to preserve the appearance of {id:?}",
                        parent.id
                    ));
                }
                child = &parent.id;
            }
            if !covered {
                roots.insert(id);
            }
        }
        let mut nodes = HashSet::new();
        for id in roots.iter().copied() {
            collect(self, &hierarchy, id, &mut nodes);
        }
        for id in nodes.iter().copied() {
            if self.compounds.contains_key(id)
                || self.components.clipboard_member(id)
                || self.expressions.contains_key(id)
                || self.interactions.iter().any(|entry| entry.id == id)
            {
                return Err(format!(
                    "Object {id:?} has live dependencies. Detach the component, remove its link or choose static artwork."
                ));
            }
        }

        let mut layers = Vec::new();
        for source in self
            .layers
            .iter()
            .filter(|layer| nodes.contains(layer.id.as_str()))
        {
            check_layer(source)?;
            let mut layer = source.clone();
            if roots.contains(layer.id.as_str()) {
                translated_layer(&mut layer, parent_transform(self, &hierarchy, &source.id)?)?;
            }
            layers.push(layer);
        }
        let mut groups = Vec::new();
        for source in self
            .groups
            .iter()
            .filter(|group| nodes.contains(group.id.as_str()))
        {
            if !source.keyframes.is_empty() {
                return Err(format!(
                    "Group {:?} has keys; choose static artwork",
                    source.id
                ));
            }
            let mut group = source.clone();
            if roots.contains(group.id.as_str()) {
                group.transform =
                    parent_transform(self, &hierarchy, &source.id)?.compose(group.transform)?;
            }
            groups.push(group);
        }
        check_size(&layers, &groups)?;
        let mut fragment = Self::new(1, 1)?;
        fragment.assets = self
            .assets
            .referenced_by(layers.iter(), None, &Default::default())?;
        fragment.font_assets = self.font_assets.referenced_by(&layers, &[], None)?;
        fragment.layers = layers;
        fragment.groups = groups;
        fragment.validate()?;
        let hierarchy = Hierarchy::new(&fragment)?;
        let roots = hierarchy
            .roots(&fragment)?
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let assets = &fragment.assets;
        let fonts = &fragment.font_assets;
        if assets.field_bytes() + fonts.field_bytes() > MAX_SELECTION_BYTES {
            return Err("Selection exceeds 8 MiB; copy fewer objects".into());
        }
        let bytes = serde_json::to_vec(&Selection {
            format: FORMAT,
            version: 1,
            roots: &roots,
            layers: &fragment.layers,
            groups: &fragment.groups,
            assets,
            fonts,
        })
        .map_err(|error| error.to_string())?;
        if bytes.len() > MAX_SELECTION_BYTES {
            return Err("Selection exceeds 8 MiB; copy fewer objects".into());
        }
        Ok(bytes)
    }

    pub(crate) fn with_pasted_selection(
        mut self,
        bytes: &[u8],
        offset: [f64; 2],
        revision: u64,
        next_revision: u64,
    ) -> Result<(Self, PastedSelection), String> {
        if self.publication.is_some() {
            return Err("Paste into a document outside Publication layout".into());
        }
        if bytes.len() > MAX_SELECTION_BYTES {
            return Err("Clipboard selection exceeds 8 MiB".into());
        }
        if offset.iter().any(|value| !(-1e9..=1e9).contains(value)) {
            return Err(
                "Paste offsets require finite document coordinates between -1e9 and 1e9".into(),
            );
        }
        let data: SelectionData = serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid Liris selection: {error}"))?;
        if data.format != FORMAT || data.version != 1 {
            return Err("Expected a version 1 Liris selection".into());
        }
        check_size(&data.layers, &data.groups)?;
        let mut fragment = Self::new(1, 1)?;
        fragment.layers = data.layers;
        fragment.groups = data.groups;
        for layer in &fragment.layers {
            check_layer(layer)?;
        }
        let assets = Assets::from_records(data.assets)?;
        fragment.assets =
            assets.referenced_by(fragment.layers.iter(), None, &Default::default())?;
        let fonts = FontPool::from_records(data.fonts)?;
        fragment.font_assets = fonts.referenced_by(&fragment.layers, &[], None)?;
        if assets.field_bytes() != fragment.assets.field_bytes()
            || fonts.field_bytes() != fragment.font_assets.field_bytes()
        {
            return Err("Selection contains unreferenced assets".into());
        }
        LayoutValidation::default().validate(&mut fragment.layers, &fragment.font_assets)?;
        fragment.validate()?;
        fragment.validate_frame_layout()?;
        let hierarchy = Hierarchy::new(&fragment)?;
        if hierarchy.roots(&fragment)? != data.roots {
            return Err("Clipboard root order does not match its artwork".into());
        }
        let layers = fragment.layers.len();
        let roots: HashSet<_> = data.roots.iter().map(String::as_str).collect();
        let mut occupied: HashSet<_> = self
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        let mut serial = 0;
        let mut ids: BTreeMap<_, _> = fragment
            .layers
            .iter()
            .map(|layer| &layer.id)
            .chain(fragment.groups.iter().map(|group| &group.id))
            .map(|id| {
                let fresh = loop {
                    serial += 1;
                    let candidate = format!("paste-{serial}");
                    if occupied.insert(candidate.clone())
                        && !hierarchy.nodes.contains_key(candidate.as_str())
                    {
                        break candidate;
                    }
                };
                (id.clone(), fresh)
            })
            .collect();
        // A pasted shape and its content stay one object.
        for group in &fragment.groups {
            if let Some(shape) = group.outline() {
                let name = crate::whole::content_name(&ids[shape], |name| occupied.contains(name));
                occupied.insert(name.clone());
                ids.insert(group.id.clone(), name);
            }
        }
        let shift = Matrix([1.0, 0.0, 0.0, 1.0, offset[0], offset[1]]);
        drop(hierarchy);
        for layer in &mut fragment.layers {
            if roots.contains(layer.id.as_str()) {
                translated_layer(layer, shift)?;
            }
            layer.id = ids[&layer.id].clone();
        }
        for group in &mut fragment.groups {
            if roots.contains(group.id.as_str()) {
                group.transform = shift.compose(group.transform)?;
            }
            group.id = ids[&group.id].clone();
            for id in &mut group.members {
                *id = ids[id].clone();
            }
            if let Some(id) = &mut group.clip {
                *id = ids[id].clone();
            }
            group.frame_items = std::mem::take(&mut group.frame_items)
                .into_iter()
                .map(|(id, value)| (ids[&id].clone(), value))
                .collect();
        }
        let roots: Vec<_> = data.roots.iter().map(|id| ids[id].clone()).collect();
        let hierarchy = Hierarchy::new(&fragment)?;
        let mut extent = crate::bounds::Extent::empty();
        for id in &roots {
            let bounds = node_extent(
                &fragment,
                &hierarchy,
                hierarchy.nodes[id.as_str()],
                Matrix::IDENTITY,
            )?;
            extent.include(bounds.min)?;
            extent.include(bounds.max)?;
        }
        let [x, y] = extent.min;
        let [right, bottom] = extent.max;
        let bounds = [x, y, right - x, bottom - y];
        if bounds.iter().any(|value| !value.is_finite()) {
            return Err("Pasted bounds exceed the document coordinate range".into());
        }
        drop(hierarchy);
        self.selection = fragment.layers.last().map(|layer| layer.id.clone());
        self.layers.extend(fragment.layers);
        self.groups.extend(fragment.groups);
        self.assets.merge(&fragment.assets);
        self.font_assets.merge(&fragment.font_assets);
        self.validate()?;
        self.validate_frame_layout()?;
        Ok((
            self,
            PastedSelection {
                revision,
                next_revision,
                ids,
                roots,
                bounds,
                layers,
            },
        ))
    }
}
