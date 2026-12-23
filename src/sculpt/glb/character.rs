//! Reads the skeletons, skin weights and motion clips of a glTF file.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use super::{
    accessor,
    import::clip as clip_text,
    model::{Hierarchy, object_id},
    read::{self, Node, Primitive, Root, Skipped},
    scene::read_local_transform,
};
use crate::sculpt::{
    Document,
    animation::{SculptPose, unit},
    density::DENSE_MAX_VERTICES,
    rigging::{
        MAX_BONES, MAX_CLIPS, RigBone, RigClip,
        data::{
            Clip, ClipTrack, Keys, MAX_CHANNEL_KEYS, MAX_CLIP_SECONDS, MAX_CLIP_VALUES, RigData,
            Skin, SkinSlot, VertexWeights,
        },
        quoted_list,
    },
    scene::SceneTransform,
};

/// Extra keys that follow a cubic curve closely enough for any frame rate.
const CURVE_STEP: f32 = 1.0 / 60.0;

/// The meshes that one skeleton moves. They become one object.
pub(super) struct Character {
    /// Nodes that hold a skinned mesh, in the order of the scene.
    pub(super) meshes: Vec<usize>,
    pub(super) bones: Vec<RigBone>,
    pub(super) bind_differs: bool,
    pub(super) slots: Vec<SkinSlot>,
    /// The slot of each joint, for each skin.
    pub(super) skins: BTreeMap<usize, Vec<u16>>,
    /// The bone of each node that can carry another mesh.
    pub(super) carriers: BTreeMap<usize, String>,
    /// The name of the skin or of the node above the skeleton.
    pub(super) name: Option<String>,
}

/// A name for each node, which a clip and a bone use to find each other.
fn node_names(root: &Root) -> Vec<String> {
    let mut used = BTreeSet::new();
    root.nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let name = clean_name(node.name.as_deref())
                .filter(|name| !used.contains(name))
                .unwrap_or_else(|| {
                    let base = node.name.as_deref().map(|name| clip_text(name, 100));
                    let base = clean_name(base).unwrap_or_else(|| "Node".into());
                    format!("{base} {index}")
                });
            used.insert(name.clone());
            name
        })
        .collect()
}

pub(super) fn clean_name(name: Option<&str>) -> Option<String> {
    let name: String = name?
        .chars()
        .filter(|letter| !letter.is_control())
        .collect();
    let name = clip_text(name.trim(), 128).trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The position, rotation and scale of a bone node.
fn rest_pose(node: &Node) -> Result<SculptPose, String> {
    let pose = if node.matrix.is_some() {
        decompose(read_local_transform(node)?)?
    } else {
        SculptPose {
            translation: node.translation.unwrap_or([0.0; 3]),
            rotation_xyzw: unit(node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]))?,
            scale: node.scale.unwrap_or([1.0; 3]),
        }
    };
    pose.local_matrix().map_err(|_| {
        "a bone needs a positive scale and no skew. Apply the scale of the armature in the modelling program and export again".to_string()
    })?;
    Ok(pose)
}

fn decompose(matrix: SceneTransform) -> Result<SculptPose, String> {
    let column = |index: usize| matrix.0.map(|row| row[index]);
    let mut scale: [f64; 3] =
        std::array::from_fn(|axis| column(axis).iter().map(|v| v * v).sum::<f64>().sqrt());
    if matrix.mirrors() {
        scale = scale.map(|value| -value);
    }
    let m: [[f64; 3]; 3] =
        std::array::from_fn(|row| std::array::from_fn(|axis| matrix.0[row][axis] / scale[axis]));
    let trace = m[0][0] + m[1][1] + m[2][2];
    let rotation = if trace > 0.0 {
        [
            m[2][1] - m[1][2],
            m[0][2] - m[2][0],
            m[1][0] - m[0][1],
            1.0 + trace,
        ]
    } else {
        let i = (0..3).fold(0, |best, axis| {
            if m[axis][axis] > m[best][best] {
                axis
            } else {
                best
            }
        });
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let mut value = [0.0; 4];
        value[i] = 1.0 + m[i][i] - m[j][j] - m[k][k];
        value[j] = m[j][i] + m[i][j];
        value[k] = m[k][i] + m[i][k];
        value[3] = m[k][j] - m[j][k];
        value
    };
    let pose = SculptPose {
        translation: column(3),
        rotation_xyzw: unit(rotation)?,
        scale,
    };
    let again = pose.matrix_from_unit_pose();
    let size = scale
        .iter()
        .fold(0.0_f64, |size, value| size.max(value.abs()));
    let same = (0..3).all(|row| {
        (0..3).all(|axis| (again.0[row][axis] - matrix.0[row][axis]).abs() <= 1e-4 * size)
    });
    if same {
        Ok(pose)
    } else {
        Err("a bone has a skewed matrix. Apply the scale of the armature in the modelling program and export again".into())
    }
}

