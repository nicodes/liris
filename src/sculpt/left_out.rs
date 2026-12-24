//! What an exported file has of a model, and which parts it does not have.

use serde::Serialize;

use super::{Document, Sculpt, glb::Characters};

/// What a Sculpt export writes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SculptExportKind {
    Obj,
    /// One mesh as GLB.
    Glb,
    Usd,
    Usdz,
    /// All visible objects as GLB.
    SceneGlb,
    /// All visible objects as GLB, in the pose of one frame.
    SceneGlbFrame,
}

/// A character whose skeleton is in the file.
#[derive(Clone, Debug, Serialize)]
pub struct ExportedCharacter {
    pub object: String,
    pub bones: usize,
    pub clips: usize,
    /// The clip that holds the pose which somebody made by hand or with IK.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose_clip: Option<String>,
}

fn count(number: usize, one: &str, more: &str) -> Option<String> {
    (number > 0).then(|| format!("{number} {}", if number == 1 { one } else { more }))
}

impl Document {
    /// Names what stays in the project, so that no part of a model gets lost in
    /// silence, and the characters that keep their skeleton in the file.
    pub fn sculpt_left_out(
        &self,
        kind: SculptExportKind,
    ) -> Result<(Vec<ExportedCharacter>, Vec<String>), String> {
        use SculptExportKind::{Glb, Obj, SceneGlb, SceneGlbFrame, Usd};
        let scene = self.inspect_sculpt_scene()?;
        let all = matches!(kind, SceneGlb | SceneGlbFrame);
        let written = if matches!(kind, Glb | SceneGlb) {
            self.characters_for_glb(all)?.0
        } else {
            Characters::default()
        };
        let mut objects: Vec<(&str, &Sculpt)> = Vec::new();
        for object in &scene.objects {
            if all || Some(object.id) == scene.active {
                objects.push((object.id, self.sculpt_object_state(object.id)?));
            }
        }
        let mut characters = Vec::new();
        let mut left_out = Vec::new();
        if !all {
            left_out.extend(count(
                scene.objects.len() - objects.len(),
                "other object (export-scene-glb writes all objects)",
                "other objects (export-scene-glb writes all objects)",
            ));
        }
        let (mut bones, mut clips, mut chains, mut limits) = (0, 0, 0, 0);
        for (id, state) in &objects {
            let Some(rig) = state.rig.as_deref() else {
                continue;
            };
            if let Some(file) = written.rig(id) {
                let poses = usize::from(file.pose_clip.is_some());
                clips += rig.clips().len() - (file.clips.len() - poses);
                chains += rig.chains();
                limits += rig.limits();
                characters.push(ExportedCharacter {
                    object: (*id).into(),
                    bones: file.bones.len(),
                    clips: file.clips.len(),
                    pose_clip: file.pose_clip.clone(),
                });
                continue;
            }
            clips += rig.clips().len();
            let number = rig.bones().len();
            match written.refused.get(*id) {
                Some(reason) => left_out.extend(count(
                    number,
                    &format!("bone of {id:?} with its weights, because {reason}"),
                    &format!("bones of {id:?} with their weights, because {reason}"),
                )),
                None => bones += number,
            }
        }
        left_out.extend(count(
            bones,
            "bone with its weights",
            "bones with their weights",
        ));
        left_out.extend(count(clips, "clip", "clips"));
        left_out.extend(count(
            chains,
            "IK control (the clips have its effect as keys)",
            "IK controls (the clips have their effect as keys)",
        ));
        left_out.extend(count(
            limits,
            "rotation limit (the clips have its effect as keys)",
            "rotation limits (the clips have their effect as keys)",
        ));
        let states = || objects.iter().map(|(_, state)| state);
        if kind == Obj {
            let textures = states().map(|state| state.textures.len()).sum();
            left_out.extend(count(textures, "texture", "textures"));
        }
        if kind != Usd {
            left_out.extend(count(
                states().map(|state| state.mesh_maps.len()).sum(),
                "normal or occlusion map",
                "normal and occlusion maps",
            ));
        }
        if self.sculpt_animation().is_some_and(|animation| {
            !(animation.objects.is_empty()
                && animation.bones.is_empty()
                && animation.clips.is_empty())
        }) {
            left_out.push("the animation of the timeline".into());
        }
        Ok((characters, left_out))
    }
}
