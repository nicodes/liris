use std::collections::{BTreeSet, HashMap, HashSet};

use crate::sculpt::{
    Bounds, MAX_COORD, Mesh, MeshPool, Point, bounded,
    components::{VertexId, point_key},
    cross, dot, normalize,
    scene::{SceneBounds, SceneTransform},
    sub, vertex_key,
};

use super::{
    MAX_WEIGHT_ROWS, RigAutomaticWeights, RigBinding, RigInfluence, RigVertexInspection,
    data::{Skin, VertexWeights},
    pose::Skeleton,
};

fn saved_skin<'a>(binding: &RigBinding, assets: &'a MeshPool) -> Result<Option<&'a Skin>, String> {
    let RigAutomaticWeights::Mesh { skin, .. } = &binding.automatic else {
        return Ok(None);
    };
    let skin = assets.rig_data(skin)?.as_skin();
    Ok(Some(skin.ok_or("The rig has no skin weights")?))
}

pub(super) struct Weld {
    pub vertices: Vec<Point>,
    mapping: Vec<usize>,
    /// One mesh vertex for each welded vertex.
    first: Vec<usize>,
}

pub(super) fn weld(mesh: &Mesh) -> Weld {
    let mut ids = HashMap::with_capacity(mesh.positions.len());
    let mut vertices = Vec::new();
    let mut first = Vec::new();
    let mapping = mesh
        .positions
        .iter()
        .enumerate()
        .map(|(render, &point)| {
            *ids.entry(point_key(point)).or_insert_with(|| {
                let index = vertices.len();
                vertices.push(point);
                first.push(render);
                index
            })
        })
        .collect();
    Weld {
        vertices,
        mapping,
        first,
    }
}