/// Finds the characters of a scene. Skins that share a joint are one character.
pub(super) fn characters(root: &Root, tree: &Hierarchy) -> Result<Vec<Character>, String> {
    let mut groups: Vec<(BTreeSet<usize>, BTreeSet<usize>, Vec<usize>)> = Vec::new();
    for &index in &tree.order {
        let node = &root.nodes[index];
        let (Some(_), Some(skin)) = (node.mesh, node.skin) else {
            continue;
        };
        let label = root.node_label(index);
        let joints = &root
            .skins
            .get(skin)
            .ok_or_else(|| format!("{label}: skins[{skin}] does not exist"))?
            .joints;
        if joints.is_empty() {
            return Err(format!("{}: it has no joints", root.skin_label(skin)));
        }
        for &joint in joints {
            if !tree.seen.get(joint).is_some_and(|seen| *seen) {
                return Err(format!(
                    "{}: the joint {} is not in the scene",
                    root.skin_label(skin),
                    root.node_label(joint)
                ));
            }
        }
        let joints: BTreeSet<_> = joints.iter().copied().collect();
        let mut merged = (joints, BTreeSet::from([skin]), Vec::new());
        let mut rest = Vec::new();
        for group in groups {
            if group.0.is_disjoint(&merged.0) {
                rest.push(group);
            } else {
                merged.0.extend(group.0);
                merged.1.extend(group.1);
                merged.2.extend(group.2);
            }
        }
        merged.2.push(index);
        rest.push(merged);
        groups = rest;
    }
    let names = node_names(root);
    groups
        .into_iter()
        .map(|(joints, skins, meshes)| character(root, tree, &names, &joints, &skins, meshes))
        .collect()
}

