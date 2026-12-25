//! Object-local joint hierarchies and non-destructive Sculpt skinning.
pub(super) mod data;
pub(super) mod export;
mod pose;
mod skin;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::components::VertexId;
use super::modifiers::ModifierEffect;
use super::{
    Document, Mesh, MeshPool, Point,
    animation::SculptPose,
    scene::{SceneBounds, SceneTransform},
};

pub(super) const MAX_BONES: usize = 256;
pub(super) const MAX_CLIPS: usize = 256;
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
    Root {
        bone: String,
    },
    Nearest,
    /// The weights that came with the model.
    Mesh {
        skin: String,
        /// The mesh is stored in another shape than the rest pose.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        bind_differs: bool,
    },
}

/// A motion from a model file.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigClip {
    pub name: String,
    pub seconds: f64,
    pub asset: String,
}

/// The moment of a clip that the character shows.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RigClipTime {
    pub clip: String,
    pub seconds: f64,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clips: Vec<RigClip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clip: Option<RigClipTime>,
    /// Only at a frame of the timeline: clips that still show through `clip`,
    /// the newest first. The number is the part from 0 to 1 with which a clip
    /// covers the older ones. `clip_part` is the part of `clip` itself.
    #[serde(skip)]
    older_clips: Vec<(RigClipTime, f64)>,
    #[serde(skip)]
    clip_part: f64,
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
    /// Shows one moment of a clip. The bone poses are added to it.
    SetClip {
        clip: String,
        seconds: f64,
    },
    ClearClip,
    RemoveClip {
        clip: String,
    },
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
    #[serde(skip_serializing_if = "<[RigClip]>::is_empty")]
    pub clips: &'a [RigClip],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<&'a RigClipTime>,
    pub rest_bounds: SceneBounds,
    pub posed_bounds: SceneBounds,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64 && crate::valid_layer_id(id)
}

/// Names for an error message, which stays short for a large rig.
pub(super) fn quoted_list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    const LISTED: usize = 48;
    let names: Vec<_> = names.collect();
    let mut list = names
        .iter()
        .take(LISTED)
        .map(|name| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > LISTED {
        list += &format!(" and {} more", names.len() - LISTED);
    }
    list
}

impl Rig {
    /// The rig of a model file, bound to the mesh that came with it.
    pub(super) fn imported(
        bones: Vec<RigBone>,
        asset: String,
        skin: String,
        bind_differs: bool,
    ) -> Self {
        Self {
            bones,
            binding: Some(RigBinding {
                asset,
                automatic: RigAutomaticWeights::Mesh { skin, bind_differs },
                weights: BTreeMap::new(),
            }),
            ..Self::default()
        }
    }

    pub(super) fn bound(&self) -> bool {
        self.binding.is_some()
    }

    /// The digests of the skin and the clips in the pool.
    pub(super) fn assets(&self) -> impl Iterator<Item = &str> {
        let skin = self
            .binding
            .as_ref()
            .and_then(|binding| match &binding.automatic {
                RigAutomaticWeights::Mesh { skin, .. } => Some(skin.as_str()),
                _ => None,
            });
        skin.into_iter()
            .chain(self.clips.iter().map(|clip| clip.asset.as_str()))
    }

    pub(super) fn bones(&self) -> &[RigBone] {
        &self.bones
    }

    pub(super) fn clips(&self) -> &[RigClip] {
        &self.clips
    }

    /// The number of IK constraints that are on.
    pub(super) fn chains(&self) -> usize {
        self.ik.iter().filter(|chain| chain.enabled).count()
    }

    pub(super) fn limits(&self) -> usize {
        self.limits.len()
    }

    /// Adds a clip, or replaces the clip with the same name.
    pub(super) fn add_clip(&mut self, clip: RigClip) {
        if let Some(shown) = self.clip.as_mut().filter(|shown| shown.clip == clip.name) {
            shown.seconds = shown.seconds.min(clip.seconds);
        }
        if let Some(saved) = self.clips.iter_mut().find(|saved| saved.name == clip.name) {
            *saved = clip;
        } else {
            self.clips.push(clip);
        }
    }

    fn saved_clip(&self, name: &str) -> Result<&RigClip, String> {
        self.clips
            .iter()
            .find(|clip| clip.name == name)
            .ok_or_else(|| {
                if self.clips.is_empty() {
                    return format!(
                        "The rig has no clip {name:?}, because it has no clips. Add clips with add-clips."
                    );
                }
                format!(
                    "The rig has no clip {name:?}. It has {}",
                    quoted_list(self.clips.iter().map(|clip| clip.name.as_str()))
                )
            })
    }

    /// The id of a bone from its id, or from its name in the model file.
    pub(super) fn bone_id(&self, bone: &str) -> Result<&str, String> {
        self.bones
            .iter()
            .find(|saved| saved.id == bone)
            .or_else(|| self.bones.iter().find(|saved| saved.name == bone))
            .map(|saved| saved.id.as_str())
            .ok_or_else(|| {
                format!(
                    "The rig has no bone {bone:?}. It has {}",
                    quoted_list(self.bones.iter().map(|bone| bone.name.as_str()))
                )
            })
    }

