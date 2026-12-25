//! Writes characters with their bones, weights and clips.
use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use super::{Buffer, Document, atlas::Atlases, scene::column_major};
use crate::sculpt::{
    EvaluatedMesh, MeshTransform,
    modifiers::ModifierEffect,
    rigging::{
        data::Keys,
        export::{FileClip, FileRig},
    },
    scene::{ObjectInspection, SceneTransform, placement},
};

/// The rate of keys for a project without a timeline.
const KEY_RATE: f64 = 30.0;

/// The nodes of a file and what hangs from what.
#[derive(Default)]
pub(super) struct Tree {
    pub(super) nodes: Vec<Value>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
}

impl Tree {
    pub(super) fn add(&mut self, node: Value) -> usize {
        self.nodes.push(node);
        self.children.push(Vec::new());
        self.nodes.len() - 1
    }

    pub(super) fn hang(&mut self, node: usize, holder: Option<usize>) {
        match holder {
            Some(holder) => self.children[holder].push(node),
            None => self.roots.push(node),
        }
    }

    /// The nodes and the ones that hang from nothing.
    pub(super) fn finish(mut self) -> (Vec<Value>, Vec<usize>) {
        for (node, children) in self.nodes.iter_mut().zip(self.children) {
            if !children.is_empty() {
                node["children"] = json!(children);
            }
        }
        (self.nodes, self.roots)
    }
}

/// The mesh of a character, split into parts that one skin of a file can move.
/// A skin names each bone one time, so a second bind pose of a bone needs a second skin.
pub(super) struct SkinnedMesh<'a> {
    rig: &'a FileRig,
    /// The place of each slot in the joints of each skin.
    skins: Vec<Vec<Option<u16>>>,
    /// The skin of each triangle.
    triangles: Vec<usize>,
}

impl<'a> SkinnedMesh<'a> {
    fn new(rig: &'a FileRig, triangles: &[[u32; 3]]) -> Result<Self, String> {
        let mut turn = vec![0; rig.bones.len()];
        // The slot that moves each bone, for each skin.
        let mut skins: Vec<Vec<Option<usize>>> = Vec::new();
        for (slot, (bone, _)) in rig.slots.iter().enumerate() {
            if skins.len() == turn[*bone] {
                skins.push(vec![None; rig.bones.len()]);
            }
            skins[turn[*bone]][*bone] = Some(slot);
            turn[*bone] += 1;
        }
        let mut found = Vec::with_capacity(triangles.len());
        for triangle in triangles {
            let used = || {
                let corners = triangle.iter().map(|&index| &rig.vertices[index as usize]);
                corners
                    .flatten()
                    .filter(|(_, weight)| *weight > 0.0)
                    .map(|(slot, _)| usize::from(*slot))
            };
            let fits = |skin: &Vec<Option<usize>>| {
                used().all(|slot| skin[rig.slots[slot].0].is_none_or(|other| other == slot))
            };
            let index = skins.iter().position(fits).unwrap_or(skins.len());
            if index == skins.len() {
                skins.push(vec![None; rig.bones.len()]);
            }
            for slot in used() {
                let place = &mut skins[index][rig.slots[slot].0];
                if place.is_some_and(|other| other != slot) {
                    return Err("one triangle follows two bind poses of a bone".into());
                }
                *place = Some(slot);
            }
            found.push(index);
        }
        let skins = skins
            .into_iter()
            .map(|skin| {
                let mut places = vec![None; rig.slots.len()];
                let mut slots: Vec<_> = skin.into_iter().flatten().collect();
                slots.sort_unstable();
                for (place, slot) in slots.into_iter().enumerate() {
                    places[slot] = Some(place as u16);
                }
                places
            })
            .collect();
        Ok(Self {
            rig,
            skins,
            triangles: found,
        })
    }

    pub(super) fn skins(&self) -> usize {
        self.skins.len()
    }

    /// The triangles of one material that one skin moves.
    pub(super) fn triangles(
        &self,
        mesh: &EvaluatedMesh<'_>,
        material: usize,
        skin: usize,
    ) -> Vec<[u32; 3]> {
        mesh.triangles
            .iter()
            .zip(mesh.material_indices)
            .zip(&self.triangles)
            .filter(|((_, of), in_skin)| **of as usize == material && **in_skin == skin)
            .map(|((triangle, _), _)| *triangle)
            .collect()
    }