fn character(
    root: &Root,
    tree: &Hierarchy,
    names: &[String],
    joints: &BTreeSet<usize>,
    skins: &BTreeSet<usize>,
    meshes: Vec<usize>,
) -> Result<Character, String> {
    let mut needed = joints.clone();
    for &joint in joints {
        let mut above = tree.parents[joint];
        while let Some(index) = above {
            if !needed.insert(index) {
                break;
            }
            above = tree.parents[index];
        }
    }
    if needed.len() >= MAX_BONES {
        return Err(format!(
            "The skeleton has {} bones and Sculpt holds at most {}. Remove bones that move nothing and export again.",
            needed.len(),
            MAX_BONES - 1
        ));
    }
    // Empty nodes below a joint are often sockets for things that a character holds.
    let mut below = joints.clone();
    for &index in &tree.order {
        if tree.parents[index].is_some_and(|parent| below.contains(&parent))
            && root.nodes[index].mesh.is_none()
            && (needed.contains(&index) || needed.len() < MAX_BONES - 1)
        {
            below.insert(index);
            needed.insert(index);
        }
    }

    let order: Vec<_> = tree
        .order
        .iter()
        .copied()
        .filter(|index| needed.contains(index))
        .collect();
    let mut used = BTreeSet::new();
    let ids: BTreeMap<_, _> = order
        .iter()
        .map(|&index| (index, object_id(&names[index], &mut used)))
        .collect();
    let mut rests = BTreeMap::new();
    let mut worlds: BTreeMap<usize, SceneTransform> = BTreeMap::new();
    for &index in &order {
        let rest = rest_pose(&root.nodes[index])
            .map_err(|error| format!("{}: {error}", root.node_label(index)))?;
        let local = rest.local_matrix()?;
        let above = tree.parents[index].map(|parent| worlds[&parent]);
        worlds.insert(index, above.map_or(local, |above| above.compose(local)));
        rests.insert(index, rest);
    }
    let tops: Vec<_> = order
        .iter()
        .copied()
        .filter(|&index| tree.parents[index].is_none())
        .collect();
    let shared = (tops.len() > 1).then(|| object_id("Root", &mut used));
    let length = |index: usize| {
        let nearest = order
            .iter()
            .filter(|&&child| tree.parents[child] == Some(index))
            .map(|child| {
                let [x, y, z] = rests[child].translation;
                x.hypot(y).hypot(z)
            })
            .filter(|&length| length > 1e-6)
            .fold(f64::INFINITY, f64::min);
        nearest.min(1e6)
    };
    let mut lengths: BTreeMap<usize, f64> = BTreeMap::new();
    for &index in &order {
        let own = length(index);
        let above = tree.parents[index].map_or(0.2, |parent| lengths[&parent]);
        let own = if own < 1e6 { own } else { above * 0.5 };
        lengths.insert(index, own.max(1e-6));
    }
    let mut bones = Vec::with_capacity(order.len() + 1);
    if let Some(id) = &shared {
        bones.push(RigBone {
            id: id.clone(),
            name: "Root of the scene".into(),
            parent: None,
            rest: SculptPose::default(),
            length: 1.0,
        });
    }
    bones.extend(order.iter().map(|&index| {
        RigBone {
            id: ids[&index].clone(),
            name: names[index].clone(),
            parent: tree.parents[index]
                .map(|parent| ids[&parent].clone())
                .or_else(|| shared.clone()),
            rest: rests[&index],
            length: lengths[&index],
        }
    }));

    let mut slots: Vec<SkinSlot> = Vec::new();
    let mut slot_of = HashMap::new();
    let mut skin_slots = BTreeMap::new();
    let mut bind_differs = false;
    for &skin in skins {
        let binds = root.skins[skin].inverse_bind_matrices;
        let joints = &root.skins[skin].joints;
        let binds = binds
            .map(|accessor| {
                accessor::read::<16>(root, tree.binary, accessor, 4 * MAX_BONES, &|| {
                    format!("{}, inverseBindMatrices", root.skin_label(skin))
                })
            })
            .transpose()?;
        if let Some(binds) = &binds
            && binds.len() < joints.len()
        {
            return Err(format!(
                "{}: it has {} inverseBindMatrices for {} joints",
                root.skin_label(skin),
                binds.len(),
                joints.len()
            ));
        }
        let mut mine = Vec::with_capacity(joints.len());
        for (number, joint) in joints.iter().enumerate() {
            let bind = binds
                .as_ref()
                .map_or_else(SceneTransform::default, |binds| {
                    let matrix = binds[number];
                    SceneTransform(std::array::from_fn(|row| {
                        std::array::from_fn(|column| matrix[column * 4 + row])
                    }))
                });
            let key = (*joint, bind.0.map(|row| row.map(f64::to_bits)));
            let slot = *slot_of.entry(key).or_insert_with(|| {
                bind_differs |= moves(worlds[joint].compose(bind));
                slots.push(SkinSlot {
                    bone: ids[joint].clone(),
                    bind,
                });
                slots.len() - 1
            });
            mine.push(slot as u16);
        }
        skin_slots.insert(skin, mine);
    }
    if slots.len() > 4 * MAX_BONES {
        return Err("The character has too many skins with different bind poses. Join its meshes and export again.".into());
    }
    let name = skins
        .iter()
        .find_map(|&skin| clean_name(root.skins[skin].name.as_deref()))
        .or_else(|| {
            let above = joints.iter().find(|&&joint| {
                tree.parents[joint].is_none_or(|parent| !joints.contains(&parent))
            })?;
            let holder = tree.parents[*above].unwrap_or(*above);
            clean_name(root.nodes[holder].name.as_deref())
        });
    Ok(Character {
        meshes,
        bones,
        bind_differs,
        slots,
        skins: skin_slots,
        carriers: below
            .into_iter()
            .map(|index| (index, ids[&index].clone()))
            .collect(),
        name,
    })
}

/// Whether a matrix moves a point of the mesh by more than rounding.
fn moves(matrix: SceneTransform) -> bool {
    let identity = SceneTransform::default();
    matrix
        .0
        .iter()
        .flatten()
        .zip(identity.0.iter().flatten())
        .any(|(value, still)| (value - still).abs() > 1e-4)
}

