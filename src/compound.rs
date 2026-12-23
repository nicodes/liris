//! Source-preserving Draw compounds and ordered Pathfinder operations.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    Blend, Change, Document, FillRule, Layer, PathData, Shape,
    boolean::geometry::{self, Geometry, multipath},
    groups::{Group, Hierarchy, Matrix, Node},
    presentation, valid_layer_id,
};

const MAX_COMPOUNDS: usize = 24;
pub(super) const MAX_MEMBER_CHANGES: usize = 128;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CompoundMode {
    #[default]
    Add,
    Subtract,
    Intersect,
    Exclude,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum PathfinderMode {
    Divide,
    Trim,
    Crop,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Compound {
    sources: String,
    result: String,
    modes: BTreeMap<String, CompoundMode>,
}

type Signature = [u8; 32];

#[derive(Default)]
pub(super) struct CompoundGuard {
    source: BTreeMap<String, Signature>,
    result: BTreeMap<String, Signature>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum CompoundEdit {
    Create {
        id: String,
        members: Vec<String>,
        #[serde(default)]
        mode: CompoundMode,
        name: Option<String>,
    },
    SetMode {
        id: String,
        member: Option<String>,
        mode: CompoundMode,
    },
    MoveMember {
        id: String,
        member: String,
        at: usize,
    },
    Release {
        id: String,
    },
    Expand {
        id: String,
    },
    Pathfinder {
        id: String,
        members: Vec<String>,
        mode: PathfinderMode,
    },
}

impl CompoundEdit {
    pub(super) fn work(&self) -> usize {
        match self {
            Self::Create { members, .. } => members.len(),
            Self::Pathfinder { members, .. } => members.len() + 8,
            Self::SetMode { .. } | Self::MoveMember { .. } => multipath::MAX_OPERANDS,
            Self::Release { .. } | Self::Expand { .. } => 1,
        }
    }

    pub(super) fn resolve_initial(&mut self, doc: &Document) -> Result<(), String> {
        match self {
            Self::Create { members, .. } | Self::Pathfinder { members, .. } => {
                doc.resolve_member_selections(members)
            }
            Self::SetMode { id, member, .. } => {
                resolve(doc, id)?;
                if let Some(member) = member {
                    resolve(doc, member)?;
                }
                Ok(())
            }
            Self::MoveMember { id, member, .. } => {
                resolve(doc, id)?;
                resolve(doc, member)
            }
            Self::Release { id } | Self::Expand { id } => resolve(doc, id),
        }
    }
}

fn resolve(doc: &Document, id: &mut String) -> Result<(), String> {
    if id == "@selection" {
        *id = doc.resolve_selection(id)?.to_owned();
    }
    Ok(())
}

impl Document {
    /// Reports whether the Draw artwork retains editable compound members.
    pub fn has_draw_compounds(&self) -> bool {
        !self.compounds.is_empty()
    }

    pub(super) fn is_compound_source_group(&self, id: &str) -> bool {
        self.compounds
            .values()
            .any(|compound| compound.sources == id)
    }

    /// Reads the original member IDs in paint order, live mode, and projected result status.
    pub fn draw_compounds(&self, target: Option<&str>) -> Result<Value, String> {
        let tree = Hierarchy::new(self)?;
        let target = target.map(|id| self.resolve_selection(id)).transpose()?;
        let key = target.map(|id| self.compound_id(id)).transpose()?;
        let mut compounds = Vec::new();
        for (id, compound) in &self.compounds {
            if key.is_some_and(|key| key != id) {
                continue;
            }
            let root = &self.groups[tree.group_index(id)?];
            let sources = &self.groups[tree.group_index(&compound.sources)?];
            let result = &self.layers[self.layer_index(&compound.result)?];
            let members = sources
                .members
                .iter()
                .map(|id| {
                    let layer = &self.layers[self.layer_index(id)?];
                    Ok(
                        json!({"id":id,"name":layer.name.as_deref().unwrap_or(id),"kind":layer.kind,
                    "mode":compound.modes[id],"visible":layer.visible,"locked":layer.locked}),
                    )
                })
                .collect::<Result<Vec<_>, String>>()?;
            compounds.push(json!({
                "id":id,"name":root.name.as_deref().unwrap_or(id),"members":members,
                "result":compound.result,"source_group":compound.sources,"empty":!result.visible,
                "bounds":result.visible.then(||self.bounds(&compound.result)).transpose()?,
            }));
        }
        Ok(json!({"compounds":compounds}))
    }

    fn compound_id<'a>(&'a self, id: &str) -> Result<&'a str, String> {
        self.compounds
            .iter()
            .find(|(key, entry)| *key == id || entry.result == id || entry.modes.contains_key(id))
            .map(|(id, _)| id.as_str())
            .ok_or_else(|| format!("unknown Draw compound {id:?}"))
    }

    pub(super) fn compound_result(&self, id: &str) -> Option<&str> {
        self.compounds.get(id).map(|entry| entry.result.as_str())
    }

    pub(super) fn component_incompatible_compound_node(&self, id: &str) -> bool {
        self.compounds.contains_key(id)
            || self.compounds.values().any(|compound| {
                compound.sources == id || compound.result == id || compound.modes.contains_key(id)
            })
    }

    pub(super) fn validate_compound_structure(&self) -> Result<(), String> {
        if self.compounds.is_empty() {
            return Ok(());
        }
        if self.compounds.len() > MAX_COMPOUNDS {
            return Err(format!(
                "a project supports at most {MAX_COMPOUNDS} live Draw compounds"
            ));
        }
        let tree = Hierarchy::new(self)?;
        let mut private = BTreeSet::new();
        for (id, compound) in &self.compounds {
            let root = &self.groups[tree.group_index(id)?];
            let originals = &self.groups[tree.group_index(&compound.sources)?];
            let result = &self.layers[self.layer_index(&compound.result)?];
            if root.clip.is_some()
                || root.frame.is_some()
                || root.members != [compound.sources.as_str(), compound.result.as_str()]
                || originals.visible
                || originals.opacity != 1.0
                || !originals.blend.is_pass_through()
                || originals.clip.is_some()
                || originals.frame.is_some()
                || originals.transform != Matrix::IDENTITY
                || originals.name.is_some()
                || !matches!(result.kind, Shape::Path)
                || !private.insert(compound.sources.as_str())
                || !private.insert(compound.result.as_str())
                || !private.insert(id.as_str())
            {
                return Err(
                    "compound structure is managed by Draw; release or expand it first".into(),
                );
            }
            if compound.modes.len() != originals.members.len()
                || !(2..=multipath::MAX_OPERANDS).contains(&originals.members.len())
            {
                return Err("Draw compound member count is invalid".into());
            }
            for member in &originals.members {
                if !compound.modes.contains_key(member) || !private.insert(member.as_str()) {
                    return Err("Draw compound must retain its original member identities".into());
                }
                check_operand(&self.layers[self.layer_index(member)?])?;
            }
            if tree
                .parents
                .get(id.as_str())
                .is_some_and(|&parent| self.groups[parent].frame.is_some())
            {
                return Err("live Draw compounds cannot be placed directly inside a Canvas auto-layout frame".into());
            }
        }
        Ok(())
    }

    pub(super) fn compound_guard(&self) -> Result<CompoundGuard, String> {
        let mut guard = CompoundGuard::default();
        if self.compounds.is_empty() {
            return Ok(guard);
        }
        let tree = Hierarchy::new(self)?;
        for (id, compound) in &self.compounds {
            let originals = &self.groups[tree.group_index(&compound.sources)?];
            let sources = originals
                .members
                .iter()
                .map(|id| self.layer_index(id).map(|index| &self.layers[index]))
                .collect::<Result<Vec<_>, _>>()?;
            guard
                .source
                .insert(id.clone(), signature(&(sources, &compound.modes))?);
            guard.result.insert(
                id.clone(),
                signature(&self.layers[self.layer_index(&compound.result)?])?,
            );
        }
        Ok(guard)
    }

    pub(super) fn guard_compound_duplicate(&self, id: &str) -> Result<(), String> {
        if self.compounds.is_empty() {
            return Ok(());
        }
        let tree = Hierarchy::new(self)?;
        for (root, compound) in &self.compounds {
            if compound.result == id || compound.sources == id || compound.modes.contains_key(id) {
                return Err(
                    "release or expand the compound before duplicating managed artwork".into(),
                );
            }
            let mut child = root.as_str();
            loop {
                if child == id {
                    return Err(
                        "release or expand nested compounds before duplicating this artwork".into(),
                    );
                }
                let Some(&parent) = tree.parents.get(child) else {
                    break;
                };
                child = &self.groups[parent].id;
            }
        }
        Ok(())
    }

    pub(super) fn settle_compounds(
        &mut self,
        guard: &CompoundGuard,
        trust_result: bool,
        work: &mut usize,
    ) -> Result<bool, String> {
        self.validate_compound_structure()?;
        let actual = self.compound_guard()?;
        if !trust_result && actual.result != guard.result {
            return Err(
                "edit the compound members or expand the result before direct path edits".into(),
            );
        }
        let dirty = actual
            .source
            .iter()
            .filter(|(id, value)| guard.source.get(*id) != Some(*value))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in &dirty {
            *work += self.compounds[id].modes.len();
            if *work > MAX_MEMBER_CHANGES {
                return Err("batch exceeds the Draw compound recompute budget".into());
            }
            self.rebuild_compound(id)?;
        }
        Ok(!dirty.is_empty())
    }

    pub(super) fn refresh_loaded_compounds(&mut self) -> Result<(), String> {
        self.validate_compound_structure()?;
        let ids = self.compounds.keys().cloned().collect::<Vec<_>>();
        for id in ids {
            self.rebuild_compound(&id)?;
        }
        Ok(())
    }

    fn rebuild_compound(&mut self, id: &str) -> Result<(), String> {
        let compound = &self.compounds[id];
        let index = Hierarchy::new(self)?.group_index(&compound.sources)?;
        let sources = &self.groups[index];
        let layers = sources
            .members
            .iter()
            .map(|id| self.layer_index(id).map(|index| &self.layers[index]))
            .collect::<Result<Vec<_>, _>>()?;
        let shown = layers
            .iter()
            .copied()
            .filter(|layer| layer.visible)
            .collect::<Vec<_>>();
        let modes = shown
            .iter()
            .map(|layer| compound.modes[&layer.id])
            .collect::<Vec<_>>();
        let result = if shown.is_empty() {
            None
        } else {
            multipath::compound(&shown, &modes)?
        };
        let paint = if layers
            .iter()
            .skip(1)
            .all(|layer| compound.modes[&layer.id] == CompoundMode::Subtract)
        {
            layers[0]
        } else {
            layers[layers.len() - 1]
        };
        let layer = project_result(compound.result.clone(), paint, result, false)?;
        let index = self.layer_index(&compound.result)?;
        self.layers[index] = layer;
        Ok(())
    }

    pub(super) fn edit_compound(&mut self, edit: CompoundEdit) -> Result<(), String> {
        match edit {
            CompoundEdit::Create {
                id,
                members,
                mode,
                name,
            } => self.make_compound(id, &members, mode, name),
            CompoundEdit::SetMode { id, member, mode } => {
                let id = self.compound_id(&id)?.to_owned();
                if let Some(member) = member {
                    self.layers[self.layer_index(&member)?].require_unlocked()?;
                    let compound = self.compounds.get_mut(&id).expect("known compound");
                    *compound
                        .modes
                        .get_mut(&member)
                        .ok_or("unknown compound member")? = mode;
                } else {
                    Hierarchy::new(self)?.unlocked(self, &id)?;
                    self.compounds
                        .get_mut(&id)
                        .expect("known compound")
                        .modes
                        .values_mut()
                        .for_each(|value| *value = mode);
                }
                self.rebuild_compound(&id)
            }
            CompoundEdit::MoveMember { id, member, at } => {
                self.move_compound_member(&id, &member, at)
            }
            CompoundEdit::Release { id } => self.finish_compound(&id, false),
            CompoundEdit::Expand { id } => self.finish_compound(&id, true),
            CompoundEdit::Pathfinder { id, members, mode } => self.pathfinder(id, &members, mode),
        }
    }

    fn make_compound(
        &mut self,
        id: String,
        requested: &[String],
        mode: CompoundMode,
        name: Option<String>,
    ) -> Result<(), String> {
        if self.compounds.len() >= MAX_COMPOUNDS {
            return Err(format!(
                "a project supports at most {MAX_COMPOUNDS} live Draw compounds"
            ));
        }
        let tree = Hierarchy::new(self)?;
        let members = OperandSet::new(self, &tree, requested, false)?;
        let source_id = format!("{id}-sources");
        let result_id = format!("{id}-result");
        for key in [&id, &source_id, &result_id] {
            available_id(&tree, key)?;
        }
        if let Some(name) = &name {
            presentation::validate_name(name)?;
        }
        let modes = members
            .picks
            .iter()
            .map(|id| (id.clone(), mode))
            .collect::<BTreeMap<_, _>>();
        let base = &self.layers[self.layer_index(&members.picks[0])?];
        let layer = project_result(result_id.clone(), base, None, false)?;
        let mut roots = members.replace(self, &id);
        self.layers.push(layer);
        self.groups
            .push(group(source_id.clone(), members.picks, None, false));
        self.groups.push(group(
            id.clone(),
            vec![source_id.clone(), result_id.clone()],
            name,
            true,
        ));
        self.compounds.insert(
            id.clone(),
            Compound {
                sources: source_id,
                result: result_id.clone(),
                modes,
            },
        );
        if roots.is_empty() {
            roots.push(id.clone());
        }
        self.reorder_leaves(&roots)?;
        self.rebuild_compound(&id)?;
        self.selection = Some(result_id);
        Ok(())
    }

    fn move_compound_member(
        &mut self,
        target: &str,
        member: &str,
        at: usize,
    ) -> Result<(), String> {
        let id = self.compound_id(target)?.to_owned();
        let sources = self.compounds[&id].sources.clone();
        let tree = Hierarchy::new(self)?;
        tree.unlocked(self, &id)?;
        let roots = root_ids(self, &tree)?;
        let index = tree.group_index(&sources)?;
        let members = &mut self.groups[index].members;
        if at == 0 || at > members.len() {
            return Err("compound member order is one-based from back to front".into());
        }
        let from = members
            .iter()
            .position(|id| id == member)
            .ok_or("unknown compound member")?;
        let value = members.remove(from);
        members.insert(at - 1, value);
        self.reorder_leaves(&roots)?;
        self.rebuild_compound(&id)
    }

    fn finish_compound(&mut self, target: &str, expand: bool) -> Result<(), String> {
        let id = self.compound_id(target)?.to_owned();
        let compound = self.compounds[&id].clone();
        let tree = Hierarchy::new(self)?;
        tree.unlocked(self, &id)?;
        let root_index = tree.group_index(&id)?;
        let root = self.groups[root_index].clone();
        let originals = self.groups[tree.group_index(&compound.sources)?]
            .members
            .clone();
        let result_index = self.layer_index(&compound.result)?;
        let parent = tree.parents.get(id.as_str()).copied();
        let mut roots = root_ids(self, &tree)?;
        let mut remove = BTreeSet::new();
        let replacement = if expand {
            if !self.layers[result_index].visible {
                return Err(
                    "an empty compound has no path to expand; change its members or release it"
                        .into(),
                );
            }
            let layer = &mut self.layers[result_index];
            layer.id = id.clone();
            layer.name = root.name;
            layer.opacity *= root.opacity;
            layer.visible &= root.visible;
            if !root.blend.is_pass_through() {
                layer.blend = root.blend;
            }
            layer.transform = (root.transform != Matrix::IDENTITY).then_some(root.transform);
            remove.extend(originals);
            vec![id.clone()]
        } else {
            if !root.visible || root.opacity != 1.0 || !root.blend.is_pass_through() {
                return Err("reset compound visibility, opacity and blending before releasing its original members".into());
            }
            for member in &originals {
                let index = self.layer_index(member)?;
                self.transform_node(Node::Layer(index), root.transform)?;
            }
            remove.insert(compound.result.clone());
            originals
        };
        let siblings = parent.map_or(&mut roots, |parent| &mut self.groups[parent].members);
        let at = siblings
            .iter()
            .position(|key| key == &id)
            .ok_or("missing Draw compound slot")?;
        siblings.splice(at..=at, replacement.iter().cloned());
        self.interactions.retain_mut(|interaction| {
            if interaction.id == compound.result {
                if !expand {
                    return false;
                }
                interaction.id.clone_from(&id);
            }
            !remove.contains(&interaction.id)
        });
        self.layers.retain(|layer| !remove.contains(&layer.id));
        self.groups
            .retain(|group| group.id != id && group.id != compound.sources);
        self.compounds.remove(&id);
        self.selection = replacement.last().cloned();
        self.reorder_leaves(&roots)
    }

    fn pathfinder(
        &mut self,
        id: String,
        requested: &[String],
        mode: PathfinderMode,
    ) -> Result<(), String> {
        let tree = Hierarchy::new(self)?;
        let operands = OperandSet::new(self, &tree, requested, true)?;
        available_id(&tree, &id)?;
        let layers = operands
            .picks
            .iter()
            .map(|id| self.layer_index(id).map(|index| &self.layers[index]))
            .collect::<Result<Vec<_>, _>>()?;
        let fragments = multipath::pathfinder(&layers, mode)?;
        let mut pieces = Vec::with_capacity(fragments.len());
        for (fragment, (paint, geometry)) in fragments.into_iter().enumerate() {
            let key = format!("{id}-{}", fragment + 1);
            available_id(&tree, &key)?;
            pieces.push(project_result(
                key,
                layers[paint],
                Some(geometry),
                !matches!(mode, PathfinderMode::Divide),
            )?);
        }
        let roots = operands.replace(self, &id);
        let picks = operands.picks.iter().collect::<BTreeSet<_>>();
        self.interactions
            .retain(|interaction| !picks.contains(&interaction.id));
        self.layers.retain(|layer| !picks.contains(&layer.id));
        let members = pieces
            .iter()
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();
        self.selection = members.last().cloned();
        self.layers.extend(pieces);
        self.groups.push(group(id, members, None, true));
        self.reorder_leaves(&roots)
    }
}

struct OperandSet {
    siblings: Vec<String>,
    roots: Vec<String>,
    parent: Option<usize>,
    picks: Vec<String>,
}

impl OperandSet {
    fn new(
        doc: &Document,
        tree: &Hierarchy<'_>,
        requested: &[String],
        split: bool,
    ) -> Result<Self, String> {
        let selected = requested
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        if selected.len() != requested.len()
            || !(2..=multipath::MAX_OPERANDS).contains(&selected.len())
        {
            return Err(format!(
                "choose 2 to {} distinct vector members",
                multipath::MAX_OPERANDS
            ));
        }
        let parent = tree.parents.get(requested[0].as_str()).copied();
        if let Some(parent) = parent
            && (doc.groups[parent].frame.is_some() || doc.groups[parent].clip.is_some())
        {
            return Err("choose siblings outside clipping groups and auto-layout frames".into());
        }
        for member in &selected {
            let layer = &doc.layers[doc.layer_index(member)?];
            if tree.parents.get(member).copied() != parent
                || doc.component_incompatible_compound_node(member)
            {
                return Err(
                    "compound operands must be sibling vector layers outside existing compounds"
                        .into(),
                );
            }
            layer.require_unlocked()?;
            check_operand(layer)?;
            if !layer.visible || layer.opacity == 0.0 {
                return Err(format!("operand {member:?} must be visible"));
            }
            if split && layer.d.as_ref().is_some_and(|path| !closed_contours(path)) {
                return Err("Pathfinder Divide, Trim and Crop require closed vector paths".into());
            }
        }
        let roots = root_ids(doc, tree)?;
        let siblings = parent.map_or_else(
            || roots.clone(),
            |parent| doc.groups[parent].members.clone(),
        );
        let picks = siblings
            .iter()
            .filter(|id| selected.contains(id.as_str()))
            .cloned()
            .collect();
        Ok(Self {
            siblings,
            roots,
            parent,
            picks,
        })
    }

    fn replace(&self, doc: &mut Document, id: &str) -> Vec<String> {
        let last = self
            .siblings
            .iter()
            .rposition(|sibling| self.picks.contains(sibling))
            .expect("selected siblings");
        let mut replacement = Vec::with_capacity(self.siblings.len() + 1);
        for (index, sibling) in self.siblings.iter().enumerate() {
            if !self.picks.contains(sibling) {
                replacement.push(sibling.clone());
            }
            if index == last {
                replacement.push(id.to_owned());
            }
        }
        if let Some(parent) = self.parent {
            doc.groups[parent].members = replacement;
            self.roots.clone()
        } else {
            replacement
        }
    }
}

fn root_ids(doc: &Document, hierarchy: &Hierarchy<'_>) -> Result<Vec<String>, String> {
    Ok(hierarchy
        .roots(doc)?
        .into_iter()
        .map(str::to_owned)
        .collect())
}

fn available_id(tree: &Hierarchy<'_>, id: &str) -> Result<(), String> {
    if id.len() > 112 || !valid_layer_id(id) || tree.nodes.contains_key(id) {
        return Err(format!("invalid or already used Draw compound ID {id:?}"));
    }
    Ok(())
}

fn group(id: String, members: Vec<String>, name: Option<String>, visible: bool) -> Group {
    Group {
        keyframes: Vec::new(),
        effects: Vec::new(),
        envelope: None,
        object_blend: None,
        id,
        members,
        name,
        visible,
        transform: Matrix::IDENTITY,
        clip: None,
        frame: None,
        frame_items: BTreeMap::new(),
        blend: Blend::PassThrough,
        opacity: 1.0,
    }
}

fn closed_contours(path: &PathData) -> bool {
    let mut open = false;
    for segment in path.segments() {
        match segment.command {
            b'M' if open => return false,
            b'M' => open = true,
            b'Z' => open = false,
            _ => {}
        }
    }
    !open
}

fn check_operand(layer: &Layer) -> Result<(), String> {
    if matches!(layer.kind, Shape::Raster)
        || layer.typography.is_some()
        || layer.instance.is_some()
        || layer.gradient.is_some()
        || layer.pattern.is_some()
        || !layer.effects.is_empty()
        || !layer.keyframes.is_empty()
        || layer.span.is_some()
        || !layer.blend.is_normal()
    {
        return Err(format!(
            "operand {:?} requires ordinary static vector geometry with solid paint and normal blending",
            layer.id
        ));
    }
    Ok(())
}

fn signature(value: &impl Serialize) -> Result<Signature, String> {
    let mut digest = Sha256::new();
    serde_json::to_writer(&mut DigestWriter(&mut digest), value)
        .map_err(|error| error.to_string())?;
    Ok(digest.finalize().into())
}

struct DigestWriter<'a>(&'a mut Sha256);