    /// Each posed bone in the space of its object.
    pub(super) fn posed_bones(
        &self,
        assets: &MeshPool,
    ) -> Result<BTreeMap<String, SceneTransform>, String> {
        let skeleton = pose::Skeleton::new(self, assets)?;
        Ok(skeleton
            .names()
            .map(str::to_owned)
            .zip(skeleton.posed.iter().copied())
            .collect())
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
            RigOperation::SetClip { clip, seconds } => {
                self.saved_clip(&clip)?;
                self.clip = Some(RigClipTime { clip, seconds });
            }
            RigOperation::ClearClip => self.clip = None,
            RigOperation::RemoveClip { clip } => {
                self.saved_clip(&clip)?;
                self.clips.retain(|saved| saved.name != clip);
                if self.clip.as_ref().is_some_and(|shown| shown.clip == clip) {
                    self.clip = None;
                }
            }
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

    fn validate_clips(&self, assets: &MeshPool) -> Result<(), String> {
        if self.clips.len() > MAX_CLIPS {
            return Err(format!("A rig holds up to {MAX_CLIPS} clips"));
        }
        let mut names = BTreeSet::new();
        for clip in &self.clips {
            if clip.name.trim().is_empty()
                || clip.name.len() > 128
                || clip.name.chars().any(char::is_control)
                || !names.insert(&clip.name)
            {
                return Err(format!("Invalid or duplicate clip name {:?}", clip.name));
            }
            let data = assets.rig_data(&clip.asset)?;
            if data
                .as_clip()
                .is_none_or(|data| data.seconds != clip.seconds)
            {
                return Err(format!("Clip {:?} does not match its motion", clip.name));
            }
        }
        if let Some(shown) = &self.clip {
            let clip = self.saved_clip(&shown.clip)?;
            if !(0.0..=clip.seconds).contains(&shown.seconds) {
                return Err(format!(
                    "Clip {:?} runs from 0 to {} seconds, and {} is outside it",
                    clip.name, clip.seconds, shown.seconds
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate(
        &self,
        asset: &str,
        mesh: &Mesh,
        assets: &MeshPool,
    ) -> Result<(), String> {
        self.validate_clips(assets)?;
        let pose = pose::Skeleton::new(self, assets)?;
        if let Some(binding) = &self.binding {
            if binding.asset != asset {
                return Err("The rig is bound to a different base mesh".into());
            }
            skin::validate(binding, &pose, mesh, assets)?;
        }
        Ok(())
    }

    fn deforms(&self) -> bool {
        self.binding.as_ref().is_some_and(|binding| {
            matches!(
                binding.automatic,
                RigAutomaticWeights::Mesh {
                    bind_differs: true,
                    ..
                }
            )
        }) || self.binding.is_some() && (self.clip.is_some() || self.has_own_pose())
    }

    /// Whether a pose, IK or a limit turns a bone, apart from the clips.
    fn has_own_pose(&self) -> bool {
        self.poses
            .values()
            .any(|pose| *pose != SculptPose::default())
            || self.ik.iter().any(|constraint| constraint.enabled)
            || self.limits.values().any(|limit| {
                limit.minimum_degrees.iter().any(|value| *value > 0.0)
                    || limit.maximum_degrees.iter().any(|value| *value < 0.0)
            })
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
        pose::rigid_matrix(pose).map(drop)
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
                clips: &[],
                clip: None,
                rest_bounds,
                posed_bounds: rest_bounds,
            });
        };
        let pose = pose::Skeleton::new(rig, &self.mesh_assets)?;
        let weld = skin::weld(mesh);
        let (posed_bounds, views) = if let Some(binding) = &rig.binding {
            skin::inspect(binding, &pose, &weld, vertices, &self.mesh_assets)?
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
            clips: &rig.clips,
            clip: rig.clip.as_ref(),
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
            return self.validate_sculpt_attachments();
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
        rig.validate(&edit.expected_asset, mesh, &self.mesh_assets)?;
        if rig.deforms() {
            let skeleton = pose::Skeleton::new(&rig, &self.mesh_assets)?;
            let binding = rig.binding.as_ref().expect("deforming rig is bound");
            skin::deform(binding, &skeleton, mesh, &self.mesh_assets)?;
        }
        self.sculpt_modifier_state_mut(&edit.object)?.rig = Some(Arc::new(rig));
        self.validate_sculpt_attachments()
    }

    /// The object to pose: the named one, or the only one that has a rig.
    /// A rigged thing that hangs from another object, such as a lamp in a hand,
    /// is only meant if somebody names it.
    pub fn sculpt_rigged_object(&self, object: Option<&str>) -> Result<String, String> {
        self.sculpt_rigged_object_beside(object, &[])
    }

    /// The same, but never one of the objects in `others`.
    pub fn sculpt_rigged_object_beside(
        &self,
        object: Option<&str>,
        others: &[String],
    ) -> Result<String, String> {
        let scene = self.inspect_sculpt_scene()?;
        let rigged = |held: bool| -> Vec<_> {
            scene
                .objects
                .iter()
                .filter(|object| !object.rig_bones.is_empty())
                .filter(|object| held || object.parent.is_none())
                .map(|object| object.id)
                .filter(|&id| !others.iter().any(|other| other == id))
                .collect()
        };
        if object.is_none()
            && let [id] = rigged(false).as_slice()
        {
            return Ok((*id).into());
        }
        let rigged = rigged(true);
        match (object, rigged.as_slice()) {
            (Some(id), _) if rigged.contains(&id) => Ok(id.into()),
            (None, [id]) => Ok((*id).into()),
            (_, []) => Err("The scene has no object with a skeleton. Open or place a GLB of a character first.".into()),
            (Some(id), _) => {
                self.sculpt_object_state(id)?;
                Err(format!(
                    "Sculpt object {id:?} has no skeleton. These have one: {}",
                    quoted_list(rigged.iter().copied())
                ))
            }
            (None, _) => Err(format!(
                "Name the object, because several have a skeleton: {}",
                quoted_list(rigged.iter().copied())
            )),
        }
    }

    pub(super) fn set_sculpt_rig(&mut self, object: &str, rig: Rig) -> Result<(), String> {
        self.sculpt_modifier_state_mut(object)?.rig = Some(Arc::new(rig));
        Ok(())
    }

    /// Checks a rig after a change, with the pose that it shows.
    pub(super) fn validate_sculpt_rig(&self, object: &str) -> Result<(), String> {
        let state = self.sculpt_object_state(object)?;
        let mesh = &self.mesh_assets.get(&state.asset)?.mesh;
        self.sculpt_rig(object)?
            .validate(&state.asset, mesh, &self.mesh_assets)?;
        self.validate_sculpt_attachments()
    }

    pub(in crate::sculpt) fn sculpt_rig(&self, object: &str) -> Result<&Rig, String> {
        self.sculpt_object_state(object)?
            .rig
            .as_deref()
            .ok_or_else(|| format!("Sculpt object {object:?} has no skeleton"))
    }

    /// The clips of a character and the moment that it shows.
    pub fn sculpt_clips(&self, object: &str) -> Result<(&[RigClip], Option<&RigClipTime>), String> {
        let rig = self.sculpt_rig(object)?;
        Ok((&rig.clips, rig.clip.as_ref()))
    }

    /// The length of a clip. The error for an unknown clip lists the known ones.
    pub fn sculpt_clip_seconds(&self, object: &str, clip: &str) -> Result<f64, String> {
        Ok(self.sculpt_rig(object)?.saved_clip(clip)?.seconds)
    }

    /// Shows moments of clips, the newest first, each with the part from 0 to 1
    /// with which it covers the older ones.
    pub(super) fn show_sculpt_clips(
        &mut self,
        object: &str,
        shown: Vec<(RigClipTime, f64)>,
    ) -> Result<(), String> {
        let state = self.sculpt_modifier_state_mut(object)?;
        let rig = state.rig.as_mut().ok_or("The object has no rig")?;
        let mut shown = shown.into_iter();
        if let Some((clip, part)) = shown.next() {
            let rig = Arc::make_mut(rig);
            rig.clip = Some(clip);
            rig.clip_part = part;
            rig.older_clips = shown.collect();
        }
        Ok(())
    }

    /// The digest that a rig edit of this object expects.
    pub fn sculpt_base_asset(&self, object: &str) -> Result<&str, String> {
        Ok(&self.sculpt_object_state(object)?.asset)
    }

    pub(super) fn posed_sculpt_scene(&self) -> Result<Option<Self>, String> {
        // A modifier changes the mesh, so a bound skin has to be applied before it.
        let applies = |state: &super::Sculpt| {
            state.rig.as_ref().is_some_and(|rig| {
                rig.deforms()
                    || rig.bound() && state.modifiers.iter().any(|modifier| modifier.enabled)
            })
        };
        if !self.sculpt_states().any(applies) {
            return Ok(None);
        }
        let scene = self.inspect_sculpt_scene()?;
        let mut posed = self.clone();
        posed.fix_sculpt_attachments()?;
        for object in scene.objects {
            let state = self.sculpt_object_state(object.id)?;
            let Some(rig) = state.rig.as_ref().filter(|_| applies(state)) else {
                continue;
            };
            let pose = pose::Skeleton::new(rig, &self.mesh_assets)?;
            let binding = rig.binding.as_ref().expect("deforming rig is bound");
            let base = &self.mesh_assets.get(&state.asset)?.mesh;
            let mesh = skin::deform(binding, &pose, base, &self.mesh_assets)?;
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