/// The weights of a primitive, as slots of the character.
pub(super) fn vertex_weights(
    root: &Root,
    binary: &[u8],
    primitive: &Primitive,
    slots: &[u16],
    count: usize,
    at: &str,
    skipped: &mut Skipped,
) -> Result<Vec<VertexWeights>, String> {
    let mut parts: Vec<Vec<(u16, f64)>> = vec![Vec::new(); count];
    let mut set = 0;
    while let Some(&joints) = primitive.attributes.get(&format!("JOINTS_{set}")) {
        let name = format!("WEIGHTS_{set}");
        let weights = *primitive
            .attributes
            .get(&name)
            .ok_or_else(|| format!("{at}: it has JOINTS_{set} but no {name}"))?;
        let joints = accessor::read::<4>(root, binary, joints, DENSE_MAX_VERTICES, &|| {
            format!("{at}, JOINTS_{set}")
        })?;
        let weights = accessor::read::<4>(root, binary, weights, DENSE_MAX_VERTICES, &|| {
            format!("{at}, {name}")
        })?;
        if joints.len() != count || weights.len() != count {
            return Err(format!(
                "{at}: it has {count} vertices, but another number of JOINTS_{set} or {name}"
            ));
        }
        for ((part, joints), weights) in parts.iter_mut().zip(joints).zip(weights) {
            for (joint, weight) in joints.into_iter().zip(weights) {
                if weight <= 0.0 {
                    continue;
                }
                let slot = *slots.get(joint as usize).ok_or_else(|| {
                    format!(
                        "{at}, JOINTS_{set}: joint {joint} does not exist, because the skin has {} joints",
                        slots.len()
                    )
                })?;
                match part.iter_mut().find(|(saved, _)| *saved == slot) {
                    Some((_, saved)) => *saved += weight,
                    None => part.push((slot, weight)),
                }
            }
        }
        set += 1;
    }
    if set == 0 {
        return Err(format!(
            "{at}: its node has a skin, but it has no JOINTS_0. Bind the mesh to the armature and export again."
        ));
    }
    let mut cut = false;
    let result = parts
        .into_iter()
        .map(|mut part| {
            part.sort_by(|a, b| b.1.total_cmp(&a.1));
            cut |= part.len() > 4;
            part.truncate(4);
            let total: f64 = part.iter().map(|(_, weight)| weight).sum();
            // A vertex without weights follows the first joint.
            let mut vertex: VertexWeights = [(slots[0], 0.0); 4];
            vertex[0].1 = 1.0;
            for (saved, (slot, weight)) in vertex.iter_mut().zip(part) {
                *saved = (slot, (weight / total) as f32);
            }
            vertex
        })
        .collect();
    if cut {
        skipped.add(
            "more than four bones on a vertex",
            at.into(),
            "The four strongest bones move the vertex.",
        );
    }
    Ok(result)
}

/// A motion of a file, before it belongs to a character.
pub(super) struct FileClip {
    pub(super) name: String,
    pub(super) channels: usize,
    pub(super) clip: Clip,
}

fn channel<const N: usize>(
    root: &Root,
    binary: &[u8],
    sampler: &read::AnimationSampler,
    at: &str,
) -> Result<Keys<N>, String> {
    let kind = sampler.interpolation.as_deref().unwrap_or("LINEAR");
    let cubic = match kind {
        "LINEAR" | "STEP" => false,
        "CUBICSPLINE" => true,
        _ => {
            return Err(format!(
                "{at}: the interpolation {kind:?} is not part of glTF"
            ));
        }
    };
    let times: Vec<f32> =
        accessor::read::<1>(root, binary, sampler.input, MAX_CHANNEL_KEYS, &|| {
            format!("{at}, times")
        })?
        .into_iter()
        .map(|[time]| time as f32)
        .collect();
    if times[0] < 0.0
        || f64::from(times[times.len() - 1]) > MAX_CLIP_SECONDS
        || times.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(format!(
            "{at}: its times have to rise from 0 to at most {MAX_CLIP_SECONDS} seconds"
        ));
    }
    let limit = 3 * MAX_CHANNEL_KEYS;
    let values = accessor::read::<N>(root, binary, sampler.output, limit, &|| {
        format!("{at}, values")
    })?;
    if values.len() != times.len() * if cubic { 3 } else { 1 } {
        return Err(format!(
            "{at}: it has {} times for {} values",
            times.len(),
            values.len()
        ));
    }
    if cubic {
        return curve(&times, &values, at);
    }
    Ok(Keys {
        step: kind == "STEP",
        times,
        values: values
            .into_iter()
            .map(|row| row.map(|v| v as f32))
            .collect(),
    })
}

