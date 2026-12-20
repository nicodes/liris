use std::{collections::BTreeMap, mem};

use serde::Serialize;
use serde_json::json;

use super::{
    Buffer, Document,
    animated::{AnimatedGlbRange, AnimatedSceneGlbExport, AnimatedSceneGlbSummary, Animation},
    atlas,
};
use crate::sculpt::{cross, dot, normalize, scene::SceneTransform, sub};

/// A portable static scene and a description of the evaluated data it contains.
#[derive(Debug)]
pub struct SceneGlbExport {
    pub bytes: Vec<u8>,
    pub summary: SceneGlbSummary,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct SceneGlbSummary {
    pub objects: usize,
    pub hidden_objects: usize,
    pub omitted_mesh_maps: usize,
    pub frame: Option<u32>,
    pub affine_transforms_baked: bool,
}

impl Document {
    /// Exports the visible Sculpt scene in Y-up meters. A frame samples a static pose.
    pub fn export_scene_glb(&self, frame: Option<u32>) -> Result<SceneGlbExport, String> {
        if let Some(frame) = frame {
            self.require_sculpt_physics_frame(frame)?;
            return self
                .at_frame(frame)?
                .with_sculpt_evaluation(|scene| scene.export_evaluated_scene_glb(Some(frame)));
        }
        self.with_sculpt_evaluation(|scene| scene.export_evaluated_scene_glb(None))
    }

    /// Exports transform animation with one evaluated mesh per visible object.
    pub fn export_animated_scene_glb(
        &self,
        range: AnimatedGlbRange,
    ) -> Result<AnimatedSceneGlbExport, String> {
        range.checked(self)?;
        let animation = self
            .sculpt_animation()
            .ok_or("No Sculpt transform animation to export")?;
        if self.sculpt_physics.is_some() || self.sculpt_physics_bake.is_some() {
            return Err("Animated GLB cannot export a Sculpt physics scene".into());
        }
        if !animation.bones.is_empty() || self.sculpt_states().any(|state| state.rig.is_some()) {
            return Err("Animated GLB cannot export a Sculpt rig or bone deformation".into());
        }
        if self.sculpt_states().any(|state| {
            state.modifiers.iter().any(|modifier| {
                modifier.enabled
                    && matches!(
                        modifier.effect,
                        crate::sculpt::modifiers::ModifierEffect::Boolean { .. }
                    )
            })
        }) {
            return Err("Animated GLB cannot export cross-object Boolean geometry".into());
        }
        self.validate_sculpt_animation()?;
        self.with_sculpt_evaluation(|scene| {
            let (bytes, _, summary) = scene.build_evaluated_scene_glb(None, Some(range))?;
            Ok(AnimatedSceneGlbExport {
                bytes,
                summary: summary.expect("requested animation"),
            })
        })
    }

    fn export_evaluated_scene_glb(&self, frame: Option<u32>) -> Result<SceneGlbExport, String> {
        let (bytes, summary, _) = self.build_evaluated_scene_glb(frame, None)?;
        Ok(SceneGlbExport { bytes, summary })
    }

