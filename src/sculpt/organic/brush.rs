use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{MAX_REPLAY_WORK, MAX_SAMPLES, OrganicBrush, OrganicSample, OrganicStroke};
use crate::sculpt::{
    MAX_COORD, Mesh, Point, bounded, clean_zero,
    components::{
        EdgeId,
        operations::{Corner, MeshBuilder},
        point_key,
        topology::{Topology, triangle_edges},
    },
    cross, dot, normalize, sub,
};

pub(super) struct BrushReplay {
    pub mesh: Mesh,
    pub masked_vertices: usize,
}

#[derive(Default, Clone, Copy)]
struct Influence {
    value: f64,
    offset: Point,
    equal: u16,
}

#[derive(Clone, Copy)]
struct Sample {
    point: Point,
    pressure: f64,
    offset: Point,
}

pub(super) fn replay(source: &Mesh, strokes: &[OrganicStroke]) -> Result<BrushReplay, String> {
    let mut mesh = source.clone();
    let mut masks: HashMap<[u64; 3], f64> = HashMap::new();
    let mut work = 0usize;
    for stroke in strokes {
        if matches!(stroke.profile.brush, OrganicBrush::ResetMask) {
            masks.clear();
            continue;
        }
        if stroke.profile.strength == 0.0 {
            continue;
        }
        let topology = Topology::new(&mesh);
        if topology.nonmanifold_edges != 0 {
            return Err("Organic brushes need consistently wound manifold edges".into());
        }
        let samples = expand(stroke)?;
        spend(
            &mut work,
            topology.vertices.len().saturating_mul(samples.len()),
        )?;
        let selections: Vec<_> = topology
            .vertices
            .iter()
            .map(|&point| {
                influence(
                    point,
                    &samples,
                    stroke.profile.radius,
                    stroke.profile.strength,
                )
            })
            .collect();
        match &stroke.profile.brush {
            OrganicBrush::Mask { erase } => {
                let sign = if *erase { -1.0 } else { 1.0 };
                for (&point, brush) in topology.vertices.iter().zip(selections) {
                    if brush.value > 0.0 {
                        let value = masks.entry(point_key(point)).or_insert(0.0);
                        *value = (*value + brush.value * sign).clamp(0.0, 1.0);
                    }
                }
            }
            OrganicBrush::Refine => {
                spend(
                    &mut work,
                    topology.triangles.len().saturating_mul(samples.len()),
                )?;
                let result = refine(
                    &mesh,
                    &topology,
                    &samples,
                    &selections,
                    &mut masks,
                    stroke.profile.radius,
                )?;
                mesh = result;
            }
            brush => deform(
                &mut mesh,
                &topology,
                brush,
                selections,
                &mut masks,
                stroke.profile.radius,
            )?,
        }
    }
    let masked_vertices = masks.values().filter(|&&value| value > 1e-12).count();
    Ok(BrushReplay {
        mesh,
        masked_vertices,
    })
}

fn spend(used: &mut usize, cost: usize) -> Result<(), String> {
    *used = used.saturating_add(cost);
    if *used > MAX_REPLAY_WORK {
        return Err("Brush replay exceeds its geometry work budget. Shorten the stroke or bake earlier geometry.".into());
    }
    Ok(())
}

