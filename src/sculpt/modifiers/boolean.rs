use std::collections::{BTreeMap, BTreeSet};

use super::BooleanMode;
use crate::sculpt::{
    Bounds, MAX_COORD, Mesh, Point, bounded,
    components::{
        operations::{Corner, MeshBuilder},
        topology::Topology,
    },
    cross, dot, normalize, sub,
};

const EPS: f64 = 1e-8;
const GRID: f64 = 1e-9;
const MAX_INPUT_TRIANGLES: usize = 4096;
const MAX_POLYGONS: usize = 32_768;
const MAX_DEPTH: usize = 96;
const MAX_WORK: usize = 4_000_000;

pub(super) fn combine(
    a: &Mesh,
    b: &Mesh,
    mode: BooleanMode,
    material: &str,
) -> Result<Mesh, String> {
    if a.triangles.len() + b.triangles.len() > MAX_INPUT_TRIANGLES {
        return Err(
            "The Boolean operands exceed the supported combined 4096-triangle budget".into(),
        );
    }
    let binding = a
        .materials
        .iter()
        .position(|name| name == material)
        .ok_or("Choose an existing target material for the Boolean operand faces")?
        as u32;
    if a.positions
        .iter()
        .chain(&b.positions)
        .any(|&point| !bounded(point, MAX_COORD))
    {
        return Err("Boolean operand transformations exceed Sculpt's coordinate limit".into());
    }
    let bounds = Bounds::of(a.positions.iter().chain(&b.positions).copied())?;
    let center = bounds.center();
    let extent = sub(bounds.max, bounds.min)
        .into_iter()
        .fold(0.0_f64, f64::max);
    let workspace = Workspace { center, extent };
    let mut exact = BTreeMap::new();
    let left = polygons(a, &workspace, None, &mut exact)?;
    let right = polygons(b, &workspace, Some(binding), &mut exact)?;
    let mut work = Work::default();
    let mut left = Node::from(left, &mut work)?;
    let mut right = Node::from(right, &mut work)?;
    match mode {
        BooleanMode::Union => {
            left.clip_to(&right, &mut work)?;
            right.clip_to(&left, &mut work)?;
            right.invert();
            right.clip_to(&left, &mut work)?;
            right.invert();
            left.insert(right.take_all(), 0, &mut work)?;
        }
        BooleanMode::Difference => {
            left.invert();
            left.clip_to(&right, &mut work)?;
            right.clip_to(&left, &mut work)?;
            right.invert();
            right.clip_to(&left, &mut work)?;
            right.invert();
            left.insert(right.take_all(), 0, &mut work)?;
            left.invert();
        }
        BooleanMode::Intersection => {
            left.invert();
            right.clip_to(&left, &mut work)?;
            right.invert();
            left.clip_to(&right, &mut work)?;
            right.clip_to(&left, &mut work)?;
            left.insert(right.take_all(), 0, &mut work)?;
            left.invert();
        }
    }
    let result = left.take_all();
    if result.is_empty() {
        return Err("The Boolean would produce an empty mesh".into());
    }
    let output = stitch(a, result, &workspace, &exact, &mut work)?;
    if !Topology::new(&output).counts().watertight {
        return Err(
            "The Boolean would leave open or nonmanifold edges at the current precision".into(),
        );
    }
    Ok(output)
}

struct Workspace {
    center: Point,
    extent: f64,
}

impl Workspace {
    fn normalize(&self, p: Point) -> Point {
        sub(p, self.center).map(|n| n / self.extent)
    }
    fn restore(&self, p: Point) -> Point {
        std::array::from_fn(|i| p[i] * self.extent + self.center[i])
    }
}