    fn build_evaluated_scene_glb(
        &self,
        frame: Option<u32>,
        range: Option<AnimatedGlbRange>,
    ) -> Result<(Vec<u8>, SceneGlbSummary, Option<AnimatedSceneGlbSummary>), String> {
        let scene = self.inspect_sculpt_scene()?;
        let mut summary = SceneGlbSummary {
            objects: 0,
            hidden_objects: 0,
            omitted_mesh_maps: 0,
            frame,
            affine_transforms_baked: false,
        };
        let indices: BTreeMap<_, _> = scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, object)| (object.id, i))
            .collect();
        let states = scene
            .objects
            .iter()
            .map(|object| self.sculpt_object_state(object.id))
            .collect::<Result<Vec<_>, _>>()?;
        let mut included = vec![false; states.len()];
        for (i, state) in states.iter().enumerate() {
            if state.hidden_in_evaluation {
                summary.hidden_objects += 1;
                continue;
            }
            summary.objects += 1;
            summary.omitted_mesh_maps += state.mesh_maps.len();
            let mut next = Some(i);
            while let Some(index) = next {
                if mem::replace(&mut included[index], true) {
                    break;
                }
                next = scene.objects[index].parent.map(|id| indices[id]);
            }
        }
        if summary.objects == 0 {
            return Err("Sculpt scene has no visible meshes to export".into());
        }
        // glTF requires each local node matrix to decompose to TRS. If the
        // scene has shear, preserve the hierarchy and world origins in nodes
        // and bake the world linear portions into the actual mesh attributes.
        summary.affine_transforms_baked = scene
            .objects
            .iter()
            .zip(&included)
            .any(|(object, &include)| include && !is_trs(object.local));
        if summary.affine_transforms_baked && range.is_some() {
            return Err("Animated GLB cannot preserve a local sheared transform; clear local shear or export a static pose".into());
        }
        let animation = if let Some(range) = range {
            let parents = scene
                .objects
                .iter()
                .map(|object| object.parent.map(|id| indices[id]))
                .collect::<Vec<_>>();
            Some(Animation::prepare(
                self,
                range,
                &scene.objects,
                &parents,
                &included,
            )?)
        } else {
            None
        };
        let mut exported = vec![0; states.len()];
        let mut nodes = Vec::new();
        let mut meshes = Vec::new();
        let mut roots = Vec::new();
        let mut buffer = Buffer::new();
        let mut pixels_left = atlas::pixel_budget();
        for (i, object) in scene
            .objects
            .iter()
            .enumerate()
            .filter(|(i, _)| included[*i])
        {
            let mut mesh_transform = SceneTransform::default();
            let local = if summary.affine_transforms_baked {
                mesh_transform = object.world;
                for row in &mut mesh_transform.0 {
                    row[3] = 0.0;
                }
                let origin = object.world.position([0.0; 3]);
                let parent_origin = object.parent.map_or([0.0; 3], |id| {
                    scene.objects[indices[id]].world.position([0.0; 3])
                });
                SceneTransform::translation(sub(origin, parent_origin))
            } else {
                object.local
            };
            let mut node = json!({"name":object.name,"matrix":column_major(local)});
            if let Some(animation) = &animation {
                animation.apply_start_pose(i, &mut node);
            }
            let state = states[i];
            if !state.hidden_in_evaluation {
                let mut mesh = self.evaluate_sculpt_object(state, mesh_transform)?;
                let reversed;
                if determinant(mesh_transform) < 0.0 {
                    // With the reflection baked into POSITION, the node no
                    // longer signals the inverse winding to a glTF client.
                    reversed = mesh
                        .triangles
                        .iter()
                        .map(|&[a, b, c]| [a, c, b])
                        .collect::<Vec<_>>();
                    mesh.triangles = &reversed;
                }
                let output_world = if summary.affine_transforms_baked {
                    SceneTransform::translation(object.world.position([0.0; 3]))
                } else {
                    object.world
                };
                let worlds = animation
                    .as_ref()
                    .map_or(std::slice::from_ref(&output_world), |animation| {
                        animation.worlds(i)
                    });
                for (sample, &world) in worlds.iter().enumerate() {
                    for triangle in mesh.triangles {
                        let [a, b, c] = triangle.map(|index| {
                            let point = mesh.positions[index as usize].map(as_f32);
                            world.position(point).map(as_f32)
                        });
                        if normalize(cross(sub(b, a), sub(c, a))).is_none() {
                            let at = range.map_or_else(String::new, |range| {
                                format!(" at frame {}", range.start + sample as u32)
                            });
                            return Err(format!(
                                "Sculpt object {:?} has a triangle that collapses at float32 world position precision{at}",
                                object.name
                            ));
                        }
                    }
                }
                self.encode_glb_mesh(state, &mesh, &mut buffer, &mut pixels_left)?;
                let primitives = mem::take(&mut buffer.meta.primitives);
                if primitives.is_empty() {
                    return Err(format!(
                        "Sculpt object {:?} has no exportable triangles",
                        object.name
                    ));
                }
                node["mesh"] = json!(meshes.len());
                meshes.push(json!({"name":object.name,"primitives":primitives}));
            }
            exported[i] = nodes.len();
            nodes.push(node);
        }
        let mut children = vec![Vec::new(); nodes.len()];
        for (i, object) in scene
            .objects
            .iter()
            .enumerate()
            .filter(|(i, _)| included[*i])
        {
            if let Some(parent) = object.parent {
                children[exported[indices[parent]]].push(exported[i]);
            } else {
                roots.push(exported[i]);
            }
        }
        for (node, children) in nodes.iter_mut().zip(children) {
            if !children.is_empty() {
                node["children"] = json!(children);
            }
        }
        let mut scene =
            json!({"name":"Sculpt Scene","nodes":roots,"extras":{"lirisSceneExport":summary}});
        let animation = animation
            .map(|animation| animation.encode(&mut buffer, &exported, summary))
            .transpose()?;
        if let Some(summary) = &animation {
            scene["extras"]["lirisAnimationExport"] = json!(summary);
        }
        let bytes = buffer.finish_scene(scene, nodes, meshes, super::read::MAX_JSON)?;
        Ok((bytes, summary, animation))
    }
}

