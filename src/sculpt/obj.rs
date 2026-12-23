use std::collections::{HashMap, HashSet};

use super::{
    Bounds, MAX_COORD, MAX_MATERIALS, MAX_TRIANGLES, MAX_UV, MAX_VERTICES, Mesh,
    OBJ_IMPORT_MAX_BYTES, Point, Uv, bounded, clean_zero, cross,
    density::{ObjLimits, check_cancel},
    dot, normalize, sub, vertex_key,
};

const MAX_FACE_CORNERS: usize = 64;
const MAX_LINE_BYTES: usize = 16 * 1024;
const MAX_LINES: usize = 500_000;

#[derive(Clone, Copy)]
struct Corner {
    position: usize,
    uv: Option<usize>,
    normal: Option<usize>,
}

struct Triangle {
    corners: [Corner; 3],
    area_normal: Point,
    projection: usize,
    material: usize,
}

#[derive(Default)]
struct Obj {
    positions: Vec<Point>,
    uvs: Vec<Uv>,
    normals: Vec<Point>,
    triangles: Vec<Triangle>,
    materials: Vec<String>,
    material_lookup: HashMap<String, usize>,
    material: Option<usize>,
}

pub(super) fn material_name_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(char::is_whitespace)
        && !name.ends_with(char::is_whitespace)
        && !name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '#' | '\\' | '\u{2028}' | '\u{2029}'))
}

pub(super) fn parse(bytes: &[u8]) -> Result<Mesh, String> {
    let limits = ObjLimits {
        bytes: OBJ_IMPORT_MAX_BYTES,
        lines: MAX_LINES,
        vertices: MAX_VERTICES,
        triangles: MAX_TRIANGLES,
    };
    parse_with_limits(bytes, limits, &mut || false)
}

