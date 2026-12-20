use std::collections::{BTreeMap, BTreeSet};

use crate::sculpt::{
    MAX_TRIANGLES, Mesh,
    components::{
        EdgeId, VertexId,
        operations::{Corner, MeshBuilder},
        topology::{Topology, triangle_edges},
    },
    cross, dot, normalize, sub,
};

#[derive(Default)]
struct Edge {
    uses: Vec<(VertexId, usize)>,
    hard: bool,
}

pub(super) fn subdivide(source: &Mesh, levels: u8, smooth: bool) -> Result<Mesh, String> {
    let mut mesh = source.clone();
    for _ in 0..levels {
        mesh = split(&mesh, smooth)?;
    }
    Ok(mesh)
}

fn split(mesh: &Mesh, smooth: bool) -> Result<Mesh, String> {
    if mesh.triangles.len() > MAX_TRIANGLES / 4 {
        return Err("Subdivision would exceed the existing Sculpt triangle budget".into());
    }
    let topology = Topology::new(mesh);
    if topology.nonmanifold_edges != 0 {
        return Err("Subdivision requires a consistently wound manifold mesh".into());
    }
    let mut edges: BTreeMap<EdgeId, Edge> = BTreeMap::new();
    let mut normals = Vec::with_capacity(topology.triangles.len());
    for (face, &vertices) in topology.triangles.iter().enumerate() {
        let [a, b, c] = vertices.map(|id| topology.vertices[id as usize]);
        normals.push(normalize(cross(sub(b, a), sub(c, a))).expect("validated triangle"));
        for ((a, b), opposite) in
            triangle_edges(vertices)
                .into_iter()
                .zip([vertices[2], vertices[0], vertices[1]])
        {
            edges
                .entry(EdgeId::new(a, b))
                .or_default()
                .uses
                .push((opposite, face));
        }
    }
    let mut neighbors = vec![Vec::new(); topology.vertices.len()];
    let mut creases = vec![Vec::new(); topology.vertices.len()];
    for (&edge, data) in &mut edges {
        let [a, b] = edge.0;
        neighbors[a as usize].push(b);
        neighbors[b as usize].push(a);
        data.hard = match data.uses.as_slice() {
            [(_, first), (_, second)] => {
                mesh.material_indices[*first] != mesh.material_indices[*second]
                    || dot(normals[*first], normals[*second]) < std::f64::consts::FRAC_1_SQRT_2
            }
            _ => true,
        };
        if data.hard {
            creases[a as usize].push(b);
            creases[b as usize].push(a);
        }
    }
    let point = |id: VertexId| topology.vertices[id as usize];
    let vertex = |id: VertexId| {
        if !smooth {
            return point(id);
        }
        let p = point(id);
        match creases[id as usize].as_slice() {
            [a, b] => {
                let [a, b] = [point(*a), point(*b)];
                std::array::from_fn(|i| 0.75 * p[i] + 0.125 * (a[i] + b[i]))
            }
            [] => {
                let ring = &neighbors[id as usize];
                let n = ring.len() as f64;
                let weighted = 3.0 / 8.0 + (std::f64::consts::TAU / n).cos() * 0.25;
                let beta = (5.0 / 8.0 - weighted * weighted) / n;
                std::array::from_fn(|i| {
                    (1.0 - beta * n) * p[i] + beta * ring.iter().map(|&v| point(v)[i]).sum::<f64>()
                })
            }
            _ => p,
        }
    };
    let points: Vec<_> = (0..topology.vertices.len())
        .map(|i| vertex(i as VertexId))
        .collect();
    let edge_points: BTreeMap<_, _> = edges
        .iter()
        .map(|(&id, data)| {
            let [a, b] = id.0.map(point);
            let center = match data.uses.as_slice() {
                [(first, _), (second, _)] if smooth && !data.hard => {
                    let [c, d] = [point(*first), point(*second)];
                    std::array::from_fn(|i| 0.375 * (a[i] + b[i]) + 0.125 * (c[i] + d[i]))
                }
                _ => std::array::from_fn(|i| (a[i] + b[i]) * 0.5),
            };
            (id, center)
        })
        .collect();
    let mut builder = MeshBuilder::new(mesh);
    for ((triangle, &material), &vertices) in mesh
        .triangles
        .iter()
        .zip(&mesh.material_indices)
        .zip(&topology.triangles)
    {
        let source = triangle.map(|id| Corner::from_mesh(mesh, id));
        let [a, b, c] = std::array::from_fn(|i| Corner {
            position: points[vertices[i] as usize],
            ..source[i]
        });
        let [ab, bc, ca] = std::array::from_fn(|i| {
            let next = (i + 1) % 3;
            let [a, b] = [source[i], source[next]];
            Corner {
                position: edge_points[&EdgeId::new(vertices[i], vertices[next])],
                uv: std::array::from_fn(|axis| (a.uv[axis] + b.uv[axis]) * 0.5),
                normal: normalize(std::array::from_fn(|axis| a.normal[axis] + b.normal[axis]))
                    .unwrap_or(a.normal),
            }
        });
        for corners in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [bc, ca, ab]] {
            builder.push(corners, material)?;
        }
    }
    let after = Topology::new(&builder.mesh);
    let expected_vertices = topology.vertices.len() + edges.len();
    let unique: BTreeSet<_> = after
        .vertices
        .iter()
        .map(|point| super::super::components::point_key(*point))
        .collect();
    if unique.len() != expected_vertices
        || after.nonmanifold_edges != 0
        || (topology.counts().watertight && !after.counts().watertight)
    {
        return Err("Subdivision would collapse vertices or break mesh connectivity".into());
    }
    Ok(builder.mesh)
}