fn column_major(matrix: SceneTransform) -> [f64; 16] {
    std::array::from_fn(|i| {
        if i % 4 == 3 {
            f64::from(u8::from(i == 15))
        } else {
            matrix.0[i % 4][i / 4]
        }
    })
}

fn as_f32(value: f64) -> f64 {
    f64::from(value as f32)
}

fn is_trs(matrix: SceneTransform) -> bool {
    let [Some(x), Some(y), Some(z)] = [0, 1, 2].map(|i| normalize(matrix.0.map(|row| row[i])))
    else {
        return false;
    };
    [dot(x, y), dot(y, z), dot(z, x)]
        .into_iter()
        .all(|dot| dot.abs() <= 1e-10)
}

fn determinant(matrix: SceneTransform) -> f64 {
    let [a, b, c] = matrix.0.map(|row| [row[0], row[1], row[2]]);
    dot(a, cross(b, c))
}

impl Document {
    /// Opens a bounded static GLB scene containing editable triangle mesh nodes.
    pub fn from_scene_glb(bytes: &[u8]) -> Result<Self, String> {
        let (root, bin) = super::read::read(bytes)?;
        if !root.animations.is_empty() {
            return Err(
                "Animated GLB requires import-animated-scene-glb to preserve motion".into(),
            );
        }
        Self::from_parsed_scene_glb(&root, bin)
    }