    /// The joints and weights of some vertices, as attributes of a primitive.
    pub(super) fn attributes(
        &self,
        buffer: &mut Buffer,
        skin: usize,
        vertices: &[u32],
        attributes: &mut Value,
    ) -> Result<(), String> {
        let mut joints = Vec::with_capacity(vertices.len());
        let mut weights = Vec::with_capacity(vertices.len());
        for &vertex in vertices {
            let parts = self.rig.vertices[vertex as usize];
            joints.push(parts.map(|(slot, weight)| {
                let place = self.skins[skin][usize::from(slot)].filter(|_| weight > 0.0);
                place.unwrap_or(0)
            }));
            weights.push(parts.map(|(_, weight)| weight));
        }
        attributes["JOINTS_0"] = json!(buffer.joints(&joints)?);
        attributes["WEIGHTS_0"] = json!(buffer.floats(&weights, "VEC4", false)?);
        Ok(())
    }
}

/// A character with a skeleton in the file.
pub(super) struct Character {
    pub(super) rig: FileRig,
    /// From the skeleton to what the object hangs from.
    place: SceneTransform,
}

/// The characters of a scene, and why the skeletons of others stay in the project.
#[derive(Default)]
pub(in crate::sculpt) struct Characters {
    pub(super) written: BTreeMap<String, Character>,
    /// The bone that carries an object, and the place of the object on it.
    pub(super) carried: BTreeMap<String, (String, usize, SceneTransform)>,
    pub(in crate::sculpt) refused: BTreeMap<String, String>,
}

impl Characters {
    /// The skeleton that the file has for an object.
    pub(in crate::sculpt) fn rig(&self, object: &str) -> Option<&FileRig> {
        Some(&self.written.get(object)?.rig)
    }

    /// Adds a node for each bone. They come first, so that the import finds their
    /// names free. Returns the first node of each character.
    pub(super) fn add_bones(&self, tree: &mut Tree) -> BTreeMap<&str, usize> {
        let mut first = BTreeMap::new();
        for (id, character) in &self.written {
            first.insert(id.as_str(), tree.nodes.len());
            for bone in &character.rig.bones {
                tree.add(json!({"name":bone.name,"translation":bone.rest.translation,
                    "rotation":bone.rest.rotation_xyzw,"scale":bone.rest.scale}));
            }
        }
        first
    }

    /// Adds the clips. Characters that share a clip move together in it.
    pub(super) fn add_clips(
        &self,
        buffer: &mut Buffer,
        first: &BTreeMap<&str, usize>,
    ) -> Result<(), String> {
        let mut animations: Vec<(&FileClip, Vec<Value>, Vec<Value>)> = Vec::new();
        let mut known = HashMap::new();
        for (id, character) in &self.written {
            for clip in &character.rig.clips {
                let same = animations.iter().position(|(other, _, _)| {
                    other.name == clip.name && other.seconds == clip.seconds
                });
                let place = same.unwrap_or(animations.len());
                if same.is_none() {
                    animations.push((clip, Vec::new(), Vec::new()));
                }
                let (_, channels, samplers) = &mut animations[place];
                for (bone, track) in &clip.tracks {
                    let node = first[id.as_str()] + bone;
                    let turns = track.rotation.as_ref().map(unit_keys);
                    for (path, sampler) in [
                        (
                            "translation",
                            buffer.keys(track.translation.as_ref(), "VEC3", &mut known)?,
                        ),
                        ("rotation", buffer.keys(turns.as_ref(), "VEC4", &mut known)?),
                        (
                            "scale",
                            buffer.keys(track.scale.as_ref(), "VEC3", &mut known)?,
                        ),
                    ] {
                        let Some(sampler) = sampler else { continue };
                        channels.push(
                            json!({"sampler":samplers.len(),"target":{"node":node,"path":path}}),
                        );
                        samplers.push(sampler);
                    }
                }
            }
        }
        for (clip, channels, samplers) in animations {
            buffer
                .meta
                .animations
                .push(json!({"name":clip.name,"channels":channels,"samplers":samplers}));
        }
        Ok(())
    }
}

/// glTF wants rotations of length one. Keys that have it keep their exact numbers.
fn unit_keys(keys: &Keys<4>) -> Keys<4> {
    let mut keys = keys.clone();
    for value in &mut keys.values {
        let wide = value.map(f64::from);
        let length = wide.iter().map(|axis| axis * axis).sum::<f64>().sqrt();
        if (length - 1.0).abs() > 1e-6 {
            *value = wide.map(|axis| (axis / length) as f32);
        }
    }
    keys
}

impl Buffer {
    fn joints(&mut self, values: &[[u16; 4]]) -> Result<usize, String> {
        let view = self.add_view(Some(34962), |out| {
            use std::io::Write;
            for value in values.iter().flatten() {
                out.write_all(&value.to_le_bytes())?;
            }
            Ok(())
        })?;
        self.meta.accessors.push(
            json!({"bufferView":view,"componentType":5123,"count":values.len(),"type":"VEC4"}),
        );
        Ok(self.meta.accessors.len() - 1)
    }