/// Replaces a cubic curve with close straight steps.
fn curve<const N: usize>(times: &[f32], values: &[[f64; N]], at: &str) -> Result<Keys<N>, String> {
    let mut keys = Keys {
        step: false,
        times: vec![times[0]],
        values: vec![values[1].map(|value| value as f32)],
    };
    for (index, pair) in times.windows(2).enumerate() {
        let span = pair[1] - pair[0];
        let steps = (span / CURVE_STEP).ceil().max(1.0) as usize;
        if keys.times.len() + steps > MAX_CHANNEL_KEYS {
            return Err(format!("{at}: the curve is too long"));
        }
        // Each key has an incoming tangent, a value and an outgoing tangent.
        let [from, leave] = [values[3 * index + 1], values[3 * index + 2]];
        let [arrive, to] = [values[3 * index + 3], values[3 * index + 4]];
        for step in 1..=steps {
            let t = step as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            let time = if step == steps {
                pair[1]
            } else {
                pair[0] + span * t as f32
            };
            if keys.times.last().is_some_and(|&last| last >= time) {
                continue;
            }
            keys.times.push(time);
            keys.values.push(std::array::from_fn(|axis| {
                let value = (2.0 * t3 - 3.0 * t2 + 1.0) * from[axis]
                    + (t3 - 2.0 * t2 + t) * f64::from(span) * leave[axis]
                    + (3.0 * t2 - 2.0 * t3) * to[axis]
                    + (t3 - t2) * f64::from(span) * arrive[axis];
                value as f32
            }));
        }
    }
    Ok(keys)
}

/// Reads all motions of a file. Each track has the name of the node it moves.
pub(super) fn clips(
    root: &Root,
    binary: &[u8],
    skipped: &mut Skipped,
) -> Result<Vec<FileClip>, String> {
    if root.animations.len() > MAX_CLIPS {
        return Err(format!(
            "The GLB has {} clips and Sculpt reads at most {MAX_CLIPS}. Export fewer clips.",
            root.animations.len()
        ));
    }
    let names = node_names(root);
    let mut used = BTreeSet::new();
    let mut values = 0;
    root.animations
        .iter()
        .enumerate()
        .map(|(index, animation)| {
            let label = read::label("animations", index, animation.name.as_deref());
            let mut tracks: BTreeMap<usize, ClipTrack> = BTreeMap::new();
            for (number, entry) in animation.channels.iter().enumerate() {
                let at = format!("{label}, channel {number}");
                let Some(node) = entry.target.node else {
                    continue;
                };
                let bone = names
                    .get(node)
                    .ok_or_else(|| format!("{at}: nodes[{node}] does not exist"))?;
                let sampler = animation.samplers.get(entry.sampler).ok_or_else(|| {
                    format!("{at}: samplers[{}] does not exist", entry.sampler)
                })?;
                let track = tracks.entry(node).or_insert_with(|| ClipTrack {
                    bone: bone.clone(),
                    translation: None,
                    rotation: None,
                    scale: None,
                });
                let at = format!("{at} ({bone:?} {})", entry.target.path);
                match entry.target.path.as_str() {
                    "translation" => {
                        let keys = channel::<3>(root, binary, sampler, &at)?;
                        values += 4 * keys.times.len();
                        track.translation = Some(keys);
                    }
                    "rotation" => {
                        let keys = channel::<4>(root, binary, sampler, &at)?;
                        if keys.values.iter().any(|key| unit(key.map(f64::from)).is_err()) {
                            return Err(format!("{at}: a rotation is zero"));
                        }
                        values += 5 * keys.times.len();
                        track.rotation = Some(keys);
                    }
                    "scale" => {
                        let mut keys = channel::<3>(root, binary, sampler, &at)?;
                        if keys.values.iter().flatten().any(|&axis| axis < 0.0) {
                            return Err(format!("{at}: a bone cannot have a negative scale"));
                        }
                        // Zero hides a part. The smallest scale does the same.
                        for axis in keys.values.iter_mut().flatten() {
                            *axis = axis.max(1.1e-6);
                        }
                        values += 4 * keys.times.len();
                        track.scale = Some(keys);
                    }
                    _ => skipped.add(
                        "animation of morph targets",
                        label.clone(),
                        "The shape stays at the default weights.",
                    ),
                }
                if values > MAX_CLIP_VALUES {
                    return Err(format!("{label}: the file has too many keys. Export fewer clips, or fewer keys in each second."));
                }
            }
            let tracks: Vec<_> = tracks
                .into_values()
                .filter(|track| {
                    track.translation.is_some() || track.rotation.is_some() || track.scale.is_some()
                })
                .collect();
            let base = clean_name(animation.name.as_deref())
                .map(|name| clip_text(&name, 120).to_owned())
                .unwrap_or_else(|| format!("Clip {}", index + 1));
            let mut name = base.clone();
            let mut number = 2;
            while !used.insert(name.clone()) {
                name = format!("{base} {number}");
                number += 1;
            }
            Ok(FileClip {
                name,
                channels: animation.channels.len(),
                clip: Clip {
                    seconds: tracks.iter().map(length).fold(0.0, f64::max),
                    tracks,
                },
            })
        })
        .collect()
}

