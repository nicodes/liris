use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{
    EdgeId, FaceId, VertexId, point_key,
    topology::{Face, Topology, check_ids},
};
use crate::sculpt::{
    MAX_COORD, MAX_TRIANGLES, MAX_UV, MAX_VERTICES, Mesh, Point, Uv, bounded, clean_zero, cross,
    dot, normalize, sub, vertex_key,
};

pub(in crate::sculpt) struct GeometryEdit {
    pub mesh: Mesh,
    pub created: Vec<Point>,
    pub moved: Vec<(VertexId, Point)>,
}

#[derive(Clone, Copy)]
pub(in crate::sculpt) struct Corner {
    pub(in crate::sculpt) position: Point,
    pub(in crate::sculpt) uv: Uv,
    pub(in crate::sculpt) normal: Point,
}

impl Corner {
    pub(in crate::sculpt) fn from_mesh(mesh: &Mesh, index: u32) -> Self {
        let index = index as usize;
        Self {
            position: mesh.positions[index],
            uv: mesh.uvs[index],
            normal: mesh.normals[index],
        }
    }
}

pub(in crate::sculpt) struct MeshBuilder {
    pub(in crate::sculpt) mesh: Mesh,
    indices: HashMap<([u64; 8], u32), u32>,
    limits: [usize; 2],
}

impl MeshBuilder {
    pub(in crate::sculpt) fn new(source: &Mesh) -> Self {
        Self {
            mesh: Mesh {
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                triangles: Vec::new(),
                material_indices: Vec::new(),
                materials: source.materials.clone(),
                uv_generated: source.uv_generated,
            },
            indices: HashMap::with_capacity(source.positions.len()),
            limits: if source.positions.len() > MAX_VERTICES
                || source.triangles.len() > MAX_TRIANGLES
            {
                [
                    crate::sculpt::density::DENSE_MAX_VERTICES,
                    crate::sculpt::density::DENSE_MAX_TRIANGLES,
                ]
            } else {
                [MAX_VERTICES, MAX_TRIANGLES]
            },
        }
    }

    pub(in crate::sculpt) fn push(
        &mut self,
        corners: [Corner; 3],
        material: u32,
    ) -> Result<(), String> {
        if self.mesh.triangles.len() >= self.limits[1] {
            return Err("The component edit exceeds the Sculpt triangle limit".into());
        }
        let [a, b, c] = corners.map(|corner| corner.position);
        if normalize(cross(sub(b, a), sub(c, a))).is_none() {
            return Err("The component edit collapses a triangle".into());
        }
        let mut triangle = [0; 3];
        for (index, corner) in corners.into_iter().enumerate() {
            if !bounded(corner.position, MAX_COORD) || !bounded(corner.uv, MAX_UV) {
                return Err("The component edit exceeds the coordinate or UV limit".into());
            }
            let key = vertex_key(corner.position, corner.uv, corner.normal);
            let vertex = self.indices.entry((key, material)).or_insert_with(|| {
                let index = self.mesh.positions.len() as u32;
                self.mesh.positions.push(corner.position);
                self.mesh.normals.push(corner.normal);
                self.mesh.uvs.push(corner.uv);
                index
            });
            if self.mesh.positions.len() > self.limits[0] {
                return Err("The component edit exceeds the Sculpt vertex limit".into());
            }
            triangle[index] = *vertex;
        }
        self.mesh.triangles.push(triangle);
        self.mesh.material_indices.push(material);
        Ok(())
    }

    fn polygon(&mut self, points: &[Corner], material: u32) -> Result<(), String> {
        for edge in points[1..].windows(2) {
            self.push([points[0], edge[0], edge[1]], material)?;
        }
        Ok(())
    }

    fn flat_quad(&mut self, points: [Point; 4], material: u32) -> Result<(), String> {
        let normal = normalize(cross(sub(points[1], points[0]), sub(points[2], points[0])))
            .ok_or("The new face has no area at the current coordinate precision")?;
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let polygon: [Corner; 4] = std::array::from_fn(|i| Corner {
            position: points[i],
            uv: uv[i],
            normal,
        });
        self.polygon(&polygon, material)
    }

    fn copy_triangle(&mut self, mesh: &Mesh, triangle: usize) -> Result<(), String> {
        self.push(
            mesh.triangles[triangle].map(|index| Corner::from_mesh(mesh, index)),
            mesh.material_indices[triangle],
        )
    }
}

fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| clean_zero(a[i] + b[i]))
}

fn scale(point: Point, scale: f64) -> Point {
    point.map(|n| n * scale)
}

pub(in crate::sculpt) fn move_vertices(
    mesh: &Mesh,
    topology: &Topology,
    ids: &[VertexId],
    offset: Point,
) -> Result<GeometryEdit, String> {
    check_ids(ids)?;
    if !bounded(offset, MAX_COORD) || offset == [0.0; 3] {
        return Err("Vertex movement needs a finite, nonzero object-space offset".into());
    }
    let mut moved = Vec::with_capacity(ids.len());
    for &id in ids {
        let original = topology.vertex(id)?;
        let point = add(original, offset);
        if point == original || !bounded(point, MAX_COORD) {
            return Err("Vertex movement exceeds the coordinate range or precision".into());
        }
        moved.push((id, point));
    }
    let selected: BTreeMap<_, _> = moved.iter().copied().collect();
    let positions: Vec<_> = topology
        .render_to_vertex
        .iter()
        .enumerate()
        .map(|(slot, id)| selected.get(id).copied().unwrap_or(mesh.positions[slot]))
        .collect();

    // Accumulate normals across render vertices split only by UV or material.
    let groups: Vec<_> = topology
        .render_to_vertex
        .iter()
        .copied()
        .zip(mesh.normals.iter().copied().map(point_key))
        .collect();
    let mut affected = BTreeSet::new();
    let mut area_normals = Vec::with_capacity(mesh.triangles.len());
    for triangle in &mesh.triangles {
        let [a, b, c] = triangle.map(|index| positions[index as usize]);
        let normal = cross(sub(b, a), sub(c, a));
        let unit = normalize(normal).ok_or("Vertex movement collapses a triangle")?;
        if triangle
            .iter()
            .any(|index| selected.contains_key(&topology.render_to_vertex[*index as usize]))
        {
            let [a, b, c] = triangle.map(|index| mesh.positions[index as usize]);
            if dot(unit, cross(sub(b, a), sub(c, a))) <= 0.0 {
                return Err("Vertex movement would invert a triangle".into());
            }
            affected.extend(triangle.iter().map(|index| groups[*index as usize]));
        }
        area_normals.push(normal);
    }
    let mut sums = BTreeMap::new();
    for (triangle, normal) in mesh.triangles.iter().zip(area_normals) {
        for index in triangle {
            let group = groups[*index as usize];
            if affected.contains(&group) {
                let total = sums.entry(group).or_insert([0.0; 3]);
                *total = add(*total, normal);
            }
        }
    }
    let mut builder = MeshBuilder::new(mesh);
    for (triangle, &material) in mesh.triangles.iter().zip(&mesh.material_indices) {
        let mut corners = triangle.map(|index| Corner::from_mesh(mesh, index));
        for (corner, index) in corners
            .iter_mut()
            .zip(triangle.iter().map(|index| *index as usize))
        {
            corner.position = positions[index];
            if let Some(&sum) = sums.get(&groups[index]) {
                corner.normal = normalize(sum).unwrap_or(corner.normal);
            }
        }
        builder.push(corners, material)?;
    }
    Ok(GeometryEdit {
        mesh: builder.mesh,
        created: Vec::new(),
        moved,
    })
}

pub(in crate::sculpt) fn extrude_face(
    mesh: &Mesh,
    topology: &Topology,
    face_id: FaceId,
    distance: f64,
) -> Result<GeometryEdit, String> {
    check_distance(distance)?;
    let face = topology.face(face_id)?;
    let boundary = topology.boundary(face)?;
    let offset = scale(face.normal, distance);
    let vertices: BTreeSet<_> = face
        .triangles
        .iter()
        .flat_map(|&i| topology.triangles[i])
        .collect();
    let shifted: BTreeMap<_, _> = vertices
        .iter()
        .map(|&id| {
            let point = topology.vertices[id as usize];
            let shifted = add(point, offset);
            if shifted == point || !bounded(shifted, MAX_COORD) {
                return Err("The extrusion exceeds the coordinate range or precision".into());
            }
            Ok((id, shifted))
        })
        .collect::<Result<_, String>>()?;
    let mut builder = MeshBuilder::new(mesh);
    for (index, triangle) in mesh.triangles.iter().enumerate() {
        if topology.face_of_triangle[index] == face_id {
            let mut cap = triangle.map(|index| Corner::from_mesh(mesh, index));
            for (corner, vertex) in cap.iter_mut().zip(topology.triangles[index]) {
                corner.position = shifted[&vertex];
            }
            builder.push(cap, face.material)?;
        } else {
            builder.copy_triangle(mesh, index)?;
        }
    }
    for (&a, &b) in boundary
        .iter()
        .zip(boundary.iter().cycle().skip(1))
        .take(boundary.len())
    {
        builder.flat_quad(
            [
                topology.vertices[a as usize],
                topology.vertices[b as usize],
                shifted[&b],
                shifted[&a],
            ],
            face.material,
        )?;
    }
    Ok(GeometryEdit {
        mesh: builder.mesh,
        created: shifted.into_values().collect(),
        moved: Vec::new(),
    })
}

