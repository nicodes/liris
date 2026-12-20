use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::sculpt::{MAX_COORD, Mesh, Point, Uv, cross, dot, normalize, sub};

/// Primitive input units. The scene stores meters.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneUnit {
    #[default]
    M,
    Cm,
    Mm,
    In,
    Ft,
}

impl SceneUnit {
    fn metres(self) -> f64 {
        match self {
            Self::M => 1.0,
            Self::Cm => 0.01,
            Self::Mm => 0.001,
            Self::In => 0.0254,
            Self::Ft => 0.3048,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Primitive {
    Box { width: f64, height: f64, depth: f64 },
    Sphere { diameter: f64 },
    Cylinder { diameter: f64, height: f64 },
    Plane { width: f64, depth: f64 },
}

const SIDES: u32 = 32;
const RINGS: u32 = 16;

impl Primitive {
    pub(super) fn mesh(self, unit: SceneUnit) -> Result<Mesh, String> {
        let half = |size: f64| {
            let metres = size * unit.metres();
            if (1e-6..=MAX_COORD).contains(&metres) {
                Ok(metres * 0.5)
            } else {
                Err("Sculpt primitive dimensions must be between one micrometer and 10¹² meters")
            }
        };
        let mut mesh = Mesh {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            triangles: Vec::new(),
            material_indices: Vec::new(),
            materials: vec!["surface".into()],
            uv_generated: true,
        };
        match self {
            Self::Box {
                width,
                height,
                depth,
            } => cuboid(&mut mesh, [half(width)?, half(height)?, half(depth)?]),
            Self::Sphere { diameter } => sphere(&mut mesh, half(diameter)?),
            Self::Cylinder { diameter, height } => {
                cylinder(&mut mesh, half(diameter)?, half(height)?)
            }
            Self::Plane { width, depth } => {
                let (w, d) = (half(width)?, half(depth)?);
                quad(
                    &mut mesh,
                    [[-w, 0.0, -d], [-w, 0.0, d], [w, 0.0, d], [w, 0.0, -d]],
                    [0.0, 1.0, 0.0],
                    [0.0, 0.0, 1.0, 1.0],
                );
            }
        }
        if mesh.triangles.iter().any(|triangle| {
            let [a, b, c] = triangle.map(|i| mesh.positions[i as usize]);
            normalize(cross(sub(b, a), sub(c, a))).is_none()
        }) {
            return Err("Sculpt primitive dimensions collapse a triangle at mesh precision".into());
        }
        mesh.material_indices.resize(mesh.triangles.len(), 0);
        Ok(mesh)
    }
}

fn vertex(mesh: &mut Mesh, p: Point, n: Point, uv: Uv) -> u32 {
    let index = mesh.positions.len() as u32;
    mesh.positions.push(p);
    mesh.normals.push(n);
    mesh.uvs.push(uv);
    index
}

fn triangle(mesh: &mut Mesh, mut indices: [u32; 3]) {
    let [a, b, c] = indices.map(|index| mesh.positions[index as usize]);
    if dot(
        cross(sub(b, a), sub(c, a)),
        mesh.normals[indices[0] as usize],
    ) < 0.0
    {
        indices.swap(1, 2);
    }
    mesh.triangles.push(indices);
}

fn quad(mesh: &mut Mesh, points: [Point; 4], normal: Point, [left, top, right, bottom]: [f64; 4]) {
    let uv = [[left, top], [right, top], [right, bottom], [left, bottom]];
    let [a, b, c, d] = std::array::from_fn(|i| vertex(mesh, points[i], normal, uv[i]));
    triangle(mesh, [a, b, c]);
    triangle(mesh, [a, c, d]);
}

fn cuboid(mesh: &mut Mesh, half: Point) {
    for axis in 0..3 {
        for (row, sign) in [-1.0, 1.0].into_iter().enumerate() {
            let next = (axis + 1) % 3;
            let last = (axis + 2) % 3;
            let mut normal = [0.0; 3];
            normal[axis] = sign;
            let points = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[a, b]| {
                let mut p = [0.0; 3];
                p[axis] = sign * half[axis];
                p[next] = a * half[next];
                p[last] = b * half[last];
                p
            });
            let u = axis as f64 / 3.0;
            let v = row as f64 / 2.0;
            quad(mesh, points, normal, [u, v, u + 1.0 / 3.0, v + 0.5]);
        }
    }
}

fn circle_fraction(segment: u32) -> f64 {
    f64::from(segment) / f64::from(SIDES)
}

fn circle_point(segment: u32) -> [f64; 2] {
    let (sin, cos) = (circle_fraction(segment % SIDES) * TAU).sin_cos();
    [cos, sin]
}

fn sphere(mesh: &mut Mesh, radius: f64) {
    for ring in 1..RINGS {
        let v = f64::from(ring) / f64::from(RINGS);
        let (horizontal, y) = (v * PI).sin_cos();
        for segment in 0..=SIDES {
            let [x, z] = circle_point(segment);
            let n = [x * horizontal, y, z * horizontal];
            vertex(
                mesh,
                n.map(|component| component * radius),
                n,
                [circle_fraction(segment), v],
            );
        }
    }
    let stride = SIDES + 1;
    for ring in 0..RINGS - 2 {
        for segment in 0..SIDES {
            let a = ring * stride + segment;
            triangle(mesh, [a, a + 1, a + stride]);
            triangle(mesh, [a + 1, a + stride + 1, a + stride]);
        }
    }
    for (row, sign) in [(0, 1.0), (RINGS - 2, -1.0)] {
        for segment in 0..SIDES {
            let n = [0.0, sign, 0.0];
            let u = (circle_fraction(segment) + circle_fraction(segment + 1)) * 0.5;
            let pole = vertex(
                mesh,
                n.map(|component| component * radius),
                n,
                [u, (1.0 - sign) * 0.5],
            );
            let a = row * stride + segment;
            triangle(mesh, [pole, a, a + 1]);
        }
    }
}

fn cylinder(mesh: &mut Mesh, radius: f64, half_height: f64) {
    for y in [-half_height, half_height] {
        for segment in 0..=SIDES {
            let [x, z] = circle_point(segment);
            let v = if y < 0.0 { 0.0 } else { 0.5 };
            vertex(
                mesh,
                [radius * x, y, radius * z],
                [x, 0.0, z],
                [circle_fraction(segment), v],
            );
        }
    }
    let stride = SIDES + 1;
    for a in 0..SIDES {
        triangle(mesh, [a, a + 1, a + stride]);
        triangle(mesh, [a + 1, a + stride + 1, a + stride]);
    }
    for (u, sign) in [(0.25, -1.0), (0.75, 1.0)] {
        let y = sign * half_height;
        let normal = [0.0, sign, 0.0];
        let center = vertex(mesh, [0.0, y, 0.0], normal, [u, 0.75]);
        for segment in 0..SIDES {
            let [x, z] = circle_point(segment);
            vertex(
                mesh,
                [radius * x, y, radius * z],
                normal,
                [u + 0.24 * x, 0.75 + 0.24 * z],
            );
        }
        for segment in 0..SIDES {
            triangle(
                mesh,
                [
                    center,
                    center + 1 + segment,
                    center + 1 + (segment + 1) % SIDES,
                ],
            );
        }
    }
}