fn length(track: &ClipTrack) -> f64 {
    fn end<const N: usize>(keys: &Option<Keys<N>>) -> f64 {
        keys.as_ref()
            .and_then(|keys| keys.times.last())
            .map_or(0.0, |&time| f64::from(time))
    }
    end(&track.translation)
        .max(end(&track.rotation))
        .max(end(&track.scale))
}

/// A clip that a character has now.
#[derive(Clone, Debug, Serialize)]
pub struct AddedClip {
    pub name: String,
    pub seconds: f64,
    /// Bones that the clip moves.
    pub bones: usize,
    /// The character had a clip with this name before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct AddedClips {
    pub object: String,
    pub clips: Vec<AddedClip>,
    /// Names in the clips that the character has no bone for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_bones: Vec<String>,
    /// Clips that move no bone of the character.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_added: Vec<String>,
}

/// The clips of a file, ready for a character of a project.
pub struct ClipPlacement {
    clips: Vec<FileClip>,
}

impl ClipPlacement {
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        let (root, binary, mut skipped) = read::read(bytes)?;
        let clips = clips(&root, binary, &mut skipped)?;
        if clips.is_empty() {
            return Err(
                "The GLB has no animation clips. Export the actions of the armature.".into(),
            );
        }
        Ok(Self { clips })
    }
}

impl Document {
    /// Gives a character the clips of a file. Bones and tracks match by name.
    pub fn add_sculpt_clips(
        &mut self,
        object: Option<&str>,
        placement: &ClipPlacement,
    ) -> Result<AddedClips, String> {
        let object = self.sculpt_rigged_object(object)?;
        let report = self.attach_clips(&object, &placement.clips)?;
        if report.clips.is_empty() {
            let rig = self.sculpt_rig(&object)?;
            return Err(format!(
                "No clip fits {object:?}, because no name matches. The clips move {}. The skeleton has {}",
                quoted_list(report.missing_bones.iter().map(String::as_str)),
                quoted_list(rig.bones().iter().map(|bone| bone.name.as_str()))
            ));
        }
        self.validate_sculpt_rig(&object)?;
        Ok(report)
    }

    pub(super) fn attach_clips(
        &mut self,
        object: &str,
        clips: &[FileClip],
    ) -> Result<AddedClips, String> {
        let mut rig = self.sculpt_rig(object)?.clone();
        let mut report = AddedClips {
            object: object.into(),
            clips: Vec::new(),
            missing_bones: Vec::new(),
            not_added: Vec::new(),
        };
        let names: BTreeSet<String> = rig.bones().iter().map(|bone| bone.name.clone()).collect();
        let mut missing = BTreeSet::new();
        for file in clips {
            let (tracks, others): (Vec<_>, Vec<_>) = file
                .clip
                .tracks
                .iter()
                .cloned()
                .partition(|track| names.contains(&track.bone));
            missing.extend(others.into_iter().map(|track| track.bone));
            if tracks.is_empty() {
                report.not_added.push(file.name.clone());
                continue;
            }
            report.clips.push(AddedClip {
                name: file.name.clone(),
                seconds: file.clip.seconds,
                bones: tracks.len(),
                replaced: rig.clips().iter().any(|clip| clip.name == file.name),
            });
            let (asset, data) = RigData::clip(&Clip {
                seconds: file.clip.seconds,
                tracks,
            })?;
            self.mesh_assets.1.insert(asset.clone(), data);
            rig.add_clip(RigClip {
                name: file.name.clone(),
                seconds: file.clip.seconds,
                asset,
            });
        }
        report.missing_bones = missing.into_iter().collect();
        self.set_sculpt_rig(object, rig)?;
        Ok(report)
    }
}

/// The skin asset of a character, for the vertices of its mesh.
pub(super) fn skin_data(
    character: &mut Character,
    vertices: Vec<VertexWeights>,
) -> Result<(String, RigData), String> {
    RigData::skin(Skin {
        slots: std::mem::take(&mut character.slots),
        vertices,
    })
}
