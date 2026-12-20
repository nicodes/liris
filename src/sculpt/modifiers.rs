//! Non-destructive, reproducible object-local geometry stacks for Sculpt.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::{
    Bounds, Document, MAX_COORD, Mesh, MeshAsset, Sculpt,
    components::{
        ComponentKind, ComponentPage, ComponentTarget, EdgeId, operations,
        topology::{Topology, TopologyCounts},
    },
    scene::{SceneBounds, SceneTransform},
};

mod boolean;
mod subdivision;

const MAX_STACK: usize = 16;
const MAX_DEPENDENCY_DEPTH: usize = 32;

fn default_hide_operand() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Modifier {
    pub id: String,
    pub enabled: bool,
    pub effect: ModifierEffect,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanMode {
    Union,
    Difference,
    Intersection,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModifierEffect {
    Subdivision {
        levels: u8,
        smooth: bool,
    },
    Bevel {
        edge: EdgeId,
        edge_asset: String,
        width: f64,
    },
    Boolean {
        operand: String,
        mode: BooleanMode,
        material: String,
        #[serde(default = "default_hide_operand")]
        hide_operand: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModifierEdit {
    pub target: ComponentTarget,
    pub operation: ModifierOperation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModifierOperation {
    Add { modifier: Modifier },
    Update { modifier: Modifier },
    Enable { id: String, enabled: bool },
    Move { id: String, index: usize },
    Remove { id: String },
    ApplyFirst { id: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct ModifierGeometry {
    pub asset: String,
    pub topology: TopologyCounts,
    pub bounds: SceneBounds,
    pub materials: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModifierInspection {
    pub target: ComponentTarget,
    pub stack: Vec<Modifier>,
    pub base: ModifierGeometry,
    pub evaluated: Option<ModifierGeometry>,
    pub evaluation_error: Option<String>,
}

impl Modifier {
    fn validate(&self) -> Result<(), String> {
        if self.id.len() > 64 || !crate::valid_layer_id(&self.id) {
            return Err("A Sculpt modifier needs a valid stable ID".into());
        }
        match &self.effect {
            ModifierEffect::Subdivision{levels,..} if !(1..=3).contains(levels) =>
                Err("Subdivision supports 1–3 levels within the existing mesh limits".into()),
            ModifierEffect::Bevel{edge,edge_asset,width} if edge.0[0]>=edge.0[1] || !valid_asset(edge_asset) || !width.is_finite() || *width<=0.0 || *width>MAX_COORD =>
                Err("Bevel needs an ordered interior edge ID and a positive finite width".into()),
            ModifierEffect::Boolean{operand,material,..} if operand.len()>64 || !crate::valid_layer_id(operand)
                || !super::is_valid_sculpt_material_name(material) =>
                Err("Boolean needs an operand object ID and an existing target material for operand faces".into()),
            _=>Ok(()),
        }
    }

    fn operand(&self) -> Option<&str> {
        if let ModifierEffect::Boolean { operand, .. } = &self.effect {
            Some(operand)
        } else {
            None
        }
    }
}

impl Document {
    pub fn sculpt_modifier_stack(&self, object: &str) -> Result<&[Modifier], String> {
        Ok(&self.sculpt_object_state(object)?.modifiers)
    }

    /// Base geometry stays editable. The returned digest identifies the current evaluated mesh.
    pub fn inspect_sculpt_modifiers(&self, object: &str) -> Result<ModifierInspection, String> {
        let state = self.sculpt_object_state(object)?;
        let asset = self.mesh_assets.get(&state.asset)?;
        let base = geometry(state.asset.clone(), &asset.mesh)?;
        let result = if state.organic_enabled() || state.modifiers.iter().any(|item| item.enabled) {
            Evaluator::new(self).object(object, 0).and_then(|mesh| {
                let (digest, _) = MeshAsset::new_checked((*mesh).clone())?;
                geometry(digest, &mesh)
            })
        } else {
            Ok(base.clone())
        };
        let (evaluated, evaluation_error) = match result {
            Ok(geometry) => (Some(geometry), None),
            Err(error) => (None, Some(error)),
        };
        Ok(ModifierInspection {
            target: ComponentTarget {
                object: object.into(),
                base_asset: state.asset.clone(),
            },
            stack: state.modifiers.clone(),
            base,
            evaluated,
            evaluation_error,
        })
    }

    /// Lists edge IDs on the input geometry at the specified stack position.
    pub fn sculpt_modifier_edges(
        &self,
        object: &str,
        position: usize,
        offset: usize,
        limit: usize,
    ) -> Result<ComponentPage, String> {
        let state = self.sculpt_object_state(object)?;
        if position > state.modifiers.len() || !(1..=256).contains(&limit) {
            return Err("Choose an existing stack position and a page of 1–256 edges".into());
        }
        let asset = self.mesh_assets.get(&state.asset)?;
        let mut mesh = state
            .organic_mesh(&asset.mesh)?
            .map_or_else(|| Arc::clone(&asset.mesh), Arc::new);
        let mut evaluator = Evaluator::new(self);
        for modifier in state.modifiers[..position]
            .iter()
            .filter(|modifier| modifier.enabled)
        {
            mesh = Arc::new(evaluator.effect(object, state, &mesh, &modifier.effect, 0)?);
        }
        let (digest, _) = MeshAsset::new_checked((*mesh).clone())?;
        let topology = Topology::new(&mesh);
        let kind = ComponentKind::Edges;
        let (total, items) = topology.page(&mesh, kind, offset, limit)?;
        Ok(ComponentPage {
            target: ComponentTarget {
                object: object.into(),
                base_asset: digest,
            },
            topology: topology.counts(),
            kind,
            offset,
            total,
            items,
        })
    }

    /// Evaluates all enabled stacks into a private scene before rendering or exporting.
    pub fn with_sculpt_evaluation<T>(
        &self,
        action: impl FnOnce(&Document) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(posed) = self.posed_sculpt_scene()? {
            return posed.with_sculpt_evaluation(action);
        }
        if !self.sculpt_states().any(|state| {
            state.organic_enabled() || state.modifiers.iter().any(|modifier| modifier.enabled)
        }) {
            return action(self);
        }
        self.validate_sculpt_modifiers()?;
        let scene = self.inspect_sculpt_scene()?;
        let mut evaluator = Evaluator::new(self);
        let mut replacements = Vec::new();
        let mut hidden_operands = BTreeSet::new();
        for object in scene.objects {
            for modifier in self
                .sculpt_modifier_stack(object.id)?
                .iter()
                .filter(|modifier| modifier.enabled)
            {
                if let ModifierEffect::Boolean {
                    operand,
                    hide_operand: true,
                    ..
                } = &modifier.effect
                {
                    hidden_operands.insert(operand.clone());
                }
            }
            let state = self.sculpt_object_state(object.id)?;
            if state.organic_enabled() || state.modifiers.iter().any(|modifier| modifier.enabled) {
                let mesh = evaluator.object(object.id, 0)?;
                let difference = mesh.triangles.len() as i64 - object.triangles as i64;
                replacements.push((
                    difference,
                    object.id.to_owned(),
                    object.asset.to_owned(),
                    mesh,
                ));
            }
        }
        // Install shrinking candidates first so valid final scenes fit the existing scene limits.
        replacements.sort_by_key(|entry| entry.0);
        let mut resolved = self.clone();
        for (_, id, base, mesh) in replacements {
            let state = resolved.sculpt_modifier_state_mut(&id)?;
            state.modifiers.clear();
            state.organic = None;
            resolved.replace_sculpt_object_mesh(&id, &base, (*mesh).clone())?;
        }
        for id in hidden_operands {
            resolved
                .sculpt_modifier_state_mut(&id)?
                .hidden_in_evaluation = true;
        }
        action(&resolved)
    }

    pub fn preview_sculpt_modifier_edit(
        &self,
        edit: ModifierEdit,
        options: &crate::SculptRenderOptions,
    ) -> Result<(ModifierInspection, Vec<u8>), String> {
        let id = edit.target.object.clone();
        let mut candidate = self.clone();
        candidate.edit_sculpt_modifiers(edit)?;
        let reviewed = candidate.inspect_sculpt_modifiers(&id)?;
        let png = candidate.render_mesh_png(options)?;
        Ok((reviewed, png))
    }

    pub(crate) fn edit_sculpt_modifiers(&mut self, edit: ModifierEdit) -> Result<(), String> {
        let id = &edit.target.object;
        let state = self.sculpt_object_state(id)?;
        if state.asset != edit.target.base_asset {
            return Err("The Sculpt base mesh changed. Inspect its modifier stack again.".into());
        }
        if state.has_texture_decals() {
            return Err(
                "Remove or flatten editable decals before changing the modifier stack".into(),
            );
        }
        if let ModifierOperation::ApplyFirst { id: modifier_id } = &edit.operation {
            let first = self
                .sculpt_modifier_stack(id)?
                .first()
                .ok_or("The modifier stack is empty")?;
            if first.id != *modifier_id || !first.enabled {
                return Err(
                    "Enable the modifier and move it to the start of the stack before applying it"
                        .into(),
                );
            }
            let mut evaluator = Evaluator::new(self);
            let state = self.sculpt_object_state(id)?;
            if state.organic_enabled() {
                return Err(
                    "Bake or clear the organic strokes before applying a modifier to the base mesh"
                        .into(),
                );
            }
            let asset = self.mesh_assets.get(&state.asset)?;
            let mesh = evaluator.effect(id, state, &asset.mesh, &first.effect, 0)?;
            self.replace_sculpt_object_mesh(id, &edit.target.base_asset, mesh)?;
            self.sculpt_modifier_state_mut(id)?.modifiers.remove(0);
        } else {
            let stack = &mut self.sculpt_modifier_state_mut(id)?.modifiers;
            let index = |stack: &[Modifier], value: &str| {
                stack
                    .iter()
                    .position(|modifier| modifier.id == value)
                    .ok_or_else(|| format!("Unknown Sculpt modifier {value:?}"))
            };
            match edit.operation {
                ModifierOperation::Add { modifier } => stack.push(modifier),
                ModifierOperation::Update { modifier } => {
                    let slot = index(stack, &modifier.id)?;
                    stack[slot] = modifier;
                }
                ModifierOperation::Enable { id, enabled } => {
                    let slot = index(stack, &id)?;
                    stack[slot].enabled = enabled;
                }
                ModifierOperation::Move { id, index: target } => {
                    let slot = index(stack, &id)?;
                    if target >= stack.len() {
                        return Err("Modifier position is outside the current stack".into());
                    }
                    let modifier = stack.remove(slot);
                    stack.insert(target, modifier);
                }
                ModifierOperation::Remove { id } => {
                    let slot = index(stack, &id)?;
                    stack.remove(slot);
                }
                ModifierOperation::ApplyFirst { .. } => unreachable!(),
            }
        }
        self.validate_sculpt_modifiers()?;
        if let Some(error) = self.inspect_sculpt_modifiers(id)?.evaluation_error {
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn validate_sculpt_modifiers(&self) -> Result<(), String> {
        if !self
            .sculpt_states()
            .any(|state| !state.modifiers.is_empty())
        {
            return Ok(());
        }
        let scene = self.inspect_sculpt_scene()?;
        let mut dependencies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for object in &scene.objects {
            let stack = self.sculpt_modifier_stack(object.id)?;
            if stack.len() > MAX_STACK {
                return Err("An object can have at most 16 Sculpt modifiers".into());
            }
            let mut ids = BTreeSet::new();
            let mut operands = Vec::new();
            for modifier in stack {
                modifier.validate()?;
                if !ids.insert(&modifier.id) {
                    return Err("Sculpt modifier IDs must be unique within an object".into());
                }
                if let Some(operand) = modifier.operand() {
                    operands.push(operand);
                }
            }
            dependencies.insert(object.id, operands);
        }
        let mut done = BTreeSet::new();
        for id in dependencies.keys() {
            check_dependencies(id, &dependencies, &mut done, &mut BTreeSet::new())?;
        }
        Ok(())
    }
}

fn check_dependencies<'a>(
    id: &'a str,
    deps: &BTreeMap<&'a str, Vec<&'a str>>,
    done: &mut BTreeSet<&'a str>,
    visiting: &mut BTreeSet<&'a str>,
) -> Result<(), String> {
    if done.contains(id) {
        return Ok(());
    }
    if visiting.len() >= MAX_DEPENDENCY_DEPTH || !visiting.insert(id) {
        return Err(format!(
            "Sculpt modifier dependencies have a cycle or exceed {MAX_DEPENDENCY_DEPTH} objects"
        ));
    }
    let children = deps
        .get(id)
        .ok_or_else(|| format!("The Sculpt Boolean operand {id:?} does not exist"))?;
    for child in children {
        check_dependencies(child, deps, done, visiting)?;
    }
    visiting.remove(id);
    done.insert(id);
    Ok(())
}

struct Evaluator<'a> {
    document: &'a Document,
    meshes: BTreeMap<String, Arc<Mesh>>,
}

impl<'a> Evaluator<'a> {
    fn new(document: &'a Document) -> Self {
        Self {
            document,
            meshes: BTreeMap::new(),
        }
    }

    fn object(&mut self, id: &str, depth: usize) -> Result<Arc<Mesh>, String> {
        if let Some(mesh) = self.meshes.get(id) {
            return Ok(Arc::clone(mesh));
        }
        if depth >= MAX_DEPENDENCY_DEPTH {
            return Err("Sculpt modifier dependency depth exceeds the supported range".into());
        }
        let state = self.document.sculpt_object_state(id)?;
        let asset = self.document.mesh_assets.get(&state.asset)?;
        let mut mesh = state
            .organic_mesh(&asset.mesh)?
            .map_or_else(|| Arc::clone(&asset.mesh), Arc::new);
        for modifier in state.modifiers.iter().filter(|modifier| modifier.enabled) {
            mesh = Arc::new(self.effect(id, state, &mesh, &modifier.effect, depth)?);
        }
        self.meshes.insert(id.into(), Arc::clone(&mesh));
        Ok(mesh)
    }

    fn effect(
        &mut self,
        id: &str,
        state: &Sculpt,
        mesh: &Mesh,
        effect: &ModifierEffect,
        depth: usize,
    ) -> Result<Mesh, String> {
        match effect {
            ModifierEffect::Subdivision { levels, smooth } => {
                if !state.mesh_maps.is_empty() {
                    return Err("Subdivision changes baked map geometry. Remove the baked maps before subdivision and rebake the result.".into());
                }
                subdivision::subdivide(mesh, *levels, *smooth)
            }
            ModifierEffect::Bevel {
                edge,
                edge_asset,
                width,
            } => {
                require_unpainted(state)?;
                let (actual, _) = MeshAsset::new_checked(mesh.clone())?;
                if actual != *edge_asset {
                    return Err("The mesh entering the bevel changed. Select the edge on the current upstream topology.".into());
                }
                let before = Topology::new(mesh);
                if before.nonmanifold_edges != 0 {
                    return Err("A bevel modifier needs consistently wound manifold edges".into());
                }
                let edited = operations::bevel_edge(mesh, &before, *edge, *width)?.mesh;
                let after = Topology::new(&edited).counts();
                if after.nonmanifold_edges != 0 || (before.counts().watertight && !after.watertight)
                {
                    return Err("The bevel would break mesh connectivity".into());
                }
                Ok(edited)
            }
            ModifierEffect::Boolean {
                operand,
                mode,
                material,
                ..
            } => {
                require_unpainted(state)?;
                require_unpainted(self.document.sculpt_object_state(operand)?)?;
                let operand_mesh = self.object(operand, depth + 1)?;
                let target_world = self.document.sculpt_object_space(id)?;
                let operand_world = self.document.sculpt_object_space(operand)?;
                let relative = target_world.inverse()?.compose(operand_world);
                let cutter = transform_operand(&operand_mesh, relative)?;
                boolean::combine(mesh, &cutter, *mode, material)
            }
        }
    }
}

fn require_unpainted(sculpt: &Sculpt) -> Result<(), String> {
    if !sculpt.textures.is_empty() || !sculpt.mesh_maps.is_empty() {
        return Err("Boolean and bevel modifiers need unpainted meshes. Painted textures or baked maps require UV remapping.".into());
    }
    Ok(())
}

fn transform_operand(mesh: &Mesh, transform: SceneTransform) -> Result<Mesh, String> {
    let inverse = transform.inverse()?;
    let mut transformed = mesh.clone();
    for point in &mut transformed.positions {
        *point = transform.position(*point);
    }
    for normal in &mut transformed.normals {
        *normal = inverse.normal_from_inverse(*normal);
    }
    let [a, b, c] = transform.0.map(|[x, y, z, _]| [x, y, z]);
    if super::dot(a, super::cross(b, c)) < 0.0 {
        for triangle in &mut transformed.triangles {
            triangle.swap(0, 1);
        }
    }
    Ok(transformed)
}

fn geometry(digest: String, mesh: &Mesh) -> Result<ModifierGeometry, String> {
    let bounds = Bounds::of(mesh.positions.iter().copied())?.into();
    Ok(ModifierGeometry {
        asset: digest,
        topology: Topology::new(mesh).counts(),
        bounds,
        materials: mesh.materials.clone(),
    })
}

fn valid_asset(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte,b'0'..=b'9'|b'a'..=b'f'))
}

#[cfg(test)]
mod tests;
