use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use super::{
    ComponentDetails, ComponentKind, ComponentSelection, EdgeId, FaceId, VertexId, point_key,
};
use crate::sculpt::{Mesh, Point, cross, dot, normalize, sub};

#[derive(Clone, Copy)]
pub(in crate::sculpt) struct HalfEdge {
    pub triangle: usize,
    pub from: VertexId,
    pub to: VertexId,
}

pub(in crate::sculpt) struct Face {
    pub id: FaceId,
    pub triangles: Vec<usize>,
    pub normal: Point,
    pub material: u32,
}

pub(in crate::sculpt) struct Topology {
    pub vertices: Vec<Point>,
    pub render_to_vertex: Vec<VertexId>,
    pub triangles: Vec<[VertexId; 3]>,
    pub face_of_triangle: Vec<FaceId>,
    pub faces: BTreeMap<FaceId, Face>,
    pub edges: BTreeMap<EdgeId, Vec<HalfEdge>>,
    pub boundary_edges: usize,
    pub nonmanifold_edges: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TopologyCounts {
    pub vertices: usize,
    pub edges: usize,
    pub faces: usize,
    pub triangles: usize,
    pub boundary_edges: usize,
    pub nonmanifold_edges: usize,
    pub watertight: bool,
}

impl Topology {
    pub(in crate::sculpt) fn new(mesh: &Mesh) -> Self {
        let mut positions = HashMap::with_capacity(mesh.positions.len());
        let mut vertices = Vec::new();
        let render_to_vertex: Vec<_> = mesh
            .positions
            .iter()
            .map(|&point| {
                *positions.entry(point_key(point)).or_insert_with(|| {
                    let id = vertices.len() as VertexId;
                    vertices.push(point);
                    id
                })
            })
            .collect();
        let triangles: Vec<_> = mesh
            .triangles
            .iter()
            .map(|indices| indices.map(|index| render_to_vertex[index as usize]))
            .collect();
        let mut edges: BTreeMap<EdgeId, Vec<HalfEdge>> = BTreeMap::new();
        let mut triangle_normals = Vec::with_capacity(triangles.len());
        for (triangle, indices) in triangles.iter().enumerate() {
            let [a, b, c] = indices.map(|index| vertices[index as usize]);
            triangle_normals
                .push(normalize(cross(sub(b, a), sub(c, a))).expect("validated triangle"));
            for (from, to) in triangle_edges(*indices) {
                edges
                    .entry(EdgeId::new(from, to))
                    .or_default()
                    .push(HalfEdge { triangle, from, to });
            }
        }
        let mut groups = DisjointSet::new(triangles.len());
        let mut boundary_edges = 0;
        let mut nonmanifold_edges = 0;
        for uses in edges.values() {
            match uses.as_slice() {
                [_] => boundary_edges += 1,
                [a, b] if a.from == b.to => {
                    let a = a.triangle;
                    let b = b.triangle;
                    let na = triangle_normals[a];
                    let nb = triangle_normals[b];
                    let d = cross(na, nb);
                    if mesh.material_indices[a] == mesh.material_indices[b]
                        && dot(na, nb) > 0.0
                        && dot(d, d) <= 1.0e-20
                    {
                        groups.merge(a, b);
                    }
                }
                _ => nonmanifold_edges += 1,
            }
        }
        let face_of_triangle: Vec<_> = (0..triangles.len())
            .map(|triangle| groups.root(triangle) as FaceId)
            .collect();
        let mut faces = BTreeMap::new();
        for (triangle, &face) in face_of_triangle.iter().enumerate() {
            faces
                .entry(face)
                .or_insert_with(|| Face {
                    id: face,
                    triangles: Vec::new(),
                    normal: triangle_normals[triangle],
                    material: mesh.material_indices[triangle],
                })
                .triangles
                .push(triangle);
        }
        edges.retain(|_, uses| match uses.as_slice() {
            [a, b] if a.from == b.to => {
                face_of_triangle[a.triangle] != face_of_triangle[b.triangle]
            }
            _ => true,
        });
        Self {
            vertices,
            render_to_vertex,
            triangles,
            face_of_triangle,
            faces,
            edges,
            boundary_edges,
            nonmanifold_edges,
        }
    }

    pub(in crate::sculpt) fn counts(&self) -> TopologyCounts {
        TopologyCounts {
            vertices: self.vertices.len(),
            edges: self.edges.len(),
            faces: self.faces.len(),
            triangles: self.triangles.len(),
            boundary_edges: self.boundary_edges,
            nonmanifold_edges: self.nonmanifold_edges,
            watertight: self.boundary_edges == 0 && self.nonmanifold_edges == 0,
        }
    }

    pub(in crate::sculpt) fn face(&self, id: FaceId) -> Result<&Face, String> {
        self.faces
            .get(&id)
            .ok_or_else(|| format!("Unknown face {id} in the selected geometry"))
    }

    pub(in crate::sculpt) fn edge(&self, id: EdgeId) -> Result<&[HalfEdge], String> {
        self.edges
            .get(&id)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("Unknown edge {:?} in the selected geometry", id.0))
    }