    pub(super) fn from_parsed_scene_glb(
        root: &super::read::Root,
        bin: &[u8],
    ) -> Result<Self, String> {
        use super::GlbPlacement;
        use crate::sculpt::{
            MAX_TRIANGLES, MAX_VERTICES, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_PIXELS,
            scene::{ImportedSceneMesh, MAX_OBJECTS},
        };

        if root.scene != 0
            || root.scenes.len() != 1
            || !(1..=MAX_OBJECTS).contains(&root.nodes.len())
            || !(1..=root.nodes.len()).contains(&root.meshes.len())
        {
            return Err("Scene GLB requires one scene with 1–128 mesh nodes".into());
        }
        for material in &root.materials {
            material.validate_scene_maps()?;
        }
        let roots = &root.scenes[0].nodes;
        let references = roots.len()
            + root
                .nodes
                .iter()
                .map(|node| node.children.len())
                .sum::<usize>();
        if roots.is_empty() || references != root.nodes.len() {
            return Err(
                "Scene GLB does not contain a forest of uniquely referenced objects".into(),
            );
        }
        let mut visited = vec![false; root.nodes.len()];
        let mut meshes_used = vec![false; root.meshes.len()];
        let mut parents = vec![None; root.nodes.len()];
        let mut stack: Vec<_> = roots.iter().rev().map(|&node| (node, None)).collect();
        while let Some((index, parent)) = stack.pop() {
            let node = root
                .nodes
                .get(index)
                .ok_or("Scene GLB has an invalid node reference")?;
            if mem::replace(&mut visited[index], true) {
                return Err("Scene GLB has a node cycle or multiple parents".into());
            }
            let mesh = node.mesh.ok_or(
                "Sculpt cannot import a scene GLB transform-only node as an editable mesh",
            )?;
            *meshes_used
                .get_mut(mesh)
                .ok_or("Scene GLB has an invalid mesh reference")? = true;
            parents[index] = parent;
            stack.extend(
                node.children
                    .iter()
                    .rev()
                    .map(|&child| (child, Some(index))),
            );
        }
        if visited.contains(&false) || meshes_used.contains(&false) {
            return Err("Scene GLB contains nodes or meshes outside its selected scene".into());
        }

        let mut doc = Self::new(1920, 1080)?;
        let mut scene_assets = mem::take(&mut doc.assets);
        let mut objects = Vec::with_capacity(root.nodes.len());
        let (mut vertices, mut triangles, mut textures, mut texture_pixels) = (0, 0, 0, 0);
        for (index, node) in root.nodes.iter().enumerate() {
            let local = read_local_transform(node)?;
            let name = node
                .name
                .clone()
                .unwrap_or_else(|| format!("Object {}", index + 1));
            doc.apply_glb(GlbPlacement::from_mesh(
                root,
                bin,
                node.mesh.expect("validated mesh node"),
            )?)?;
            let sculpt = doc.sculpt.take().expect("GLB mesh placed");
            vertices += sculpt.summary.vertices;
            triangles += sculpt.summary.triangles;
            textures += sculpt.textures.len();
            texture_pixels += sculpt
                .textures
                .iter()
                .map(|texture| texture.pixel_cost())
                .sum::<u64>();
            if vertices > MAX_VERTICES || triangles > MAX_TRIANGLES {
                return Err("Scene GLB exceeds the Sculpt scene geometry budget".into());
            }
            if textures > SCULPT_TEXTURE_MAX_COUNT || texture_pixels > SCULPT_TEXTURE_MAX_PIXELS {
                return Err("Scene GLB exceeds the Sculpt scene texture budget".into());
            }
            // Placing textures keeps only assets referenced by the current
            // document. Retain each mesh's images until its object is installed.
            scene_assets.merge(&mem::take(&mut doc.assets));
            objects.push(ImportedSceneMesh {
                index,
                name,
                parent: parents[index],
                local,
                sculpt,
            });
        }
        doc.assets = scene_assets;
        doc.install_imported_sculpt_scene(objects)?;
        doc.refresh_texture_assets()?;
        Ok(doc)
    }
}