pub(in crate::sculpt) fn bevel_edge(
    mesh: &Mesh,
    topology: &Topology,
    id: EdgeId,
    width: f64,
) -> Result<GeometryEdit, String> {
    check_distance(width)?;
    let [left, right] = topology.edge(id)? else {
        return Err("The bevel requires an interior edge shared by two faces".into());
    };
    let [a, b] = [left.from, left.to];
    let left_face = topology.face(topology.face_of_triangle[left.triangle])?;
    let right_face = topology.face(topology.face_of_triangle[right.triangle])?;
    if left_face.id == right_face.id {
        return Err("The bevel requires two distinct faces".into());
    }
    let boundaries = [
        topology.boundary(left_face)?,
        topology.boundary(right_face)?,
    ];
    let left_arms = arms(&boundaries[0], a, b)?;
    let right_arms = arms(&boundaries[1], a, b)?;
    let [pa, pb] = [topology.vertex(a)?, topology.vertex(b)?];
    let axis = normalize(sub(pb, pa)).ok_or("The bevel edge has no length")?;
    let [left_a, left_b] = hits(topology, [a, b], left_arms, axis, right_face.normal, width)?;
    let [right_a, right_b] = hits(topology, [a, b], right_arms, axis, left_face.normal, width)?;

    // Each endpoint is clipped in its third face, keeping the bevel closed.
    let mut replacements: BTreeMap<FaceId, BTreeMap<EdgeId, Hit>> = BTreeMap::new();
    for (face, arms) in [
        (left_face.id, [left_a, left_b]),
        (right_face.id, [right_a, right_b]),
    ] {
        replacements
            .entry(face)
            .or_default()
            .extend(arms.map(|hit| (EdgeId::new(hit.from, hit.to), hit)));
    }
    for (vertex, left_hit, right_hit) in [(a, left_a, right_a), (b, left_b, right_b)] {
        let mut incident = BTreeSet::new();
        for (index, triangle) in topology.triangles.iter().enumerate() {
            if triangle.contains(&vertex) {
                incident.insert(topology.face_of_triangle[index]);
            }
        }
        if incident.len() != 3 {
            return Err("Bevel endpoints must each meet exactly three planar face regions".into());
        }
        incident.remove(&left_face.id);
        incident.remove(&right_face.id);
        let end = *incident.first().expect("third face");
        replacements
            .entry(end)
            .or_default()
            .extend([left_hit, right_hit].map(|hit| (EdgeId::new(hit.from, hit.to), hit)));
    }
    let mut removed = BTreeSet::new();
    let mut builder = MeshBuilder::new(mesh);
    for (id, hits) in replacements {
        let face = topology.face(id)?;
        let polygon = clipped_face(mesh, topology, face, [a, b], &hits)?;
        removed.extend(face.triangles.iter().copied());
        builder.polygon(&polygon, face.material)?;
    }
    for index in 0..mesh.triangles.len() {
        if !removed.contains(&index) {
            builder.copy_triangle(mesh, index)?;
        }
    }
    // Follow the edge in reverse winding to the remaining left face.
    let new = [
        left_b.position,
        left_a.position,
        right_a.position,
        right_b.position,
    ];
    builder.flat_quad(new, left_face.material)?;
    Ok(GeometryEdit {
        mesh: builder.mesh,
        created: new.to_vec(),
        moved: Vec::new(),
    })
}

fn check_distance(distance: f64) -> Result<(), String> {
    if !distance.is_finite() || distance <= 0.0 || distance > MAX_COORD {
        return Err("Use a positive, finite distance in Sculpt object units".into());
    }
    Ok(())
}

