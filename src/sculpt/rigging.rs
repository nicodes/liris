//! Object-local joint hierarchies and non-destructive Sculpt skinning.
mod pose;
mod skin;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::components::VertexId;
use super::modifiers::ModifierEffect;
use super::{Document, Mesh, Point, animation::SculptPose, scene::SceneBounds};

const MAX_BONES: usize = 96;
const MAX_IK: usize = 16;
const MAX_OPERATIONS: usize = 128;
const MAX_WEIGHT_ROWS: usize = 2_048;
const MAX_VERTEX_PREVIEW: usize = 256;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigBone {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    #[serde(default)]
    pub rest: SculptPose,
    pub length: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigRotationLimit {
    pub minimum_degrees: [f64; 3],
    pub maximum_degrees: [f64; 3],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigIk {
    pub id: String,
    pub upper: String,
    pub lower: String,
    pub target: Point,
    pub pole: Point,
    pub enabled: bool,
    /// Optional elbow flexion bounds, with zero degrees at full extension.
    pub flexion_degrees: Option<[f64; 2]>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RigAutomaticWeights {
    Root { bone: String },
    Nearest,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigInfluence {
    pub bone: String,
    pub weight: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigWeightRow {
    pub vertex: VertexId,
    pub influences: Vec<RigInfluence>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RigBinding {
    asset: String,
    automatic: RigAutomaticWeights,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    weights: BTreeMap<VertexId, Vec<RigInfluence>>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rig {
    bones: Vec<RigBone>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    poses: BTreeMap<String, SculptPose>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    limits: BTreeMap<String, RigRotationLimit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ik: Vec<RigIk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<RigBinding>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigEdit {
    pub object: String,
    pub expected_asset: String,
    pub operations: Vec<RigOperation>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum RigOperation {
    SetBone {
        bone: RigBone,
    },
    RemoveBone {
        bone: String,
    },
    SetPose {
        bone: String,
        pose: Option<SculptPose>,
    },
    ClearPose,
    SetLimit {
        bone: String,
        limit: Option<RigRotationLimit>,
    },
    SetIk {
        constraint: RigIk,
    },
    RemoveIk {
        id: String,
    },
    Bind {
        automatic: RigAutomaticWeights,
    },
    Unbind,
    SetWeights {
        rows: Vec<RigWeightRow>,
    },
    Detach,
}

#[derive(Debug, Serialize)]
pub struct RigJointInspection<'a> {
    pub bone: &'a RigBone,
    pub rest_head: Point,
    pub rest_tip: Point,
    pub posed_head: Point,
    pub posed_tip: Point,
    pub pose: SculptPose,
    pub limit: Option<RigRotationLimit>,
}

#[derive(Debug, Serialize)]
pub struct RigBoneTrackInfo<'a> {
    pub id: &'a str,
    pub name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<SculptPose>,
}

#[derive(Debug, Serialize)]
pub struct RigIkInspection<'a> {
    pub id: &'a str,
    pub tip: Point,
    pub target: Point,
    pub distance: f64,
    pub reached: bool,
}

#[derive(Debug, Serialize)]
pub struct RigVertexInspection {
    pub vertex: VertexId,
    pub rest: Point,
    pub posed: Point,
    pub weights: Vec<RigInfluence>,
}

#[derive(Debug, Serialize)]
pub struct RigInspection<'a> {
    pub object: &'a str,
    pub asset: &'a str,
    pub automatic_weights: Option<&'a RigAutomaticWeights>,
    pub weighted_overrides: usize,
    pub joints: Vec<RigJointInspection<'a>>,
    pub constraints: &'a [RigIk],
    pub ik: Vec<RigIkInspection<'a>>,
    pub vertex_count: usize,
    pub vertices: Vec<RigVertexInspection>,
    pub rest_bounds: SceneBounds,
    pub posed_bounds: SceneBounds,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64 && crate::valid_layer_id(id)
}

impl Rig {
    pub(super) fn bound(&self) -> bool {
        self.binding.is_some()
    }

    pub(super) fn track_bones(&self) -> Vec<RigBoneTrackInfo<'_>> {
        self.bones
            .iter()
            .map(|bone| RigBoneTrackInfo {
                id: &bone.id,
                name: &bone.name,
                pose: self.poses.get(&bone.id).copied(),
            })
            .collect()
    }

    fn require_bone(&self, id: &str) -> Result<(), String> {
        if self.bones.iter().any(|bone| bone.id == id) {
            return Ok(());
        }
        Err(format!("Unknown rig bone {id:?}"))
    }

    fn require_unbound(&self) -> Result<(), String> {
        if self.binding.is_some() {
            return Err("Unbind the mesh before changing the rest hierarchy".into());
        }
        Ok(())
    }

    fn apply(&mut self, operation: RigOperation, asset: &str) -> Result<(), String> {
        match operation {
            RigOperation::SetBone { bone } => {
                self.require_unbound()?;
                if let Some(saved) = self.bones.iter_mut().find(|item| item.id == bone.id) {
                    *saved = bone
                } else {
                    self.bones.push(bone)
                }
            }
            RigOperation::RemoveBone { bone } => {
                self.require_unbound()?;
                self.require_bone(&bone)?;
                self.bones.retain(|saved| saved.id != bone);
                self.poses.remove(&bone);
                self.limits.remove(&bone);
            }
            RigOperation::SetPose { bone, pose } => {
                self.require_bone(&bone)?;
                if let Some(pose) = pose {
                    self.poses.insert(bone, pose);
                } else {
                    self.poses.remove(&bone);
                }
            }
            RigOperation::ClearPose => self.poses.clear(),
            RigOperation::SetLimit { bone, limit } => {
                self.require_bone(&bone)?;
                if let Some(limit) = limit {
                    self.limits.insert(bone, limit);
                } else {
                    self.limits.remove(&bone);
                }
            }
            RigOperation::SetIk { constraint } => {
                if let Some(saved) = self.ik.iter_mut().find(|item| item.id == constraint.id) {
                    *saved = constraint
                } else {
                    self.ik.push(constraint)
                }
            }
            RigOperation::RemoveIk { id } => {
                let index = self
                    .ik
                    .iter()
                    .position(|item| item.id == id)
                    .ok_or("Unknown rig constraint")?;
                self.ik.remove(index);
            }
            RigOperation::Bind { automatic } => {
                self.require_unbound()?;
                self.binding = Some(RigBinding {
                    asset: asset.into(),
                    automatic,
                    weights: BTreeMap::new(),
                });
            }
            RigOperation::Unbind => self.binding = None,
            RigOperation::SetWeights { rows } => {
                let binding = self
                    .binding
                    .as_mut()
                    .ok_or("Bind the mesh before editing skin weights")?;
                if rows.is_empty() || rows.len() > MAX_WEIGHT_ROWS {
                    return Err("A skin weight edit needs 1–2048 vertex rows".into());
                }
                let mut ids = BTreeSet::new();
                for row in rows {
                    if !ids.insert(row.vertex) {
                        return Err("Use one skin weight row per vertex".into());
                    }
                    if row.influences.is_empty() {
                        binding.weights.remove(&row.vertex);
                    } else {
                        binding.weights.insert(row.vertex, row.influences);
                    }
                }
            }
            RigOperation::Detach => {
                return Err("Detach must be the only operation in its rig edit".into());
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self, asset: &str, mesh: &Mesh) -> Result<(), String> {
        let pose = pose::Skeleton::new(self)?;
        if let Some(binding) = &self.binding {
            if binding.asset != asset {
                return Err("The rig is bound to a different base mesh".into());
            }
            skin::validate(binding, &pose, mesh)?;
        }
        Ok(())
    }

    fn deforms(&self) -> bool {
        self.binding.is_some()
            && (self
                .poses
                .values()
                .any(|pose| *pose != SculptPose::default())
                || self.ik.iter().any(|constraint| constraint.enabled)
                || self.limits.values().any(|limit| {
                    limit.minimum_degrees.iter().any(|value| *value > 0.0)
                        || limit.maximum_degrees.iter().any(|value| *value < 0.0)
                }))
    }
}

impl Document {
    pub fn sculpt_has_skin_binding(&self, object: &str) -> Result<bool, String> {
        Ok(self
            .sculpt_object_state(object)?
            .rig
            .as_ref()
            .is_some_and(|rig| rig.bound()))
    }

    pub fn sculpt_rig_has_bone(&self, object: &str, bone: &str) -> Result<(), String> {
        self.sculpt_object_state(object)?
            .rig
            .as_ref()
            .ok_or("The selected Sculpt object has no rig")?
            .require_bone(bone)
    }

    pub(crate) fn validate_sculpt_bone_pose(
        &self,
        object: &str,
        bone: &str,
        pose: SculptPose,
    ) -> Result<(), String> {
        self.sculpt_rig_has_bone(object, bone)?;
        pose::rigid_matrix(pose)?;
        Ok(())
    }

    /// Applies a sampled animation channel to a temporary document pose.
    pub fn apply_sampled_sculpt_bone_pose(
        &mut self,
        object: &str,
        bone: &str,
        pose: SculptPose,
    ) -> Result<(), String> {
        self.validate_sculpt_bone_pose(object, bone, pose)?;
        let state = self.sculpt_modifier_state_mut(object)?;
        Arc::make_mut(state.rig.as_mut().expect("checked rig"))
            .poses
            .insert(bone.into(), pose);
        Ok(())
    }

    pub fn inspect_sculpt_rig(
        &self,
        object: &str,
        vertices: &[VertexId],
    ) -> Result<RigInspection<'_>, String> {
        if vertices.len() > MAX_VERTEX_PREVIEW {
            return Err("Inspect at most 256 rig vertices at once".into());
        }
        let scene = self.inspect_sculpt_scene()?;
        let selection = scene
            .objects
            .into_iter()
            .find(|item| item.id == object)
            .ok_or_else(|| format!("Unknown Sculpt object {object:?}"))?;
        let state = self.sculpt_object_state(selection.id)?;
        let mesh = &self.mesh_assets.get(&state.asset)?.mesh;
        let rest_bounds = self.mesh_assets.get(&state.asset)?.summary.bounds.into();
        let Some(rig) = &state.rig else {
            if !vertices.is_empty() {
                return Err("Bind a rig to inspect its vertex weights".into());
            }
            return Ok(RigInspection {
                object: selection.id,
                asset: &state.asset,
                automatic_weights: None,
                weighted_overrides: 0,
                joints: Vec::new(),
                constraints: &[],
                ik: Vec::new(),
                vertex_count: skin::weld(mesh).vertices.len(),
                vertices: Vec::new(),
                rest_bounds,
                posed_bounds: rest_bounds,
            });
        };
        let pose = pose::Skeleton::new(rig)?;
        let weld = skin::weld(mesh);
        let (posed_bounds, views) = if let Some(binding) = &rig.binding {
            skin::inspect(binding, &pose, &weld, vertices)?
        } else {
            if !vertices.is_empty() {
                return Err("Bind the mesh to inspect its vertex weights".into());
            }
            (rest_bounds, Vec::new())
        };
        Ok(RigInspection {
            object: selection.id,
            asset: &state.asset,
            automatic_weights: rig.binding.as_ref().map(|binding| &binding.automatic),
            weighted_overrides: rig
                .binding
                .as_ref()
                .map_or(0, |binding| binding.weights.len()),
            joints: pose.joints(),
            constraints: &rig.ik,
            ik: pose.ik(),
            vertex_count: weld.vertices.len(),
            vertices: views,
            rest_bounds,
            posed_bounds,
        })
    }

    pub(crate) fn edit_sculpt_rig(&mut self, edit: RigEdit) -> Result<(), String> {
        if !(1..=MAX_OPERATIONS).contains(&edit.operations.len()) {
            return Err("A rig edit needs 1–128 operations".into());
        }
        let state = self.sculpt_object_state(&edit.object)?;
        if state.asset != edit.expected_asset {
            return Err("The Sculpt base mesh changed. Inspect the object again.".into());
        }
        if matches!(edit.operations.as_slice(), [RigOperation::Detach]) {
            self.sculpt_modifier_state_mut(&edit.object)?.rig = None;
            return Ok(());
        }
        if state.has_texture_decals() {
            return Err("Remove or flatten editable decals before rigging the base mesh".into());
        }
        let mut rig = state.rig.as_deref().cloned().unwrap_or_default();
        let mesh = &self.mesh_assets.get(&edit.expected_asset)?.mesh;
        for operation in edit.operations {
            if let RigOperation::SetWeights { rows } = &operation {
                let count = skin::weld(mesh).vertices.len();
                if rows.iter().any(|row| row.vertex as usize >= count) {
                    return Err("Skin weights reference an unknown welded vertex ID".into());
                }
            }
            rig.apply(operation, &edit.expected_asset)?;
        }
        if rig.bound() && self.has_sculpt_strokes(&edit.object) {
            return Err("Bake or clear the brush strokes before binding the skin".into());
        }
        rig.validate(&edit.expected_asset, mesh)?;
        if rig.deforms() {
            let skeleton = pose::Skeleton::new(&rig)?;
            let binding = rig.binding.as_ref().expect("deforming rig is bound");
            skin::deform(binding, &skeleton, mesh)?;
        }
        self.sculpt_modifier_state_mut(&edit.object)?.rig = Some(Arc::new(rig));
        Ok(())
    }

    pub(super) fn posed_sculpt_scene(&self) -> Result<Option<Self>, String> {
        if !self
            .sculpt_states()
            .any(|state| state.rig.as_ref().is_some_and(|rig| rig.deforms()))
        {
            return Ok(None);
        }
        let scene = self.inspect_sculpt_scene()?;
        let mut posed = self.clone();
        for object in scene.objects {
            let state = self.sculpt_object_state(object.id)?;
            let Some(rig) = state.rig.as_ref().filter(|rig| rig.deforms()) else {
                continue;
            };
            let pose = pose::Skeleton::new(rig)?;
            let binding = rig.binding.as_ref().expect("deforming rig is bound");
            let base = &self.mesh_assets.get(&state.asset)?.mesh;
            let mesh = skin::deform(binding, &pose, base)?;
            posed.sculpt_modifier_state_mut(object.id)?.rig = None;
            let digest = posed.replace_sculpt_object_mesh(object.id, &state.asset, mesh)?;
            for modifier in &mut posed.sculpt_modifier_state_mut(object.id)?.modifiers {
                if let ModifierEffect::Bevel { edge_asset, .. } = &mut modifier.effect
                    && *edge_asset == state.asset
                {
                    edge_asset.clone_from(&digest);
                }
            }
        }
        Ok(Some(posed))
    }
}
