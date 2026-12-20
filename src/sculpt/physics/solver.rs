use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{Body, BodyShape, Cloth, Collider, PhysicsCache, SculptPhysics, WORLD_LIMIT};
use crate::{
    Document,
    sculpt::{Bounds, Point, bounded, cross, dot, normalize, scene::SceneTransform, sub},
};

const CLOTH_MARGIN: f64 = 0.005;
const CONSTRAINT_PASSES: usize = 4;

#[derive(Serialize)]
pub(in crate::sculpt) struct Target<'a> {
    pub(in crate::sculpt) asset: &'a str,
    pub(in crate::sculpt) ancestors: Vec<&'a str>,
    pub(in crate::sculpt) world: SceneTransform,
    pub(in crate::sculpt) mesh_to_world: SceneTransform,
    pub(in crate::sculpt) modifiers: &'a [crate::sculpt::modifiers::Modifier],
}

fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}

fn times(a: Point, k: f64) -> Point {
    a.map(|n| n * k)
}

fn length(a: Point) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}

fn checked(p: Point) -> Result<Point, String> {
    if bounded(p, WORLD_LIMIT) {
        Ok(p)
    } else {
        Err("Sculpt physics exceeded the finite world coordinate budget".into())
    }
}

#[derive(Clone, Copy)]
enum Shape {
    Box(Point),
    Sphere(f64),
}

impl Shape {
    fn support(self, n: Point) -> f64 {
        match self {
            Self::Box(half) => dot(half, n.map(f64::abs)),
            Self::Sphere(radius) => radius,
        }
    }
}

#[derive(Clone, Copy)]
enum Obstacle {
    Plane { normal: Point, offset: f64 },
    Solid { center: Point, shape: Shape },
}

#[derive(Clone, Copy)]
struct Contact {
    normal: Point,
    depth: f64,
}

fn box_contact(delta: Point, half: Point) -> Option<Contact> {
    let overlaps = std::array::from_fn::<_, 3, _>(|i| half[i] - delta[i].abs());
    if overlaps.iter().any(|&depth| depth <= 0.0) {
        return None;
    }
    let axis = (0..3).min_by(|&a, &b| overlaps[a].total_cmp(&overlaps[b]))?;
    let mut normal = [0.0; 3];
    normal[axis] = if delta[axis] < 0.0 { -1.0 } else { 1.0 };
    Some(Contact {
        normal,
        depth: overlaps[axis],
    })
}

fn solids(delta: Point, a: Shape, b: Shape) -> Option<Contact> {
    match (a, b) {
        (Shape::Sphere(a), Shape::Sphere(b)) => {
            let distance = length(delta);
            let depth = a + b - distance;
            (depth > 0.0).then(|| Contact {
                normal: normalize(delta).unwrap_or([1.0, 0.0, 0.0]),
                depth,
            })
        }
        (Shape::Sphere(radius), Shape::Box(half)) => {
            let nearest = std::array::from_fn(|i| delta[i].clamp(-half[i], half[i]));
            let separation = sub(delta, nearest);
            let distance = length(separation);
            if distance > 0.0 {
                let depth = radius - distance;
                (depth > 0.0).then(|| Contact {
                    normal: times(separation, distance.recip()),
                    depth,
                })
            } else {
                box_contact(delta, half.map(|n| n + radius))
            }
        }
        (Shape::Box(_), Shape::Sphere(_)) => solids(times(delta, -1.0), b, a).map(|mut contact| {
            contact.normal = times(contact.normal, -1.0);
            contact
        }),
        (Shape::Box(a), Shape::Box(b)) => box_contact(delta, add(a, b)),
    }
}

impl Obstacle {
    fn contact(self, center: Point, shape: Shape) -> Option<Contact> {
        match self {
            Self::Plane { normal, offset } => {
                let depth = offset + shape.support(normal) - dot(normal, center);
                (depth > 0.0).then_some(Contact { normal, depth })
            }
            Self::Solid {
                center: other,
                shape: solid,
            } => solids(sub(center, other), shape, solid),
        }
    }
}

struct Rigid {
    id: String,
    rest: Point,
    center: Point,
    velocity: Point,
    shape: Shape,
    inverse_mass: f64,
    restitution: f64,
    friction: f64,
}