impl std::io::Write for DigestWriter<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.update(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn project_result(
    id: String,
    paint: &Layer,
    geometry: Option<Geometry>,
    remove_stroke: bool,
) -> Result<Layer, String> {
    let mut result = paint.clone();
    result.id = id;
    result.name = None;
    result.kind = Shape::Path;
    result.locked = false;
    result.keep_area = false;
    result.transform = None;
    result.shape_cache = Default::default();
    result.fill_rule = FillRule::Nonzero;
    result.visible = geometry.is_some();
    if let Some(geometry) = geometry {
        result.x = geometry.x;
        result.y = geometry.y;
        result.width = geometry.width;
        result.height = geometry.height;
        result.d = Some(PathData::try_from(geometry.data)?);
    } else {
        result.x = 0.0;
        result.y = 0.0;
        result.width = 1.0;
        result.height = 1.0;
        result.d = Some(PathData::try_from("M0 0 L1 0 L1 1 Z".to_owned())?);
    }
    result.view_width = Some(result.width);
    result.view_height = Some(result.height);
    if remove_stroke || !result.visible {
        result.stroke = "none".into();
        result.stroke_token = None;
        result.stroke_width = 1.0;
        result.stroke_style = Default::default();
    } else if paint.uses_document_stroke() {
        let stroke = paint.resolved_stroke(Matrix::IDENTITY)?;
        result.stroke_width = stroke.width;
        result.stroke_style = stroke.style.into_owned();
    } else {
        result.stroke_width = geometry::baked_stroke_width(paint)?;
        if result.stroke != "none" {
            result
                .stroke_style
                .scale(result.stroke_width / paint.stroke_width)?;
        }
    }
    result.validate()?;
    Ok(result)
}

pub(super) fn affects_compound_paint(change: &Change) -> bool {
    matches!(
        change,
        Change::SetColor { .. }
            | Change::RemoveColor { .. }
            | Change::UseColorMode { .. }
            | Change::RemoveColorMode { .. }
            | Change::ImportColors { .. }
    )
}
