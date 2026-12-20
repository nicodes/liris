use std::collections::{BTreeSet, HashMap};

use crate::sculpt::{
    Bounds, MAX_COORD, Mesh, Point, bounded,
    components::{VertexId, point_key},
    cross, dot, normalize,
    scene::SceneBounds,
    sub,
};

use super::{
    MAX_WEIGHT_ROWS, RigAutomaticWeights, RigBinding, RigInfluence, RigVertexInspection,
    pose::Skeleton,
};

pub(super) struct Weld {
    pub vertices: Vec<Point>,
    mapping: Vec<usize>,
}

pub(super) fn weld(mesh: &Mesh) -> Weld {
    let mut ids = HashMap::with_capacity(mesh.positions.len());
    let mut vertices = Vec::new();
    let mapping = mesh
        .positions
        .iter()
        .map(|&point| {
            *ids.entry(point_key(point)).or_insert_with(|| {
                let index = vertices.len();
                vertices.push(point);
                index
            })
        })
        .collect();
    Weld { vertices, mapping }
}

pub(super) fn validate(
    binding: &RigBinding,
    pose: &Skeleton<'_>,
    mesh: &Mesh,
) -> Result<(), String> {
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
    names: Vec<&'a str>,
}

impl<'a, 'b> WeightReader<'a, 'b> {
    fn new(binding: &'a RigBinding, pose: &'a Skeleton<'b>) -> Self {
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
        Self {
            binding,
            pose,
            lengths,
            positions,
            names: pose.names().collect(),
        }
    }

    fn get(&self, vertex: usize, point: Point) -> Weights {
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
            let position = self.pose.skin[index].position(point);
            for i in 0..3 {
                output[i] += weight * position[i];
            }
        }
        output
    }

    fn normal(&self, point: Point, weights: &Weights) -> Result<Point, String> {
        let mut output = [0.0; 3];
        for (index, weight) in weights.iter() {
            let matrix = self.pose.skin[index].0;
            for i in 0..3 {
                let [x, y, z, _] = matrix[i];
                output[i] += weight * dot([x, y, z], point);
            }
        }
        normalize(output).ok_or_else(|| "Skin weights produced a collapsed mesh normal".into())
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

pub(super) fn inspect(
    binding: &RigBinding,
    pose: &Skeleton<'_>,
    weld: &Weld,
    ids: &[VertexId],
) -> Result<(SceneBounds, Vec<RigVertexInspection>), String> {
    let weights = WeightReader::new(binding, pose);
    let bounded = Bounds::of(
        weld.vertices
            .iter()
            .enumerate()
            .map(|(id, &point)| weights.point(point, &weights.get(id, point))),
    )?;
    let mut views = Vec::new();
    for &vertex in ids {
        let id = vertex as usize;
        let rest = *weld
            .vertices
            .get(id)
            .ok_or("Unknown Sculpt skin vertex ID")?;
        let influence = weights.get(id, rest);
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
) -> Result<Mesh, String> {
    let weld = weld(mesh);
    let reader = WeightReader::new(binding, pose);
    let weights: Vec<_> = weld
        .vertices
        .iter()
        .enumerate()
        .map(|(id, &point)| reader.get(id, point))
        .collect();
    let points: Vec<_> = weld
        .vertices
        .iter()
        .zip(&weights)
        .map(|(&point, weights)| reader.point(point, weights))
        .collect();
    if points.iter().any(|&point| !bounded(point, MAX_COORD)) {
        return Err("The rig pose exceeds the Sculpt coordinate limit".into());
    }
    let mut deformed = mesh.clone();
    for (render, &id) in weld.mapping.iter().enumerate() {
        deformed.positions[render] = points[id];
        deformed.normals[render] = reader.normal(mesh.normals[render], &weights[id])?;
    }
    for triangle in &deformed.triangles {
        let [a, b, c] = triangle.map(|index| deformed.positions[index as usize]);
        if normalize(cross(sub(b, a), sub(c, a))).is_none() {
            return Err("The rig pose collapses a triangle at mesh precision".into());
        }
    }
    Ok(deformed)
}