impl Rigid {
    fn new(id: &str, body: &Body, bounds: Bounds) -> Result<Self, String> {
        let center = checked(bounds.center())?;
        let half = sub(bounds.max, center);
        if !bounded(half, WORLD_LIMIT) || length(half) < 1e-6 {
            return Err(format!(
                "Sculpt body {id:?} requires nonzero bounded world dimensions"
            ));
        }
        let shape = match body.shape {
            BodyShape::Box => Shape::Box(half.map(|n| n.max(CLOTH_MARGIN))),
            BodyShape::Sphere => Shape::Sphere(half.into_iter().fold(0.0, f64::max)),
        };
        Ok(Self {
            id: id.to_owned(),
            rest: center,
            center,
            velocity: body.initial_velocity,
            shape,
            inverse_mass: body.mass.recip(),
            restitution: body.restitution,
            friction: body.friction,
        })
    }

    fn integrate(&mut self, gravity: Point, dt: f64, obstacles: &[Obstacle]) -> Result<(), String> {
        self.velocity = add(self.velocity, times(gravity, dt));
        self.center = add(self.center, times(self.velocity, dt));
        for obstacle in obstacles {
            if let Some(contact) = obstacle.contact(self.center, self.shape) {
                self.center = add(self.center, times(contact.normal, contact.depth));
                let speed = dot(self.velocity, contact.normal);
                if speed < 0.0 {
                    let bounce = if speed.abs() < 0.2 {
                        0.0
                    } else {
                        self.restitution
                    };
                    let tangent = sub(self.velocity, times(contact.normal, speed));
                    self.velocity = add(
                        times(contact.normal, -bounce * speed),
                        times(tangent, 1.0 - self.friction),
                    );
                }
            }
        }
        checked(self.center)?;
        Ok(())
    }

    fn impulse(a: &mut Self, b: &mut Self) {
        let Some(contact) = solids(sub(a.center, b.center), a.shape, b.shape) else {
            return;
        };
        let denominator = a.inverse_mass + b.inverse_mass;
        a.center = add(
            a.center,
            times(contact.normal, contact.depth * a.inverse_mass / denominator),
        );
        b.center = add(
            b.center,
            times(
                contact.normal,
                -contact.depth * b.inverse_mass / denominator,
            ),
        );
        let relative = sub(a.velocity, b.velocity);
        let toward = dot(relative, contact.normal);
        if toward < 0.0 {
            let bounce = a.restitution.min(b.restitution);
            let normal_impulse = -(1.0 + bounce) * toward / denominator;
            let tangent = sub(relative, times(contact.normal, toward));
            let friction = (a.friction * b.friction).sqrt();
            let tangent_impulse = normalize(tangent).map_or([0.0; 3], |n| {
                times(
                    n,
                    -(length(tangent) / denominator).min(friction * normal_impulse),
                )
            });
            let impulse = add(times(contact.normal, normal_impulse), tangent_impulse);
            a.velocity = add(a.velocity, times(impulse, a.inverse_mass));
            b.velocity = add(b.velocity, times(impulse, -b.inverse_mass));
        }
    }
}

struct Fabric {
    id: String,
    positions: Vec<Point>,
    velocities: Vec<Point>,
    previous: Vec<Point>,
    pins: BTreeSet<usize>,
    springs: Vec<(usize, usize, f64, f64)>,
    nodes: Vec<usize>,
    triangles: Vec<[u32; 3]>,
    source: Vec<Point>,
    to_mesh: SceneTransform,
    stiffness: f64,
    damping: f64,
}

impl Fabric {
    fn new(document: &Document, id: &str, cloth: &Cloth) -> Result<Self, String> {
        let mesh = document.sculpt_object_mesh(id)?;
        let transform = document.sculpt_physics_target(id)?.mesh_to_world;
        let mut nodes = Vec::with_capacity(mesh.positions.len());
        let mut positions = Vec::new();
        let mut welded = BTreeMap::new();
        for &point in mesh.positions {
            let key = point.map(|n| if n == 0.0 { 0 } else { n.to_bits() });
            let node = if let Some(&node) = welded.get(&key) {
                node
            } else {
                let node = positions.len();
                positions.push(checked(transform.position(point))?);
                welded.insert(key, node);
                node
            };
            nodes.push(node);
        }
        let pins = cloth
            .pin_vertices
            .iter()
            .map(|&index| nodes[index as usize])
            .collect();
        let mut edges = BTreeMap::<(usize, usize), Vec<usize>>::new();
        for triangle in mesh.triangles {
            let [a, b, c] = triangle.map(|i| nodes[i as usize]);
            for (a, b, opposite) in [(a, b, c), (b, c, a), (c, a, b)] {
                let faces = edges.entry((a.min(b), a.max(b))).or_default();
                faces.push(opposite);
                if faces.len() > 2 {
                    return Err(format!("Sculpt cloth {id:?} requires a manifold surface"));
                }
            }
        }
        let bends: Vec<_> = edges
            .values()
            .filter_map(|adjacent| match adjacent.as_slice() {
                [a, b] if a != b => Some(((*a).min(*b), (*a).max(*b))),
                _ => None,
            })
            .collect();
        let mut springs = Vec::with_capacity(edges.len() + bends.len());
        for ((a, b), strength) in edges
            .keys()
            .copied()
            .map(|edge| (edge, 1.0))
            .chain(bends.into_iter().map(|edge| (edge, 0.35)))
        {
            let rest = length(sub(positions[a], positions[b]));
            if rest >= 1e-8 {
                springs.push((a, b, rest, strength));
            }
        }
        let velocities = vec![[0.0; 3]; positions.len()];
        Ok(Self {
            id: id.to_owned(),
            previous: positions.clone(),
            positions,
            velocities,
            pins,
            springs,
            nodes,
            triangles: mesh.triangles.to_vec(),
            source: mesh.positions.to_vec(),
            to_mesh: transform.inverse()?,
            stiffness: cloth.stiffness,
            damping: cloth.damping,
        })
    }