    /// A sampler for one part of a track. `known` finds times that are in the file.
    fn keys<const N: usize>(
        &mut self,
        keys: Option<&Keys<N>>,
        kind: &str,
        known: &mut HashMap<Vec<u32>, usize>,
    ) -> Result<Option<Value>, String> {
        let Some(keys) = keys else { return Ok(None) };
        let bits: Vec<_> = keys.times.iter().map(|time| time.to_bits()).collect();
        let input = match known.get(&bits) {
            Some(&input) => input,
            None => {
                let times: Vec<_> = keys.times.iter().map(|&time| [time]).collect();
                let input = self.float_accessor(&times, "SCALAR", true, None)?;
                known.insert(bits, input);
                input
            }
        };
        let output = self.float_accessor(&keys.values, kind, false, None)?;
        let interpolation = if keys.step { "STEP" } else { "LINEAR" };
        Ok(Some(
            json!({"input":input,"output":output,"interpolation":interpolation}),
        ))
    }
}

impl Character {
    /// Writes the mesh. Returns its nodes, the first one for the object itself.
    pub(super) fn add_mesh(
        &self,
        document: &Document,
        (object, name, local): (&str, &str, SceneTransform),
        file: (&mut Buffer, &mut Atlases, &mut Vec<Value>, &mut Tree),
        first_bone: usize,
    ) -> Result<Vec<usize>, String> {
        let (buffer, atlases, meshes, tree) = file;
        let state = document.sculpt_object_state(object)?;
        let mesh = document.evaluate_sculpt_object(state, SceneTransform::default())?;
        let skinned = SkinnedMesh::new(&self.rig, mesh.triangles)?;
        let parts = document.encode_glb_mesh(state, &mesh, buffer, atlases, Some(&skinned))?;
        let mut nodes = Vec::new();
        for (primitives, places) in parts.into_iter().zip(&skinned.skins) {
            if primitives.is_empty() {
                continue;
            }
            let mut joints = Vec::new();
            let mut binds = Vec::new();
            for ((bone, bind), _) in self
                .rig
                .slots
                .iter()
                .zip(places)
                .filter(|(_, place)| place.is_some())
            {
                joints.push(first_bone + bone);
                binds.push(column_major(*bind).map(|value| value as f32));
            }
            let binds = buffer.float_accessor(&binds, "MAT4", false, None)?;
            buffer
                .meta
                .skins
                .push(json!({"name":name,"joints":joints,"inverseBindMatrices":binds}));
            let label = match nodes.len() {
                0 => name.to_owned(),
                number => format!("{name} {}", number + 1),
            };
            let mut node =
                json!({"name":label,"mesh":meshes.len(),"skin":buffer.meta.skins.len()-1});
            // It does not move the mesh, but what else hangs from the object.
            if local != SceneTransform::default() {
                node["matrix"] = json!(column_major(local));
            }
            meshes.push(json!({"name":label,"primitives":primitives}));
            nodes.push(tree.add(node));
        }
        if nodes.is_empty() {
            return Err(format!(
                "Sculpt object {name:?} has no exportable triangles"
            ));
        }
        Ok(nodes)
    }

    /// Joins the bones, and hangs the skeleton where the object is.
    pub(super) fn hang_bones(
        &self,
        tree: &mut Tree,
        first_bone: usize,
        name: &str,
        mut holder: Option<usize>,
    ) {
        if self.place != SceneTransform::default() {
            let node =
                json!({"name":format!("{name} placement"),"matrix":column_major(self.place)});
            let place = tree.add(node);
            tree.hang(place, holder);
            holder = Some(place);
        }
        for (index, bone) in self.rig.bones.iter().enumerate() {
            let above = bone.parent.map(|parent| first_bone + parent);
            tree.hang(first_bone + index, above.or(holder));
        }
    }
}

