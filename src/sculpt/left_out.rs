//! The parts of a model that an exported file does not have.

use super::{Document, Sculpt, rigging::Rig};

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
}

impl Document {
    /// Names what stays in the project, so that no part of a model gets lost in silence.
    pub fn sculpt_left_out(&self, kind: SculptExportKind) -> Vec<String> {
        let objects: Vec<&Sculpt> = if kind == SculptExportKind::SceneGlb {
            self.sculpt_states().collect()
        } else {
            self.sculpt.iter().collect()
        };
        let sum =
            |count: fn(&Sculpt) -> usize| -> usize { objects.iter().map(|item| count(item)).sum() };
        let mut left_out = Vec::new();
        let mut add = |count: usize, one: &str, more: &str| {
            if count > 0 {
                left_out.push(format!("{count} {}", if count == 1 { one } else { more }));
            }
        };
        if kind != SculptExportKind::SceneGlb {
            add(
                self.sculpt_states().count() - objects.len(),
                "other object (export-scene-glb writes all objects)",
                "other objects (export-scene-glb writes all objects)",
            );
        }
        let rig = |count: fn(&Rig) -> usize| -> usize {
            let rigs = objects.iter().filter_map(|item| item.rig.as_deref());
            rigs.map(count).sum()
        };
        let bones = rig(|rig| rig.bones().len());
        add(bones, "bone with its weights", "bones with their weights");
        add(rig(|rig| rig.clips().len()), "clip", "clips");
        if kind == SculptExportKind::Obj {
            add(sum(|item| item.textures.len()), "texture", "textures");
        }
        if kind != SculptExportKind::Usd {
            add(
                sum(|item| item.mesh_maps.len()),
                "normal or occlusion map",
                "normal and occlusion maps",
            );
        }
        if self.sculpt_animation().is_some_and(|animation| {
            !(animation.objects.is_empty()
                && animation.bones.is_empty()
                && animation.clips.is_empty())
        }) {
            left_out.push("the animation of the timeline".into());
        }
        left_out
    }
}