    fn integrate(
        &mut self,
        gravity: Point,
        dt: f64,
        obstacles: &[Obstacle],
        bodies: &[Rigid],
    ) -> Result<(), String> {
        self.previous.clone_from(&self.positions);
        for i in 0..self.positions.len() {
            if !self.pins.contains(&i) {
                self.velocities[i] = add(self.velocities[i], times(gravity, dt));
                self.positions[i] = add(self.positions[i], times(self.velocities[i], dt));
            }
        }
        for _ in 0..CONSTRAINT_PASSES {
            for &(a, b, rest, strength) in &self.springs {
                let delta = sub(self.positions[b], self.positions[a]);
                let current = length(delta);
                if current <= 1e-8 {
                    continue;
                }
                let w0 = if self.pins.contains(&a) { 0.0 } else { 1.0 };
                let w1 = if self.pins.contains(&b) { 0.0 } else { 1.0 };
                if w0 + w1 == 0.0 {
                    continue;
                }
                let correction = times(
                    delta,
                    self.stiffness * strength * (current - rest) / (current * (w0 + w1)),
                );
                self.positions[a] = add(self.positions[a], times(correction, w0));
                self.positions[b] = add(self.positions[b], times(correction, -w1));
            }
            for (i, position) in self.positions.iter_mut().enumerate() {
                if self.pins.contains(&i) {
                    continue;
                }
                for obstacle in
                    obstacles
                        .iter()
                        .copied()
                        .chain(bodies.iter().map(|body| Obstacle::Solid {
                            center: body.center,
                            shape: body.shape,
                        }))
                {
                    if let Some(contact) = obstacle.contact(*position, Shape::Sphere(CLOTH_MARGIN))
                    {
                        *position = add(*position, times(contact.normal, contact.depth));
                    }
                }
            }
        }
        for i in 0..self.positions.len() {
            checked(self.positions[i])?;
            self.velocities[i] = times(
                sub(self.positions[i], self.previous[i]),
                (1.0 - self.damping) / dt,
            );
        }
        Ok(())
    }

    fn local_deltas(&self) -> Result<Vec<[f32; 3]>, String> {
        let deltas = self
            .nodes
            .iter()
            .zip(&self.source)
            .map(|(&index, &source)| {
                if self.pins.contains(&index) {
                    return [0.0; 3];
                }
                sub(self.to_mesh.position(self.positions[index]), source).map(|n| n as f32)
            })
            .collect::<Vec<_>>();
        for triangle in &self.triangles {
            let [a, b, c] = triangle.map(|i| {
                let i = i as usize;
                add(self.source[i], deltas[i].map(f64::from))
            });
            if normalize(cross(sub(b, a), sub(c, a))).is_none() {
                return Err(format!(
                    "Sculpt cloth {:?} collapsed a triangle; increase steps or stiffness",
                    self.id
                ));
            }
        }
        Ok(deltas)
    }
}