impl Document {
    /// Finds the characters whose skeletons a GLB can hold, of the scene or only the
    /// active one. With them comes the scene that is left: their meshes at rest,
    /// without a rig, and all else in its pose.
    pub(in crate::sculpt) fn characters_for_glb(
        &self,
        whole_scene: bool,
    ) -> Result<(Characters, Option<Self>), String> {
        let mut found = Characters::default();
        if self.sculpt_states().all(|state| state.rig.is_none()) {
            return Ok((found, None));
        }
        let scene = self.inspect_sculpt_scene()?;
        let rigged = scene.objects.iter().filter(|object| {
            !object.rig_bones.is_empty() && (whole_scene || Some(object.id) == scene.active)
        });
        for object in rigged {
            match self.character_for_glb(object, &scene.objects, whole_scene) {
                Ok(character) => drop(found.written.insert(object.id.into(), character)),
                Err(reason) => drop(found.refused.insert(object.id.into(), reason)),
            }
        }
        if found.written.is_empty() {
            return Ok((found, None));
        }
        let mut rest = self.clone();
        rest.fix_sculpt_attachments()?;
        for id in found.written.keys() {
            let bounds = self.mesh_assets.get(&self.sculpt_object_state(id)?.asset)?;
            let state = rest.sculpt_modifier_state_mut(id)?;
            state.rig = None;
            state.transform = MeshTransform::default();
            state.summary.bounds = bounds.summary.bounds;
        }
        for object in &scene.objects {
            let (Some(parent), Some(bone)) = (object.parent, object.bone) else {
                continue;
            };
            if found.written.contains_key(parent) {
                let bones = self.sculpt_rig(parent)?.bones();
                let bone = bones.iter().position(|saved| saved.id == bone);
                let bone = bone.expect("checked attachment");
                let place = (parent.to_owned(), bone, object.local);
                found.carried.insert(object.id.into(), place);
            }
        }
        // A skew has to be baked into all meshes, and then no skeleton fits them.
        let skewed = rest.inspect_sculpt_scene()?.objects.iter().any(|object| {
            let carried = found.carried.get(object.id);
            !carried
                .map_or(object.local, |(_, _, local)| *local)
                .is_trs()
        });
        if whole_scene && skewed {
            let reason = "an object of the scene has a skewed transform";
            for (id, _) in std::mem::take(&mut found.written) {
                found.refused.insert(id, reason.into());
            }
            found.carried.clear();
            return Ok((found, None));
        }
        Ok((found, Some(rest)))
    }

    /// The parts of one character, or the reason why its skeleton cannot be in the file.
    fn character_for_glb(
        &self,
        object: &ObjectInspection<'_>,
        scene: &[ObjectInspection<'_>],
        whole_scene: bool,
    ) -> Result<Character, String> {
        let state = self.sculpt_object_state(object.id)?;
        if state.hidden_in_evaluation {
            return Err("the object is hidden".into());
        }
        if let Some(modifier) = state.modifiers.iter().find(|modifier| modifier.enabled) {
            return Err(format!("the modifier {:?} changes the mesh", modifier.id));
        }
        for other in scene {
            let stack = self.sculpt_modifier_stack(other.id)?;
            if let Some(modifier) = stack.iter().find(|modifier| {
                modifier.enabled
                    && matches!(&modifier.effect, ModifierEffect::Boolean { operand, .. } if operand == object.id)
            }) {
                return Err(format!(
                    "the modifier {:?} of {:?} uses the posed mesh",
                    modifier.id, other.id
                ));
            }
        }
        let asset = self.mesh_assets.get(&state.asset)?;
        let mut place = placement(state, asset.summary.bounds.center());
        if whole_scene {
            place = object.local.compose(place);
            let mut above = Some(object);
            while let Some(link) = above {
                if link.local.mirrors() {
                    return Err(format!("the transform of {:?} mirrors it", link.id));
                }
                above = link
                    .parent
                    .and_then(|id| scene.iter().find(|object| object.id == id));
            }
        }
        let rate = self.timeline.map_or(KEY_RATE, |timeline| timeline.fps);
        let rig = self.sculpt_rig(object.id)?;
        let rig = rig.for_file(&asset.mesh, &self.mesh_assets, rate)?;
        SkinnedMesh::new(&rig, &asset.mesh.triangles)?;
        Ok(Character { rig, place })
    }

    /// Writes the active object with its skeleton. The document has its mesh at rest.
    pub(super) fn export_character_glb(&self, characters: &Characters) -> Result<Vec<u8>, String> {
        let scene = self.inspect_sculpt_scene()?;
        let id = scene.active.ok_or("document has no Sculpt mesh")?;
        let object = scene.objects.iter().find(|object| object.id == id);
        let name = object.ok_or("document has no Sculpt mesh")?.name;
        let character = &characters.written[id];
        let mut buffer = Buffer::new();
        let mut tree = Tree::default();
        let mut meshes = Vec::new();
        let first = characters.add_bones(&mut tree);
        let nodes = character.add_mesh(
            self,
            (id, name, SceneTransform::default()),
            (&mut buffer, &mut Atlases::new(), &mut meshes, &mut tree),
            first[id],
        )?;
        for node in nodes {
            tree.hang(node, None);
        }
        character.hang_bones(&mut tree, first[id], name, None);
        characters.add_clips(&mut buffer, &first)?;
        let (nodes, roots) = tree.finish();
        buffer.finish_scene(json!({"nodes":roots}), nodes, meshes, super::GLB_MAX_BYTES)
    }
}