pub(super) fn parse_with_limits(
    bytes: &[u8],
    limits: ObjLimits,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Mesh, String> {
    if bytes.len() > limits.bytes {
        return Err(format!("OBJ import exceeds {} bytes", limits.bytes));
    }
    let source = std::str::from_utf8(bytes).map_err(|_| "OBJ import must be UTF-8")?;
    let mut obj = Obj::default();
    for (index, line) in source
        .trim_start_matches('\u{feff}')
        .split('\n')
        .enumerate()
    {
        if index % 1024 == 0 {
            check_cancel(cancelled)?;
        }
        if index >= limits.lines || line.len() > MAX_LINE_BYTES {
            return Err(format!("OBJ exceeds the line limit at line {}", index + 1));
        }
        let line = line.split('#').next().unwrap_or_default().trim();
        let Some(command) = line.split_whitespace().next() else {
            continue;
        };
        let rest = line[command.len()..].trim();
        obj.parse_line(command, rest, limits)
            .map_err(|message| format!("OBJ line {}: {message}", index + 1))?;
    }
    obj.mesh(limits, cancelled)
}

impl Obj {
    fn parse_line(&mut self, command: &str, rest: &str, limits: ObjLimits) -> Result<(), String> {
        match command {
            "v" => push_vector(&mut self.positions, rest, MAX_COORD, limits.vertices)?,
            "vt" => push_vector(&mut self.uvs, rest, MAX_UV, limits.vertices)?,
            "vn" => {
                push_vector(&mut self.normals, rest, MAX_COORD, limits.vertices)?;
                if normalize(*self.normals.last().expect("added normal")).is_none() {
                    return Err("normal cannot be zero".into());
                }
            }
            "f" => self.face(rest, limits.triangles)?,
            "usemtl" => self.material = Some(self.material_index(rest)?),
            "o" | "g" | "s" | "mtllib" => {
                // These records do not contribute to this standalone triangulated mesh.
            }
            _ => return Err(format!("unsupported OBJ record {command:?}")),
        }
        Ok(())
    }

    fn material_index(&mut self, name: &str) -> Result<usize, String> {
        if !material_name_valid(name) {
            return Err("invalid material name".into());
        }
        if let Some(&index) = self.material_lookup.get(name) {
            return Ok(index);
        }
        if self.materials.len() >= MAX_MATERIALS {
            return Err(format!("OBJ exceeds {MAX_MATERIALS} materials"));
        }
        let index = self.materials.len();
        self.materials.push(name.to_owned());
        self.material_lookup.insert(name.to_owned(), index);
        Ok(index)
    }

    fn face(&mut self, rest: &str, triangle_limit: usize) -> Result<(), String> {
        let corners = rest
            .split_whitespace()
            .take(MAX_FACE_CORNERS + 1)
            .map(|token| self.corner(token))
            .collect::<Result<Vec<_>, _>>()?;
        if !(3..=MAX_FACE_CORNERS).contains(&corners.len()) {
            return Err(format!("face must have 3 to {MAX_FACE_CORNERS} corners"));
        }
        if self.triangles.len() + corners.len() - 2 > triangle_limit {
            return Err(format!("OBJ exceeds {triangle_limit} triangles"));
        }
        let points: Vec<_> = corners
            .iter()
            .map(|corner| self.positions[corner.position])
            .collect();
        let normal = face_normal(&points)?;
        let projection = (0..3).fold(0, |axis, next| {
            if normal[next].abs() > normal[axis].abs() {
                next
            } else {
                axis
            }
        });
        let material = match self.material {
            Some(index) => index,
            None => self.material_index("Default")?,
        };
        for index in 1..corners.len() - 1 {
            let area_normal = cross(
                sub(points[index], points[0]),
                sub(points[index + 1], points[0]),
            );
            if normalize(area_normal).is_none() {
                return Err("face contains a degenerate fan triangle".into());
            }
            self.triangles.push(Triangle {
                corners: [corners[0], corners[index], corners[index + 1]],
                area_normal,
                projection,
                material,
            });
        }
        Ok(())
    }

    fn corner(&self, token: &str) -> Result<Corner, String> {
        let mut split = token.split('/');
        let position = resolve_index(split.next().unwrap_or_default(), self.positions.len())?;
        let uv = split.next();
        let normal = split.next();
        if split.next().is_some() || normal == Some("") || (uv == Some("") && normal.is_none()) {
            return Err(format!("invalid OBJ corner {token:?}"));
        }
        Ok(Corner {
            position,
            uv: uv
                .filter(|value| !value.is_empty())
                .map(|value| resolve_index(value, self.uvs.len()))
                .transpose()?,
            normal: normal
                .map(|value| resolve_index(value, self.normals.len()))
                .transpose()?,
        })
    }

    fn mesh(self, limits: ObjLimits, cancelled: &mut impl FnMut() -> bool) -> Result<Mesh, String> {
        check_cancel(cancelled)?;
        let mut mesh = Mesh {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            triangles: Vec::with_capacity(self.triangles.len()),
            material_indices: Vec::with_capacity(self.triangles.len()),
            materials: Vec::new(),
            uv_generated: false,
        };
        let bounds = Bounds::of(self.triangles.iter().flat_map(|triangle| {
            triangle
                .corners
                .map(|corner| self.positions[corner.position])
        }))
        .map_err(|_| "OBJ has no polygon faces")?;
        let mut accumulated = vec![[0.0; 3]; self.positions.len()];
        let mut active_projections = [false; 3];
        for (index, triangle) in self.triangles.iter().enumerate() {
            if index % 1024 == 0 {
                check_cancel(cancelled)?;
            }
            for corner in triangle.corners {
                for (total, area) in accumulated[corner.position]
                    .iter_mut()
                    .zip(triangle.area_normal)
                {
                    *total += area;
                }
                if corner.uv.is_none() {
                    active_projections[triangle.projection] = true;
                }
            }
        }
        let planar_uv = PlanarUv::fit(&self, bounds);
        let projection_count = active_projections.iter().filter(|&&used| used).count() as f64;
        let mut unique = HashMap::new();
        let use_provided_normals = self.triangles.iter().all(|triangle| {
            triangle
                .corners
                .iter()
                .all(|corner| corner.normal.is_some())
        });
        let mut material_remap = vec![None; self.materials.len()];
        for (index, triangle) in self.triangles.into_iter().enumerate() {
            if index % 1024 == 0 {
                check_cancel(cancelled)?;
            }
            let mut indices = [0; 3];
            let fallback = normalize(triangle.area_normal).expect("valid triangle normal");
            for (out, corner) in indices.iter_mut().zip(triangle.corners) {
                let position = self.positions[corner.position];
                let normal = if use_provided_normals {
                    self.normals[corner.normal.expect("all normals were provided")]
                } else {
                    normalize(accumulated[corner.position]).unwrap_or(fallback)
                };
                let uv = match corner.uv {
                    Some(index) => self.uvs[index],
                    None => {
                        mesh.uv_generated = true;
                        planar_uv.as_ref().map_or_else(
                            || {
                                project(
                                    position,
                                    bounds,
                                    triangle.projection,
                                    active_projections,
                                    projection_count,
                                )
                            },
                            |planar| planar.map(position),
                        )
                    }
                };
                let key = (vertex_key(position, uv, normal), triangle.material);
                *out = match unique.get(&key) {
                    Some(&index) => index,
                    None => {
                        if mesh.positions.len() >= limits.vertices {
                            return Err(format!(
                                "OBJ exceeds {} distinct mesh vertices",
                                limits.vertices
                            ));
                        }
                        let index = mesh.positions.len() as u32;
                        mesh.positions.push(position);
                        mesh.normals.push(normal);
                        mesh.uvs.push(uv);
                        unique.insert(key, index);
                        index
                    }
                };
            }
            let material = *material_remap[triangle.material].get_or_insert_with(|| {
                let index = mesh.materials.len() as u32;
                mesh.materials
                    .push(self.materials[triangle.material].clone());
                index
            });
            mesh.triangles.push(indices);
            mesh.material_indices.push(material);
        }
        Ok(mesh)
    }
}

fn push_vector<const N: usize>(
    target: &mut Vec<[f64; N]>,
    text: &str,
    limit: f64,
    vertex_limit: usize,
) -> Result<(), String> {
    if target.len() >= vertex_limit {
        return Err(format!(
            "OBJ exceeds {vertex_limit} source records of one vertex type"
        ));
    }
    let mut values = text.split_whitespace();
    let mut output = [0.0; N];
    for value in &mut output {
        *value = values
            .next()
            .and_then(|word| word.parse::<f64>().ok())
            .map(clean_zero)
            .ok_or("invalid or missing OBJ coordinate")?;
    }
    if values.next().is_some() || !bounded(output, limit) {
        return Err("OBJ coordinates have an unsupported dimension, magnitude or value".into());
    }
    target.push(output);
    Ok(())
}

fn resolve_index(value: &str, count: usize) -> Result<usize, String> {
    let value: i64 = value.parse().map_err(|_| "invalid OBJ face index")?;
    let index = match value {
        1.. => value - 1,
        ..=-1 => count as i64 + value,
        0 => return Err("OBJ indices cannot be zero".into()),
    };
    if index < 0 || index >= count as i64 {
        return Err(format!("OBJ index {value} is outside its source list"));
    }
    Ok(index as usize)
}

fn face_normal(points: &[Point]) -> Result<Point, String> {
    let origin = points[0];
    let offsets: Vec<_> = points.iter().map(|&point| sub(point, origin)).collect();
    let span = offsets
        .iter()
        .flatten()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    let normal =
        normalize(cross(offsets[1], offsets[2])).ok_or("OBJ face has degenerate geometry")?;
    if points.len() == 3 {
        return Ok(normal);
    }
    let mut unique = HashSet::with_capacity(points.len());
    if points
        .iter()
        .any(|point| !unique.insert(point.map(f64::to_bits)))
    {
        return Err("OBJ face has repeated positions".into());
    }
    let tolerance = span * span * 1e-12;
    for (index, &from) in offsets.iter().enumerate() {
        let edge = sub(offsets[(index + 1) % offsets.len()], from);
        if offsets
            .iter()
            .any(|&point| dot(cross(edge, sub(point, from)), normal) < -tolerance)
        {
            return Err("OBJ polygon must be convex and consistently ordered".into());
        }
    }
    Ok(normal)
}

/// Texture coordinates for a mesh that has none: one column for each main axis.
pub(super) fn projected_uv(position: Point, bounds: Bounds, axis: usize) -> Uv {
    project(position, bounds, axis, [true; 3], 3.0)
}

fn project(position: Point, bounds: Bounds, axis: usize, projections: [bool; 3], count: f64) -> Uv {
    let [u, v] = match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let normalized = |axis: usize| {
        let span: f64 = bounds.max[axis] - bounds.min[axis];
        if span == 0.0 {
            0.0
        } else {
            ((position[axis] - bounds.min[axis]) / span).clamp(0.0, 1.0)
        }
    };
    let column = projections[..axis].iter().filter(|&&used| used).count() as f64;
    [(column + normalized(u)) / count, normalized(v)]
}

struct PlanarUv {
    center: Uv,
    u: Uv,
    v: Uv,
    min_u: f64,
    max_v: f64,
    scale: f64,
}

impl PlanarUv {
    fn fit(obj: &Obj, bounds: Bounds) -> Option<Self> {
        // Use a single principal-axis chart for a wholly unwrapped XY mesh.
        if bounds.min[2] != bounds.max[2] {
            return None;
        }
        let winding = obj.triangles.first()?.area_normal[2].signum();
        if obj.triangles.iter().any(|triangle| {
            triangle.area_normal[2].signum() != winding
                || triangle.corners.iter().any(|corner| corner.uv.is_some())
        }) {
            return None;
        }
        let corner_points = || {
            obj.triangles
                .iter()
                .flat_map(|tri| tri.corners.map(|corner| obj.positions[corner.position]))
        };
        let count = (3 * obj.triangles.len()) as f64;
        let origin = bounds.center();
        let [sum_x, sum_y] = corner_points().fold([0.0; 2], |[sx, sy], [x, y, _]| {
            [sx + (x - origin[0]), sy + (y - origin[1])]
        });
        let center = [origin[0] + sum_x / count, origin[1] + sum_y / count];
        let [xx, xy, yy] = corner_points().fold([0.0; 3], |[xx, xy, yy], [x, y, _]| {
            let x = x - center[0];
            let y = y - center[1];
            [xx + x * x, xy + x * y, yy + y * y]
        });
        let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
        let orientation = winding * if angle > 0.0 { 1.0 } else { -1.0 };
        let (sine, cosine) = angle.sin_cos();
        let u = [orientation * cosine, orientation * sine];
        let v = [-winding * u[1], winding * u[0]];
        let project =
            |[x, y, _]: Point, axis: Uv| (x - center[0]) * axis[0] + (y - center[1]) * axis[1];
        let [min_u, min_v, max_u, max_v] = corner_points().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |[min_u, min_v, max_u, max_v], point| {
                let u = project(point, u);
                let v = project(point, v);
                [min_u.min(u), min_v.min(v), max_u.max(u), max_v.max(v)]
            },
        );
        let span = (max_u - min_u).max(max_v - min_v);
        if span <= 0.0 || !span.is_finite() {
            return None;
        }
        let scale = (254.0 / 256.0) / span;
        scale.is_finite().then_some(Self {
            center,
            u,
            v,
            min_u,
            max_v,
            scale,
        })
    }

    fn map(&self, [x, y, _]: Point) -> Uv {
        let x = x - self.center[0];
        let y = y - self.center[1];
        let u = x * self.u[0] + y * self.u[1];
        let v = x * self.v[0] + y * self.v[1];
        [
            (u - self.min_u) * self.scale + 1.0 / 256.0,
            (v - self.max_v) * self.scale + 255.0 / 256.0,
        ]
    }
}