pub(super) fn validate(
    binding: &RigBinding,
    pose: &Skeleton<'_>,
    mesh: &Mesh,
    assets: &MeshPool,
) -> Result<(), String> {
    if let Some(skin) = saved_skin(binding, assets)? {
        if skin.vertices.len() != mesh.positions.len() {
            return Err("The skin weights belong to another mesh".into());
        }
        if let Some(slot) = skin
            .slots
            .iter()
            .find(|slot| !pose.indices.contains_key(slot.bone.as_str()))
        {
            return Err(format!("The skin needs the bone {:?}", slot.bone));
        }
    }
    if binding.weights.len() > MAX_WEIGHT_ROWS {
        return Err("A skin binding supports at most 2048 explicit vertex weight overrides".into());
    }
    if matches!(binding.automatic, RigAutomaticWeights::Nearest)
        && mesh.positions.len().saturating_mul(pose.indices.len()) > 6_400_000
    {
        return Err("Automatic rig weights exceed the per-mesh work budget. Choose root weights or a smaller mesh or skeleton.".into());
    }
    if let RigAutomaticWeights::Root { bone } = &binding.automatic
        && !pose.is_root(bone)
    {
        return Err("Root skin weights require the rig's root bone".into());
    }
    // This runs for each saved revision when a project opens, so it must be quick.
    if binding.weights.is_empty() {
        return Ok(());
    }
    let count = weld(mesh).vertices.len();
    for (&vertex, influences) in &binding.weights {
        if vertex as usize >= count || influences.is_empty() || influences.len() > 4 {
            return Err(
                "An explicit skin weight row needs a valid vertex and one to four influences"
                    .into(),
            );
        }
        let mut bones = BTreeSet::new();
        let mut total = 0.0;
        for influence in influences {
            if !pose.indices.contains_key(influence.bone.as_str())
                || !bones.insert(&influence.bone)
                || !(0.0..=1.0).contains(&influence.weight)
                || influence.weight == 0.0
            {
                return Err(
                    "Skin weights need distinct saved bones with positive finite weights".into(),
                );
            }
            total += influence.weight;
        }
        if (total - 1.0).abs() > 1e-6 {
            return Err("Skin weights for a vertex must sum to one".into());
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Weights {
    values: [(usize, f64); 4],
    len: usize,
}

impl Weights {
    fn one(index: usize) -> Self {
        Self {
            values: [(index, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
            len: 1,
        }
    }

    fn iter(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.values[..self.len].iter().copied()
    }
}

struct WeightReader<'a, 'b> {
    binding: &'a RigBinding,
    pose: &'a Skeleton<'b>,
    lengths: Vec<f64>,
    positions: Vec<(Point, Point)>,
    skin: Option<&'a Skin>,
    /// The movement of each bone, then of each slot of the skin.
    movements: Vec<SceneTransform>,
    turns: Vec<[Point; 3]>,
    names: Vec<&'a str>,
}

/// The matrix that turns normals. It differs from the movement only under a scale.
fn normal_matrix(movement: SceneTransform) -> [Point; 3] {
    let rows = movement.0.map(|[x, y, z, _]| [x, y, z]);
    if rows.iter().all(|&row| (dot(row, row) - 1.0).abs() < 1e-9) {
        return rows;
    }
    let [a, b, c] = rows;
    let area = [cross(b, c), cross(c, a), cross(a, b)];
    if dot(a, area[0]) < 0.0 {
        area.map(|row| row.map(|value| -value))
    } else {
        area
    }
}

impl<'a, 'b> WeightReader<'a, 'b> {
    fn new(
        binding: &'a RigBinding,
        pose: &'a Skeleton<'b>,
        assets: &'a MeshPool,
    ) -> Result<Self, String> {
        let lengths: Vec<_> = pose.lengths().collect();
        let positions = pose
            .rest
            .iter()
            .zip(&lengths)
            .map(|(matrix, length)| {
                let head = matrix.position([0.0; 3]);
                (head, sub(matrix.position([0.0, *length, 0.0]), head))
            })
            .collect();
        let mut names: Vec<_> = pose.names().collect();
        let mut movements = pose.skin.clone();
        let skin = saved_skin(binding, assets)?;
        for slot in skin.iter().flat_map(|skin| &skin.slots) {
            let bone = pose
                .indices
                .get(slot.bone.as_str())
                .ok_or("The skin needs a bone that the rig does not have")?;
            names.push(&slot.bone);
            movements.push(pose.posed[*bone].compose(slot.bind));
        }
        Ok(Self {
            binding,
            pose,
            lengths,
            positions,
            skin,
            turns: movements.iter().copied().map(normal_matrix).collect(),
            movements,
            names,
        })
    }

    /// The weights of a welded vertex, which `render` is one mesh vertex of.
    fn get(&self, vertex: usize, render: usize, point: Point) -> Weights {
        if let Some(influences) = self.binding.weights.get(&(vertex as VertexId)) {
            let total = influences
                .iter()
                .map(|influence| influence.weight)
                .sum::<f64>();
            let mut weights = Weights {
                values: [(0, 0.0); 4],
                len: influences.len(),
            };
            for (slot, influence) in weights.values.iter_mut().zip(influences) {
                *slot = (
                    self.pose.indices[influence.bone.as_str()],
                    influence.weight / total,
                );
            }
            return weights;
        }
        if let Some(skin) = self.skin {
            let mut weights = Weights {
                values: [(0, 0.0); 4],
                len: 0,
            };
            let used = skin.vertices[render].iter().filter(|(_, part)| *part > 0.0);
            let total: f64 = used.clone().map(|(_, part)| f64::from(*part)).sum();
            for (slot, part) in used {
                let index = self.pose.skin.len() + usize::from(*slot);
                weights.values[weights.len] = (index, f64::from(*part) / total);
                weights.len += 1;
            }
            return weights;
        }
        if let RigAutomaticWeights::Root { bone } = &self.binding.automatic {
            return Weights::one(self.pose.indices[bone.as_str()]);
        }
        let mut first = (0, f64::INFINITY);
        let mut second = first;
        for (index, ((head, axis), length)) in self.positions.iter().zip(&self.lengths).enumerate()
        {
            let toward = sub(point, *head);
            let position = (dot(toward, *axis) / dot(*axis, *axis)).clamp(0.0, 1.0);
            let difference = sub(toward, axis.map(|coord| coord * position));
            let distance = dot(difference, difference) + length * length * 1e-12;
            if distance < first.1 {
                second = first;
                first = (index, distance);
            } else if distance < second.1 {
                second = (index, distance);
            }
        }
        if !second.1.is_finite() {
            return Weights::one(first.0);
        }
        let total = first.1 + second.1;
        Weights {
            values: [
                (first.0, second.1 / total),
                (second.0, first.1 / total),
                (0, 0.0),
                (0, 0.0),
            ],
            len: 2,
        }
    }

    fn point(&self, point: Point, weights: &Weights) -> Point {
        let mut output = [0.0; 3];
        for (index, weight) in weights.iter() {
            let position = self.movements[index].position(point);
            for i in 0..3 {
                output[i] += weight * position[i];
            }
        }
        output
    }

    fn normal(&self, normal: Point, weights: &Weights) -> Point {
        let mut output = [0.0; 3];
        for (index, weight) in weights.iter() {
            for (value, row) in output.iter_mut().zip(self.turns[index]) {
                *value += weight * dot(row, normal);
            }
        }
        // Opposite turns can cancel each other. Any direction is as good then.
        normalize(output).unwrap_or(normal)
    }

    fn read(&self, weights: &Weights) -> Vec<RigInfluence> {
        weights
            .iter()
            .map(|(index, weight)| RigInfluence {
                bone: self.names[index].into(),
                weight,
            })
            .collect()
    }
}

/// The bones that move the mesh, each with its matrix from the mesh to the bone,
/// and the weights of each mesh vertex. The weights name an entry of the first list.
type FileWeights = (Vec<(usize, SceneTransform)>, Vec<VertexWeights>);

pub(super) fn file_weights(
    binding: &RigBinding,
    pose: &Skeleton<'_>,
    mesh: &Mesh,
    assets: &MeshPool,
) -> Result<FileWeights, String> {
    let reader = WeightReader::new(binding, pose, assets)?;
    let bones = pose.rest.len();
    let saved = reader.skin.iter().flat_map(|skin| &skin.slots);
    let mut slots: Vec<_> = saved
        .map(|slot| (pose.indices[slot.bone.as_str()], slot.bind))
        .collect();
    // Weights that somebody set name a bone, which moves the mesh from the rest pose.
    let mut plain = Vec::with_capacity(bones);
    for (bone, rest) in pose.rest.iter().enumerate() {
        let known = slots
            .iter()
            .position(|(other, bind)| *other == bone && !rest.compose(*bind).moves());
        plain.push(match known {
            Some(slot) => slot,
            None if reader.skin.is_some() && binding.weights.is_empty() => usize::MAX,
            None => {
                slots.push((bone, rest.inverse()?));
                slots.len() - 1
            }
        });
    }
    let weld = weld(mesh);
    let vertices = weld.mapping.iter().enumerate().map(|(render, &id)| {
        let mut vertex: VertexWeights = [(0, 0.0); 4];
        let weights = reader.get(id, render, weld.vertices[id]);
        for (saved, (index, weight)) in vertex.iter_mut().zip(weights.iter()) {
            let slot = index.checked_sub(bones).unwrap_or_else(|| plain[index]);
            *saved = (slot as u16, weight as f32);
        }
        vertex
    });
    Ok((slots, vertices.collect()))
}

pub(super) fn inspect(
    binding: &RigBinding,
    pose: &Skeleton<'_>,
    weld: &Weld,
    ids: &[VertexId],
    assets: &MeshPool,
) -> Result<(SceneBounds, Vec<RigVertexInspection>), String> {
    let weights = WeightReader::new(binding, pose, assets)?;
    let bounded = Bounds::of(
        weld.vertices
            .iter()
            .enumerate()
            .map(|(id, &point)| weights.point(point, &weights.get(id, weld.first[id], point))),
    )?;
    let mut views = Vec::new();
    for &vertex in ids {
        let id = vertex as usize;
        let rest = *weld
            .vertices
            .get(id)
            .ok_or("Unknown Sculpt skin vertex ID")?;
        let influence = weights.get(id, weld.first[id], rest);
        views.push(RigVertexInspection {
            vertex,
            rest,
            posed: weights.point(rest, &influence),
            weights: weights.read(&influence),
        });
    }
    Ok((bounded.into(), views))
}

pub(super) fn deform(
    binding: &RigBinding,
    pose: &Skeleton<'_>,
    mesh: &Mesh,
    assets: &MeshPool,
) -> Result<Mesh, String> {
    let weld = weld(mesh);
    let reader = WeightReader::new(binding, pose, assets)?;
    let mut deformed = mesh.clone();
    // Only a saved skin can give two mesh vertices at one point different weights.
    let welded: Vec<_> = if reader.skin.is_none() {
        let points = weld.vertices.iter().enumerate();
        points
            .map(|(id, &point)| reader.get(id, weld.first[id], point))
            .collect()
    } else {
        Vec::new()
    };
    for (render, &id) in weld.mapping.iter().enumerate() {
        let weights = match welded.get(id) {
            Some(weights) => *weights,
            None => reader.get(id, render, weld.vertices[id]),
        };
        let point = reader.point(weld.vertices[id], &weights);
        if !bounded(point, MAX_COORD) {
            return Err("The rig pose exceeds the Sculpt coordinate limit".into());
        }
        deformed.positions[render] = point;
        deformed.normals[render] = reader.normal(mesh.normals[render], &weights);
    }
    let flat = |triangle: &[u32; 3]| {
        let [a, b, c] = triangle.map(|index| deformed.positions[index as usize]);
        normalize(cross(sub(b, a), sub(c, a))).is_none()
    };
    let collapsed: Vec<_> = deformed.triangles.iter().map(flat).collect();
    // A pose can also bring two vertices together that differed at rest.
    let mut seen = HashSet::with_capacity(deformed.positions.len());
    let mut owners = vec![0; deformed.positions.len()];
    for (triangle, &material) in deformed.triangles.iter().zip(&deformed.material_indices) {
        for &index in triangle {
            owners[index as usize] = material;
        }
    }
    let distinct = (0..deformed.positions.len()).all(|index| {
        let key = vertex_key(
            deformed.positions[index],
            deformed.uvs[index],
            deformed.normals[index],
        );
        seen.insert((key, owners[index]))
    });
    if distinct && !collapsed.contains(&true) {
        return Ok(deformed);
    }
    if !collapsed.contains(&false) {
        return Err("The rig pose collapses the whole mesh to nothing".into());
    }
    Ok(without(&deformed, &collapsed))
}

/// The mesh without some triangles, and without what only they used.
fn without(mesh: &Mesh, dropped: &[bool]) -> Mesh {
    let mut result = Mesh {
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        triangles: Vec::new(),
        material_indices: Vec::new(),
        materials: Vec::new(),
        uv_generated: mesh.uv_generated,
    };
    let mut materials = vec![None; mesh.materials.len()];
    let mut vertices = HashMap::new();
    for ((triangle, &material), _) in mesh
        .triangles
        .iter()
        .zip(&mesh.material_indices)
        .zip(dropped)
        .filter(|(_, dropped)| !**dropped)
    {
        let material = *materials[material as usize].get_or_insert_with(|| {
            result
                .materials
                .push(mesh.materials[material as usize].clone());
            result.materials.len() as u32 - 1
        });
        result.triangles.push(triangle.map(|index| {
            let index = index as usize;
            let [position, normal] = [mesh.positions[index], mesh.normals[index]];
            let uv = mesh.uvs[index];
            *vertices
                .entry((vertex_key(position, uv, normal), material))
                .or_insert_with(|| {
                    result.positions.push(position);
                    result.normals.push(normal);
                    result.uvs.push(uv);
                    result.positions.len() as u32 - 1
                })
        }));
        result.material_indices.push(material);
    }
    result
}