fn polygons(
    mesh: &Mesh,
    workspace: &Workspace,
    material: Option<u32>,
    exact: &mut BTreeMap<Key, Point>,
) -> Result<Vec<Polygon>, String> {
    if !Topology::new(mesh).counts().watertight {
        return Err("Boolean operands must be closed and consistently wound".into());
    }
    let mut output = Vec::with_capacity(mesh.triangles.len());
    let mut signed_volume = 0.0;
    for (&triangle, &original_material) in mesh.triangles.iter().zip(&mesh.material_indices) {
        let corners = triangle.map(|index| {
            let mut c = Corner::from_mesh(mesh, index);
            let normalized = workspace.normalize(c.position);
            exact.entry(key(normalized)).or_insert(c.position);
            c.position = normalized;
            c
        });
        let [a, b, c] = corners.map(|c| c.position);
        signed_volume += dot(a, cross(b, c));
        output.push(
            Polygon::new(corners.into(), material.unwrap_or(original_material))
                .ok_or("Boolean input faces collapse at the combined object scale")?,
        );
    }
    if signed_volume <= EPS * EPS * EPS {
        return Err("Boolean operands need an outward-wound nonzero volume".into());
    }
    Ok(output)
}

#[derive(Default)]
struct Work(usize);
impl Work {
    fn spend(&mut self, cost: usize) -> Result<(), String> {
        self.0 += cost;
        if self.0 > MAX_WORK {
            return Err("The Boolean exceeded the geometry intersection work budget".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Plane {
    normal: Point,
    offset: f64,
}
impl Plane {
    fn invert(&mut self) {
        self.normal = self.normal.map(|n| -n);
        self.offset = -self.offset;
    }
    fn distance(self, p: Point) -> f64 {
        dot(self.normal, p) - self.offset
    }
    fn split(self, poly: Polygon, work: &mut Work) -> Result<Split, String> {
        work.spend(poly.corners.len())?;
        let distances: Vec<f64> = poly
            .corners
            .iter()
            .map(|c| self.distance(c.position))
            .collect();
        let front = distances.iter().any(|d| *d > EPS);
        let back = distances.iter().any(|d| *d < -EPS);
        match (front, back) {
            (false, false) => Ok(Split::Coplanar(
                dot(self.normal, poly.plane.normal) > 0.0,
                poly,
            )),
            (true, false) => Ok(Split::Front(poly)),
            (false, true) => Ok(Split::Back(poly)),
            (true, true) => {
                let mut f = Vec::new();
                let mut b = Vec::new();
                for i in 0..poly.corners.len() {
                    let j = (i + 1) % poly.corners.len();
                    let [from, to] = [poly.corners[i], poly.corners[j]];
                    let [a, d] = [distances[i], distances[j]];
                    if a >= -EPS {
                        f.push(from);
                    }
                    if a <= EPS {
                        b.push(from);
                    }
                    if (a > EPS && d < -EPS) || (a < -EPS && d > EPS) {
                        let cut = lerp(from, to, a / (a - d));
                        f.push(cut);
                        b.push(cut);
                    }
                }
                Ok(Split::Across(
                    Polygon::fragment(f, poly.material, poly.plane),
                    Polygon::fragment(b, poly.material, poly.plane),
                ))
            }
        }
    }
}

fn lerp(a: Corner, b: Corner, t: f64) -> Corner {
    Corner {
        position: std::array::from_fn(|i| a.position[i] + (b.position[i] - a.position[i]) * t),
        uv: std::array::from_fn(|i| a.uv[i] + (b.uv[i] - a.uv[i]) * t),
        normal: normalize(std::array::from_fn(|i| {
            a.normal[i] + (b.normal[i] - a.normal[i]) * t
        }))
        .unwrap_or(a.normal),
    }
}

struct Polygon {
    corners: Vec<Corner>,
    material: u32,
    plane: Plane,
}
impl Polygon {
    fn new(corners: Vec<Corner>, material: u32) -> Option<Self> {
        let [a, b, c] = [
            corners[0].position,
            corners[1].position,
            corners[2].position,
        ];
        let normal = normalize(cross(sub(b, a), sub(c, a)))?;
        Self::fragment(
            corners,
            material,
            Plane {
                normal,
                offset: dot(normal, a),
            },
        )
    }
    fn fragment(corners: Vec<Corner>, material: u32, plane: Plane) -> Option<Self> {
        (corners.len() >= 3).then_some(Self {
            corners,
            material,
            plane,
        })
    }
    fn invert(&mut self) {
        self.corners.reverse();
        for c in &mut self.corners {
            c.normal = c.normal.map(|n| -n);
        }
        self.plane.invert();
    }
}

enum Split {
    Coplanar(bool, Polygon),
    Front(Polygon),
    Back(Polygon),
    Across(Option<Polygon>, Option<Polygon>),
}

#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    polygons: Vec<Polygon>,
    front: Option<Box<Node>>,
    back: Option<Box<Node>>,
}

impl Node {
    fn from(polygons: Vec<Polygon>, work: &mut Work) -> Result<Self, String> {
        let mut node = Self::default();
        node.insert(polygons, 0, work)?;
        Ok(node)
    }
    fn insert(
        &mut self,
        polygons: Vec<Polygon>,
        depth: usize,
        work: &mut Work,
    ) -> Result<(), String> {
        if polygons.is_empty() {
            return Ok(());
        }
        if depth >= MAX_DEPTH || polygons.len() > MAX_POLYGONS {
            return Err(
                "The mesh planes exceed the supported Boolean depth or fragment budget".into(),
            );
        }
        let plane = *self.plane.get_or_insert(polygons[0].plane);
        let mut front = Vec::new();
        let mut back = Vec::new();
        for poly in polygons {
            match plane.split(poly, work)? {
                Split::Coplanar(_, same) => self.polygons.push(same),
                Split::Front(poly) => front.push(poly),
                Split::Back(poly) => back.push(poly),
                Split::Across(a, b) => {
                    front.extend(a);
                    back.extend(b);
                }
            }
        }
        if !front.is_empty() {
            self.front
                .get_or_insert_with(Box::default)
                .insert(front, depth + 1, work)?;
        }
        if !back.is_empty() {
            self.back
                .get_or_insert_with(Box::default)
                .insert(back, depth + 1, work)?;
        }
        Ok(())
    }
    fn invert(&mut self) {
        if let Some(plane) = &mut self.plane {
            plane.invert();
        }
        for poly in &mut self.polygons {
            poly.invert();
        }
        if let Some(child) = &mut self.front {
            child.invert();
        }
        if let Some(child) = &mut self.back {
            child.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }
    fn clip(&self, polygons: Vec<Polygon>, work: &mut Work) -> Result<Vec<Polygon>, String> {
        let Some(plane) = self.plane else {
            return Ok(polygons);
        };
        let mut front = Vec::new();
        let mut back = Vec::new();
        for poly in polygons {
            match plane.split(poly, work)? {
                Split::Front(poly) | Split::Coplanar(true, poly) => front.push(poly),
                Split::Back(poly) | Split::Coplanar(false, poly) => back.push(poly),
                Split::Across(a, b) => {
                    front.extend(a);
                    back.extend(b);
                }
            }
        }
        if let Some(node) = &self.front {
            front = node.clip(front, work)?;
        }
        if let Some(node) = &self.back {
            front.extend(node.clip(back, work)?);
        }
        if front.len() > MAX_POLYGONS {
            return Err("The Boolean exceeds the fragment budget".into());
        }
        Ok(front)
    }
    fn clip_to(&mut self, other: &Self, work: &mut Work) -> Result<(), String> {
        self.polygons = other.clip(std::mem::take(&mut self.polygons), work)?;
        if let Some(node) = &mut self.front {
            node.clip_to(other, work)?;
        }
        if let Some(node) = &mut self.back {
            node.clip_to(other, work)?;
        }
        Ok(())
    }
    fn take_all(self) -> Vec<Polygon> {
        let mut all = Vec::new();
        self.flatten(&mut all);
        all
    }
    fn flatten(self, all: &mut Vec<Polygon>) {
        all.extend(self.polygons);
        if let Some(front) = self.front {
            front.flatten(all);
        }
        if let Some(back) = self.back {
            back.flatten(all);
        }
    }
}

type Key = [i64; 3];
fn key(point: Point) -> Key {
    point.map(|n| (n / GRID).round() as i64)
}
fn snapped(key: Key) -> Point {
    key.map(|n| (n as f64) * GRID)
}

fn stitch(
    source: &Mesh,
    polygons: Vec<Polygon>,
    workspace: &Workspace,
    exact: &BTreeMap<Key, Point>,
    work: &mut Work,
) -> Result<Mesh, String> {
    let keys: BTreeSet<_> = polygons
        .iter()
        .flat_map(|p| p.corners.iter().map(|c| key(c.position)))
        .collect();
    let by_axis: [Vec<Key>; 3] = std::array::from_fn(|axis| {
        let mut list: Vec<_> = keys.iter().copied().collect();
        list.sort_unstable_by_key(|key| key[axis]);
        list
    });
    let restore = |point: Key| {
        exact
            .get(&point)
            .copied()
            .unwrap_or_else(|| workspace.restore(snapped(point)))
    };
    let mut mesh = MeshBuilder::new(source);
    for poly in polygons {
        let mut ring = Vec::new();
        for (&a, &b) in poly
            .corners
            .iter()
            .zip(poly.corners.iter().cycle().skip(1))
            .take(poly.corners.len())
        {
            let endpoints = [key(a.position), key(b.position)];
            if endpoints[0] == endpoints[1] {
                continue;
            }
            let from = snapped(endpoints[0]);
            let edge = sub(snapped(endpoints[1]), from);
            let length = dot(edge, edge);
            let axis = (0..3)
                .max_by(|&a, &b| edge[a].abs().total_cmp(&edge[b].abs()))
                .expect("three axes");
            let [a_slot, b_slot] = endpoints.map(|point| point[axis]);
            let lo = a_slot.min(b_slot);
            let hi = a_slot.max(b_slot);
            let candidates = &by_axis[axis][by_axis[axis].partition_point(|key| key[axis] < lo)
                ..by_axis[axis].partition_point(|key| key[axis] <= hi)];
            work.spend(candidates.len())?;
            let mut midpoints = Vec::new();
            for &point in candidates {
                if endpoints.contains(&point) {
                    continue;
                }
                let offset = sub(snapped(point), from);
                let t = dot(offset, edge) / length;
                if t <= EPS || t >= 1.0 - EPS {
                    continue;
                }
                let error = cross(offset, edge);
                if dot(error, error) <= length * GRID * GRID * 8.0 {
                    midpoints.push((t, point));
                }
            }
            midpoints.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            ring.push(Corner {
                position: restore(endpoints[0]),
                ..a
            });
            ring.extend(midpoints.into_iter().map(|(t, point)| Corner {
                position: restore(point),
                ..lerp(a, b, t)
            }));
        }
        if ring.len() < 3 {
            continue;
        }
        if ring.len() == 3 {
            mesh.push([ring[0], ring[1], ring[2]], poly.material)?;
        } else {
            // A convex fragment can contain collinear split points. A center fan
            // preserves every segmented edge instead of introducing T junctions.
            let n = ring.len() as f64;
            let origin = ring[0].position;
            let center = Corner {
                position: std::array::from_fn(|i| {
                    origin[i] + ring.iter().map(|p| p.position[i] - origin[i]).sum::<f64>() / n
                }),
                uv: std::array::from_fn(|i| ring.iter().map(|p| p.uv[i]).sum::<f64>() / n),
                normal: normalize(std::array::from_fn(|i| {
                    ring.iter().map(|p| p.normal[i]).sum::<f64>()
                }))
                .unwrap_or(poly.plane.normal),
            };
            for (&a, &b) in ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .take(ring.len())
            {
                mesh.push([center, a, b], poly.material)?;
            }
        }
    }
    if mesh.mesh.triangles.is_empty() {
        return Err("The Boolean produced no usable topology".into());
    }
    let used: BTreeSet<_> = mesh.mesh.material_indices.iter().copied().collect();
    let mut names = Vec::new();
    let indices: BTreeMap<_, _> = used
        .into_iter()
        .map(|old| {
            let next = names.len() as u32;
            names.push(source.materials[old as usize].clone());
            (old, next)
        })
        .collect();
    for index in &mut mesh.mesh.material_indices {
        *index = indices[index];
    }
    mesh.mesh.materials = names;
    Ok(mesh.mesh)
}