fn arms(boundary: &[VertexId], a: VertexId, b: VertexId) -> Result<[VertexId; 2], String> {
    let other = |vertex, adjacent| {
        let index = boundary
            .iter()
            .position(|&id| id == vertex)
            .ok_or("The edge is outside an adjacent face")?;
        let pair = [
            boundary[(index + boundary.len() - 1) % boundary.len()],
            boundary[(index + 1) % boundary.len()],
        ];
        match pair {
            [first, last] if first == adjacent => Ok(last),
            [first, last] if last == adjacent => Ok(first),
            _ => Err("The edge is not a complete side of the planar face"),
        }
    };
    Ok([other(a, b)?, other(b, a)?])
}

#[derive(Clone, Copy)]
struct Hit {
    from: VertexId,
    to: VertexId,
    position: Point,
    t: f64,
}

fn hits(
    topology: &Topology,
    vertices: [VertexId; 2],
    neighbors: [VertexId; 2],
    axis: Point,
    other_normal: Point,
    width: f64,
) -> Result<[Hit; 2], String> {
    let hit = |from, to| -> Result<Hit, String> {
        let origin = topology.vertex(from)?;
        let ray = sub(topology.vertex(to)?, origin);
        let in_plane = sub(ray, scale(axis, dot(ray, axis)));
        let unit = normalize(in_plane).ok_or("The bevel needs a noncollinear neighboring edge")?;
        if dot(unit, other_normal) >= -1e-10 {
            return Err("The bevel requires a convex edge".into());
        }
        let t = width / dot(in_plane, in_plane).sqrt();
        if !(0.0..0.5).contains(&t) || t == 0.0 {
            return Err(
                "The bevel width must reach less than halfway along each adjacent side".into(),
            );
        }
        let position = add(origin, scale(ray, t));
        if position == origin {
            return Err("The bevel width falls below the local coordinate precision".into());
        }
        Ok(Hit {
            from,
            to,
            position,
            t,
        })
    };
    Ok([
        hit(vertices[0], neighbors[0])?,
        hit(vertices[1], neighbors[1])?,
    ])
}

fn clipped_face(
    mesh: &Mesh,
    topology: &Topology,
    face: &Face,
    trim: [VertexId; 2],
    hits: &BTreeMap<EdgeId, Hit>,
) -> Result<Vec<Corner>, String> {
    let boundary = topology.boundary(face)?;
    let mut corners = BTreeMap::new();
    for &triangle in &face.triangles {
        for (id, index) in topology.triangles[triangle]
            .into_iter()
            .zip(mesh.triangles[triangle])
        {
            let corner = Corner::from_mesh(mesh, index);
            if let Some(existing) = corners.insert(id, corner)
                && (point_key(corner.normal), corner.uv)
                    != (point_key(existing.normal), existing.uv)
            {
                return Err(
                    "The bevel crosses a discontinuous normal or UV seam within a planar face"
                        .into(),
                );
            }
        }
    }
    let mut polygon = Vec::with_capacity(boundary.len() + 2);
    for (&a, &b) in boundary
        .iter()
        .zip(boundary.iter().cycle().skip(1))
        .take(boundary.len())
    {
        if !trim.contains(&a) {
            polygon.push(corners[&a]);
        }
        if let Some(hit) = hits.get(&EdgeId::new(a, b)) {
            let from = corners[&hit.from];
            let to = corners[&hit.to];
            polygon.push(Corner {
                position: hit.position,
                uv: std::array::from_fn(|i| from.uv[i] + (to.uv[i] - from.uv[i]) * hit.t),
                normal: normalize(add(
                    scale(from.normal, 1.0 - hit.t),
                    scale(to.normal, hit.t),
                ))
                .unwrap_or(face.normal),
            });
        }
    }
    if polygon.len() < 3 {
        return Err("The bevel would remove an adjacent face".into());
    }
    // Fan triangulation is valid only when the clipped neighboring polygons remain convex.
    for i in 0..polygon.len() {
        let prev = polygon[(i + polygon.len() - 1) % polygon.len()].position;
        let curr = polygon[i].position;
        let next = polygon[(i + 1) % polygon.len()].position;
        if dot(cross(sub(curr, prev), sub(next, curr)), face.normal) <= 0.0 {
            return Err("Beveling this edge requires convex neighboring face boundaries".into());
        }
    }
    Ok(polygon)
}