fn expand(stroke: &OrganicStroke) -> Result<Vec<Sample>, String> {
    let mut originals = Vec::new();
    let distance = stroke.profile.radius * 0.35;
    if distance == 0.0 {
        return Err("Brush radius is smaller than the supported object-space precision".into());
    }
    for pair in stroke.samples.windows(2) {
        let [a, b] = [&pair[0], &pair[1]];
        let direction = sub(b.point, a.point);
        let length = dot(direction, direction).sqrt();
        let steps = ((length / distance).ceil() as usize).max(1);
        if steps.saturating_add(originals.len()) >= MAX_SAMPLES {
            return Err(
                "Brush travel is too long for its radius. Use a larger radius or separate strokes."
                    .into(),
            );
        }
        for step in 0..steps {
            let t = step as f64 / steps as f64;
            let pressure = f64::from(a.pressure_bp)
                + (f64::from(b.pressure_bp) - f64::from(a.pressure_bp)) * t;
            originals.push((add(a.point, scale(direction, t)), pressure / 10_000.0));
        }
    }
    let OrganicSample { point, pressure_bp } = *stroke.samples.last().expect("validated samples");
    originals.push((point, f64::from(pressure_bp) / 10_000.0));
    let offset = match &stroke.profile.brush {
        OrganicBrush::Grab { offset } => *offset,
        _ => [0.0; 3],
    };
    let mut expanded = Vec::new();
    for (point, pressure) in originals {
        for flips in 0..8u8 {
            let axes: [bool; 3] = std::array::from_fn(|axis| flips & (1 << axis) != 0);
            if axes
                .iter()
                .zip(stroke.profile.symmetry)
                .any(|(&flip, allowed)| flip && !allowed)
            {
                continue;
            }
            let flip = |value: Point| {
                std::array::from_fn(|axis| {
                    if axes[axis] {
                        -value[axis]
                    } else {
                        value[axis]
                    }
                })
            };
            expanded.push(Sample {
                point: flip(point),
                pressure,
                offset: flip(offset),
            });
        }
    }
    Ok(expanded)
}

fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| clean_zero(a[i] + b[i]))
}
fn scale(point: Point, amount: f64) -> Point {
    point.map(|n| n * amount)
}

fn influence(point: Point, samples: &[Sample], radius: f64, strength: f64) -> Influence {
    let mut result = Influence::default();
    for sample in samples {
        let relative = sub(point, sample.point).map(|p| p / radius);
        let distance = dot(relative, relative).sqrt();
        if distance >= 1.0 {
            continue;
        }
        let t = 1.0 - distance;
        let weight = t * t * (3.0 - 2.0 * t) * sample.pressure * strength;
        if weight > result.value + 1e-12 {
            result = Influence {
                value: weight,
                offset: sample.offset,
                equal: 1,
            };
        } else if weight > 0.0 && (weight - result.value).abs() <= 1e-12 {
            result.offset = add(result.offset, sample.offset);
            result.equal += 1;
        }
    }
    if result.equal > 1 {
        result.offset = scale(result.offset, 1.0 / f64::from(result.equal));
    }
    result
}