pub(super) fn bake(
    document: &Document,
    settings: &SculptPhysics,
    fingerprint: String,
    progress: &mut impl FnMut(u32, u32),
    cancelled: &mut impl FnMut() -> bool,
) -> Result<PhysicsCache, String> {
    if cancelled() {
        return Err("Sculpt physics bake cancelled".into());
    }
    let clock = document
        .timeline_clock()
        .ok_or("Sculpt physics requires a timeline")?;
    let dt =
        f64::from(clock.denominator) / f64::from(clock.numerator) / f64::from(settings.substeps);
    let (mut bodies, obstacles) = document.with_sculpt_evaluation(|evaluated| {
        let view = evaluated.inspect_sculpt_scene()?;
        let bounds = |id: &str| {
            let bounds = view
                .objects
                .iter()
                .find(|object| object.id == id)
                .ok_or_else(|| format!("unknown Sculpt physics object {id:?}"))?
                .bounds;
            Ok::<_, String>(Bounds {
                min: bounds.min,
                max: bounds.max,
            })
        };
        let rigid = settings
            .bodies
            .iter()
            .map(|(id, body)| Rigid::new(id, body, bounds(id)?))
            .collect::<Result<Vec<_>, _>>()?;
        let obstacles = settings
            .colliders
            .iter()
            .map(|collider| match collider {
                Collider::Plane { normal, offset, .. } => Ok(Obstacle::Plane {
                    normal: normalize(*normal).ok_or("invalid plane normal")?,
                    offset: *offset,
                }),
                Collider::Box { object, .. } => {
                    let bounds = bounds(object)?;
                    let center = checked(bounds.center())?;
                    let half = sub(bounds.max, center).map(|n| n.max(CLOTH_MARGIN));
                    Ok(Obstacle::Solid {
                        center,
                        shape: Shape::Box(half),
                    })
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok((rigid, obstacles))
    })?;
    let mut cloths = settings
        .cloths
        .iter()
        .map(|(id, cloth)| Fabric::new(document, id, cloth))
        .collect::<Result<Vec<_>, _>>()?;
    let mut cache = PhysicsCache {
        fingerprint,
        frames: settings.end_frame,
        bodies: bodies
            .iter()
            .map(|body| {
                (
                    body.id.clone(),
                    Vec::with_capacity(settings.end_frame as usize),
                )
            })
            .collect(),
        cloths: cloths
            .iter()
            .map(|cloth| {
                (
                    cloth.id.clone(),
                    Vec::with_capacity(settings.end_frame as usize),
                )
            })
            .collect(),
    };
    for frame in 0..settings.end_frame {
        if cancelled() {
            return Err("Sculpt physics bake cancelled".into());
        }
        if frame > 0 {
            for _ in 0..settings.substeps {
                if cancelled() {
                    return Err("Sculpt physics bake cancelled".into());
                }
                for rigid in &mut bodies {
                    rigid.integrate(settings.gravity, dt, &obstacles)?
                }
                for first in 0..bodies.len() {
                    let (before, after) = bodies.split_at_mut(first + 1);
                    for second in after {
                        Rigid::impulse(&mut before[first], second)
                    }
                }
                for cloth in &mut cloths {
                    cloth.integrate(settings.gravity, dt, &obstacles, &bodies)?
                }
            }
        }
        for rigid in &bodies {
            checked(rigid.center)?;
            cache
                .bodies
                .get_mut(&rigid.id)
                .expect("initialized rigid cache")
                .push(sub(rigid.center, rigid.rest));
        }
        for cloth in &cloths {
            let positions = if frame == 0 {
                vec![[0.0; 3]; cloth.source.len()]
            } else {
                cloth.local_deltas()?
            };
            cache
                .cloths
                .get_mut(&cloth.id)
                .expect("initialized cloth cache")
                .push(positions);
        }
        progress(frame + 1, settings.end_frame);
    }
    if cancelled() {
        return Err("Sculpt physics bake cancelled".into());
    }
    Ok(cache)
}

/// Recompute blended vertex normals on the bounded cloth while preserving chart and material IDs.
pub(in crate::sculpt) fn cloth_normals(
    source: &[Point],
    vertices: &[Point],
    fallback: &[Point],
    triangles: &[[u32; 3]],
) -> Vec<Point> {
    let key = |point: Point| point.map(|n| if n == 0.0 { 0 } else { n.to_bits() });
    let mut sums = BTreeMap::<[u64; 3], Point>::new();
    for &triangle in triangles {
        let [a, b, c] = triangle.map(|i| vertices[i as usize]);
        let face = cross(sub(b, a), sub(c, a));
        for index in triangle {
            let sum = sums.entry(key(source[index as usize])).or_default();
            *sum = add(*sum, face);
        }
    }
    source
        .iter()
        .zip(fallback)
        .map(|(&point, &original)| {
            sums.get(&key(point))
                .and_then(|&sum| normalize(sum))
                .unwrap_or(original)
        })
        .collect()
}