pub(super) fn read_local_transform(node: &super::read::Node) -> Result<SceneTransform, String> {
    use crate::sculpt::animation::SculptPose;
    let local = if let Some(matrix) = node.matrix {
        if node.translation.is_some()
            || node.rotation.is_some()
            || node.scale.is_some()
            || [matrix[3], matrix[7], matrix[11], matrix[15]] != [0.0, 0.0, 0.0, 1.0]
        {
            return Err("Scene GLB requires a valid node matrix or TRS properties".into());
        }
        SceneTransform(std::array::from_fn(|row| {
            std::array::from_fn(|col| matrix[col * 4 + row])
        }))
    } else {
        let rotation = node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]);
        if (rotation.into_iter().map(|v| v * v).sum::<f64>() - 1.0).abs() > 1e-5 {
            return Err("Scene GLB rotation must be a unit quaternion".into());
        }
        let scale = node.scale.unwrap_or([1.0; 3]);
        let mut matrix = SculptPose {
            translation: node.translation.unwrap_or([0.0; 3]),
            rotation_xyzw: rotation,
            scale: [1.0; 3],
        }
        .local_matrix()?;
        for row in &mut matrix.0 {
            for i in 0..3 {
                row[i] *= scale[i];
            }
        }
        matrix
    };
    local.inverse()?;
    if !is_trs(local) {
        return Err(
            "Scene GLB node matrices must be decomposable to translation, rotation and scale"
                .into(),
        );
    }
    Ok(local)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ProjectFile,
        png_render::encode_png,
        raster::decode_texture_png,
        sculpt::{
            scene::{SceneEdit, SceneOperation},
            texture::TexturePlacement,
        },
    };

    fn select(doc: &mut Document, id: &str) {
        doc.edit_sculpt_scene(SceneEdit {
            operations: vec![SceneOperation::Select { id: id.into() }],
        })
        .unwrap();
    }

    #[test]
    fn scene_glb_preserves_every_objects_textures_through_reopen_and_reexport() {
        let mut source = Document::new(64, 64).unwrap();
        source
            .edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
                {"action":"create_primitive","id":"warm","name":"Copper",
                    "primitive":{"kind":"box","width":1,"height":1,"depth":1}},
                {"action":"create_primitive","id":"cool","name":"Ceramic",
                    "primitive":{"kind":"box","width":1,"height":1,"depth":1}},
                {"action":"create_primitive","id":"blank","name":"Uncoated",
                    "primitive":{"kind":"box","width":1,"height":1,"depth":1}}
            ]}})])
            .unwrap();
        let warm = [181, 88, 31, 255];
        let cool = [30, 112, 143, 255];
        for (id, color, roughness, metallic) in
            [("warm", warm, 0.27, 0.8), ("cool", cool, 0.67, 0.12)]
        {
            select(&mut source, id);
            let png = encode_png(2, 2, color.repeat(4)).unwrap();
            source
                .apply_texture(TexturePlacement::new(&png, "surface", 1001).unwrap())
                .unwrap();
            source
                .edit(&[
                    json!({"op":"fill_texture_channel","material":"surface","tile":1001,"layer":"base",
                        "channel":"roughness","value":roughness}),
                    json!({"op":"fill_texture_channel","material":"surface","tile":1001,"layer":"base",
                        "channel":"metallic","value":metallic}),
                ])
                .unwrap();
        }
        let exported = source.export_scene_glb(None).unwrap();
        assert_eq!(exported.summary.objects, 3);
        let imported = Document::from_scene_glb(&exported.bytes).unwrap();

        let path =
            std::env::temp_dir().join(format!("sculpt-textured-scene-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let directory = Temp(path);
        let file = ProjectFile::new(directory.0.join("scene.json"));
        file.create(imported).unwrap();
        let reopened = file.read().unwrap().document;
        let reexport = reopened.export_scene_glb(None).unwrap();
        assert_eq!(reexport.summary.objects, 3);

        for mut scene in [reopened, Document::from_scene_glb(&reexport.bytes).unwrap()] {
            let inspection = scene.inspect_sculpt_scene().unwrap();
            assert_eq!(inspection.objects.len(), 3);
            assert!(!inspection.objects[2].has_textures);
            let mut channels = Vec::new();
            for (object, expected) in [("object-1", warm), ("object-2", cool)] {
                select(&mut scene, object);
                let png = scene.texture_png("surface", 1001).unwrap();
                let pixels = decode_texture_png(png).unwrap();
                assert!(pixels.chunks_exact(4).all(|pixel| pixel == expected));
                channels.push(
                    scene
                        .texture_channel_png("surface", 1001, "roughness", None)
                        .unwrap(),
                );
            }
            assert_ne!(channels[0], channels[1]);
        }
    }
}