fn deform(
    mesh: &mut Mesh,
    topology: &Topology,
    brush: &OrganicBrush,
    influences: Vec<Influence>,
    masks: &mut HashMap<[u64; 3], f64>,
    radius: f64,
) -> Result<(), String> {
    let mut neighbors = vec![BTreeSet::new(); topology.vertices.len()];
    let mut normals = vec![[0.0; 3]; topology.vertices.len()];
    for &triangle in &topology.triangles {
        let [a, b, c] = triangle.map(|id| topology.vertices[id as usize]);
        let normal = cross(sub(b, a), sub(c, a));
        for id in triangle {
            normals[id as usize] = add(normals[id as usize], normal);
        }
        if matches!(brush, OrganicBrush::Smooth) {
            for (a, b) in triangle_edges(triangle) {
                neighbors[a as usize].insert(b);
                neighbors[b as usize].insert(a);
            }
        }
    }
    let mut updated = Vec::with_capacity(topology.vertices.len());
    for (slot, (&point, hit)) in topology.vertices.iter().zip(influences).enumerate() {
        let amount = hit.value * (1.0 - masks.get(&point_key(point)).copied().unwrap_or(0.0));
        let next = if amount > 0.0 {
            let offset = match brush {
                OrganicBrush::Draw { inward } => {
                    let sign = if *inward { -1.0 } else { 1.0 };
                    scale(
                        normalize(normals[slot]).unwrap_or([0.0; 3]),
                        sign * radius * 0.25,
                    )
                }
                OrganicBrush::Grab { .. } => hit.offset,
                OrganicBrush::Smooth => {
                    let ring = &neighbors[slot];
                    if ring.is_empty() {
                        [0.0; 3]
                    } else {
                        let average = ring
                            .iter()
                            .map(|&id| sub(topology.vertices[id as usize], point))
                            .fold([0.0; 3], add);
                        scale(average, 1.0 / ring.len() as f64)
                    }
                }
                _ => unreachable!(),
            };
            add(point, scale(offset, amount))
        } else {
            point
        };
        if !bounded(next, MAX_COORD) {
            return Err("Brush movement exceeds the Sculpt coordinate bounds".into());
        }
        updated.push(next);
    }
    let unique: BTreeSet<_> = updated.iter().copied().map(point_key).collect();
    if unique.len() != updated.len() {
        return Err("Brush movement would collapse distinct vertices together".into());
    }
    let old_positions = mesh.positions.clone();
    let normals_before = mesh.normals.clone();
    let groups: Vec<_> = topology
        .render_to_vertex
        .iter()
        .copied()
        .zip(normals_before.iter().copied().map(point_key))
        .collect();
    let mut sums = BTreeMap::new();
    let mut changed = BTreeSet::new();
    for (indices, triangle) in mesh.triangles.iter().zip(&topology.triangles) {
        let current = triangle.map(|id| updated[id as usize]);
        let old = indices.map(|i| old_positions[i as usize]);
        let next = cross(sub(current[1], current[0]), sub(current[2], current[0]));
        if current != old {
            let previous = cross(sub(old[1], old[0]), sub(old[2], old[0]));
            if normalize(next).is_none() || dot(previous, next) <= 0.0 {
                return Err(
                    "Brush movement would collapse or invert a triangle. Reduce its strength."
                        .into(),
                );
            }
            changed.extend(indices.iter().map(|&i| groups[i as usize]));
        }
        for &i in indices {
            let group = groups[i as usize];
            let total = sums.entry(group).or_insert([0.0; 3]);
            *total = add(*total, next);
        }
    }
    let mut moved_masks = HashMap::new();
    for (&before, &after) in topology.vertices.iter().zip(&updated) {
        if let Some(&value) = masks.get(&point_key(before)) {
            moved_masks.insert(point_key(after), value);
        }
    }
    *masks = moved_masks;
    for (slot, (&id, normal)) in topology
        .render_to_vertex
        .iter()
        .zip(&mut mesh.normals)
        .enumerate()
    {
        mesh.positions[slot] = updated[id as usize];
        if changed.contains(&groups[slot]) {
            *normal = normalize(sums[&groups[slot]]).unwrap_or(*normal);
        }
    }
    Ok(())
}