    pub(in crate::sculpt) fn vertex(&self, id: VertexId) -> Result<Point, String> {
        self.vertices
            .get(id as usize)
            .copied()
            .ok_or_else(|| format!("Unknown vertex {id} in the selected geometry"))
    }

    pub(in crate::sculpt) fn boundary(&self, face: &Face) -> Result<Vec<VertexId>, String> {
        let mut next = BTreeMap::new();
        let mut predecessors = BTreeSet::new();
        for &triangle in &face.triangles {
            for (from, to) in triangle_edges(self.triangles[triangle]) {
                if self.edges.contains_key(&EdgeId::new(from, to))
                    && (next.insert(from, to).is_some() || !predecessors.insert(to))
                {
                    return Err(
                        "The face has a branched boundary and cannot be edited as one region"
                            .into(),
                    );
                }
            }
        }
        let start = next
            .first_key_value()
            .map(|(start, _)| *start)
            .ok_or("The face has no editable boundary")?;
        let mut cursor = start;
        let mut boundary = Vec::with_capacity(next.len());
        while let Some(vertex) = next.remove(&cursor) {
            boundary.push(cursor);
            cursor = vertex;
        }
        if cursor != start || !next.is_empty() || boundary.len() < 3 {
            return Err("The face has multiple boundaries or an open loop".into());
        }
        Ok(boundary)
    }

    pub(in crate::sculpt) fn select(
        &self,
        mesh: &Mesh,
        selection: &ComponentSelection,
    ) -> Result<Vec<ComponentDetails>, String> {
        match selection {
            ComponentSelection::Vertices { ids } => {
                check_ids(ids)?;
                ids.iter()
                    .map(|&id| {
                        self.vertex(id)
                            .map(|position| ComponentDetails::Vertex { id, position })
                    })
                    .collect()
            }
            ComponentSelection::Edges { ids } => {
                check_ids(ids)?;
                ids.iter()
                    .map(|&id| {
                        let uses = self.edge(id)?;
                        Ok(ComponentDetails::Edge {
                            id,
                            endpoints: id.0.map(|v| self.vertices[v as usize]),
                            faces: uses
                                .iter()
                                .map(|edge| self.face_of_triangle[edge.triangle])
                                .collect(),
                        })
                    })
                    .collect()
            }
            ComponentSelection::Faces { ids } => {
                check_ids(ids)?;
                ids.iter()
                    .map(|&id| {
                        let face = self.face(id)?;
                        Ok(ComponentDetails::Face {
                            id,
                            boundary: self.boundary(face).ok(),
                            normal: face.normal,
                            material: mesh.materials[face.material as usize].clone(),
                            triangles: face.triangles.len(),
                        })
                    })
                    .collect()
            }
        }
    }

    pub(in crate::sculpt) fn page(
        &self,
        mesh: &Mesh,
        kind: ComponentKind,
        start: usize,
        limit: usize,
    ) -> Result<(usize, Vec<ComponentDetails>), String> {
        let (total, selection) = match kind {
            ComponentKind::Vertices => {
                let total = self.vertices.len();
                let end = start.saturating_add(limit).min(total);
                return Ok((
                    total,
                    (start..end)
                        .map(|index| ComponentDetails::Vertex {
                            id: index as u32,
                            position: self.vertices[index],
                        })
                        .collect(),
                ));
            }
            ComponentKind::Edges => (
                self.edges.len(),
                ComponentSelection::Edges {
                    ids: self.edges.keys().copied().skip(start).take(limit).collect(),
                },
            ),
            ComponentKind::Faces => (
                self.faces.len(),
                ComponentSelection::Faces {
                    ids: self.faces.keys().copied().skip(start).take(limit).collect(),
                },
            ),
        };
        let empty = match &selection {
            ComponentSelection::Edges { ids } => ids.is_empty(),
            ComponentSelection::Faces { ids } => ids.is_empty(),
            ComponentSelection::Vertices { .. } => unreachable!(),
        };
        if empty {
            return Ok((total, Vec::new()));
        }
        Ok((total, self.select(mesh, &selection)?))
    }
}

pub(in crate::sculpt) fn triangle_edges([a, b, c]: [VertexId; 3]) -> [(VertexId, VertexId); 3] {
    [(a, b), (b, c), (c, a)]
}

pub(in crate::sculpt) fn check_ids<T: Ord + Copy>(ids: &[T]) -> Result<(), String> {
    if ids.is_empty() || ids.len() > super::MAX_SELECTION {
        return Err(format!("Select 1–{} mesh components", super::MAX_SELECTION));
    }
    if ids.iter().copied().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err("A component can only be selected once".into());
    }
    Ok(())
}

// The lowest triangle index remains the face identifier for a connected planar region.
struct DisjointSet(Vec<usize>);

impl DisjointSet {
    fn new(size: usize) -> Self {
        Self((0..size).collect())
    }

    fn root(&mut self, index: usize) -> usize {
        let mut current = index;
        while self.0[current] != current {
            let parent = self.0[current];
            self.0[current] = self.0[parent];
            current = parent;
        }
        current
    }

    fn merge(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        self.0[a.max(b)] = a.min(b);
    }
}