fn refine(
    mesh: &Mesh,
    topology: &Topology,
    samples: &[Sample],
    targets: &[Influence],
    masks: &mut HashMap<[u64; 3], f64>,
    radius: f64,
) -> Result<Mesh, String> {
    let mut split = BTreeSet::new();
    for &triangle in &topology.triangles {
        let points = triangle.map(|id| topology.vertices[id as usize]);
        let free = points
            .iter()
            .any(|&point| masks.get(&point_key(point)).copied().unwrap_or(0.0) < 1.0);
        let affected = triangle.iter().any(|&id| targets[id as usize].value > 0.0)
            || samples.iter().any(|sample| {
                sample.pressure > 0.0 && close_to_triangle(sample.point, points, radius)
            });
        if free && affected {
            split.extend(triangle_edges(triangle).map(|(a, b)| EdgeId::new(a, b)));
        }
    }
    if split.is_empty() {
        return Err("No unmasked triangles are inside this refinement stroke".into());
    }
    let original_positions: BTreeSet<_> =
        topology.vertices.iter().copied().map(point_key).collect();
    let mut midpoints = BTreeMap::new();
    let mut points = BTreeSet::new();
    for &edge in &split {
        let [a, b] = edge.0.map(|id| topology.vertices[id as usize]);
        let point = scale(add(a, b), 0.5);
        let key = point_key(point);
        if original_positions.contains(&key) || !points.insert(key) {
            return Err(
                "Local refinement would collapse generated vertices at this precision".into(),
            );
        }
        let value = 0.5
            * (masks.get(&point_key(a)).copied().unwrap_or(0.0)
                + masks.get(&point_key(b)).copied().unwrap_or(0.0));
        masks.insert(key, value);
        midpoints.insert(edge, point);
    }
    let mut builder = MeshBuilder::new(mesh);
    for ((triangle, &material), &vertices) in mesh
        .triangles
        .iter()
        .zip(&mesh.material_indices)
        .zip(&topology.triangles)
    {
        let mut corners = triangle.map(|id| Corner::from_mesh(mesh, id));
        let mut middle: [Option<Corner>; 3] = std::array::from_fn(|i| {
            let next = (i + 1) % 3;
            let point = *midpoints.get(&EdgeId::new(vertices[i], vertices[next]))?;
            let [a, b] = [corners[i], corners[next]];
            Some(Corner {
                position: point,
                uv: std::array::from_fn(|axis| 0.5 * (a.uv[axis] + b.uv[axis])),
                normal: normalize(add(a.normal, b.normal)).unwrap_or(a.normal),
            })
        });
        let count = middle.iter().filter(|value| value.is_some()).count();
        let rotation = match count {
            1 => middle
                .iter()
                .position(Option::is_some)
                .expect("one midpoint"),
            2 => {
                (middle
                    .iter()
                    .position(Option::is_none)
                    .expect("one missing midpoint")
                    + 1)
                    % 3
            }
            _ => 0,
        };
        corners.rotate_left(rotation);
        middle.rotate_left(rotation);
        let [a, b, c] = corners;
        match middle {
            [None, None, None] => builder.push(corners, material)?,
            [Some(ab), None, None] => {
                builder.push([a, ab, c], material)?;
                builder.push([ab, b, c], material)?;
            }
            [Some(ab), Some(bc), None] => {
                builder.push([a, ab, c], material)?;
                builder.push([ab, bc, c], material)?;
                builder.push([ab, b, bc], material)?;
            }
            [Some(ab), Some(bc), Some(ca)] => {
                for tri in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
                    builder.push(tri, material)?;
                }
            }
            _ => unreachable!("midpoints rotated"),
        }
    }
    let refined = Topology::new(&builder.mesh);
    if refined.nonmanifold_edges != 0
        || (topology.counts().watertight && !refined.counts().watertight)
    {
        return Err("Local refinement would break the surface connectivity".into());
    }
    Ok(builder.mesh)
}

fn close_to_triangle(point: Point, [a, b, c]: [Point; 3], radius: f64) -> bool {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let normal = normalize(cross(ab, ac)).expect("validated triangle");
    let relative = sub(point, a);
    let height = dot(normal, relative);
    if height.abs() > radius {
        return false;
    }
    let on_plane = sub(relative, scale(normal, height));
    let d00 = dot(ab, ab);
    let d01 = dot(ab, ac);
    let d11 = dot(ac, ac);
    let d20 = dot(on_plane, ab);
    let d21 = dot(on_plane, ac);
    let denom = d00 * d11 - d01 * d01;
    let u = (d11 * d20 - d01 * d21) / denom;
    let v = (d00 * d21 - d01 * d20) / denom;
    if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
        return true;
    }
    [(a, b), (b, c), (c, a)].into_iter().any(|(a, b)| {
        let line = sub(b, a);
        let relative = sub(point, a);
        let t = (dot(relative, line) / dot(line, line)).clamp(0.0, 1.0);
        let nearest = sub(relative, scale(line, t)).map(|p| p / radius);
        dot(nearest, nearest) <= 1.0
    })
}
