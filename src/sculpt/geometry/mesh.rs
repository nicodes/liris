use std::f64::consts::{PI, TAU};

use crate::sculpt::{MAX_TRIANGLES, MAX_VERTICES, Mesh, Point, Uv, cross, dot, normalize, sub};

pub(super) struct Flutes {
    pub count: u16,
    pub depth: f64,
    pub seed: u32,
}

pub(super) struct Vase {
    pub height: f64,
    pub radius: f64,
    pub wall: f64,
    pub flutes: Option<Flutes>,
    pub sides: u16,
    pub rings: u16,
}

impl Vase {
    pub fn validate(&self) -> Result<(), String> {
        if self.wall >= self.height * 0.29 || self.wall >= self.radius * 0.24 {
            return Err("A vase wall needs to be less than 29% of height and 24% of radius".into());
        }
        if !(16..=512).contains(&self.sides) || !(4..=128).contains(&self.rings) {
            return Err("Revolve supports 16–512 sides and 4–128 profile rings".into());
        }
        if let Some(flutes) = &self.flutes {
            if !(3..=32).contains(&flutes.count) || flutes.depth > 0.35 {
                return Err(
                    "Radial flutes need 3–32 ridges and a depth ratio of at most 0.35".into(),
                );
            }
            if self.sides < 4 * flutes.count {
                return Err("Revolve needs at least four sides per flute".into());
            }
        }
        let (vertices, triangles) = self.counts();
        if vertices > MAX_VERTICES || triangles > MAX_TRIANGLES {
            return Err(format!(
                "Geometry would generate {vertices} vertices and {triangles} triangles, exceeding the Sculpt mesh budget"
            ));
        }
        Ok(())
    }

    fn counts(&self) -> (usize, usize) {
        let sides = usize::from(self.sides);
        let rings = usize::from(self.rings);
        (
            2 * (rings + 1) * (sides + 1) + 4 * sides + 2,
            4 * sides * (rings + 1),
        )
    }

    fn angle(&self, side: usize) -> f64 {
        (side % usize::from(self.sides)) as f64 / f64::from(self.sides) * TAU
    }

    fn radial(&self, t: f64, theta: f64) -> f64 {
        let body = (PI * t).sin().max(0.0).powf(0.85);
        let neck = smooth((t - 0.52) / 0.37);
        let lip = smooth((t - 0.89) / 0.11);
        let profile = self.radius * (0.69 + 0.30 * body - 0.21 * neck + 0.16 * lip);
        let Some(flutes) = &self.flutes else {
            return profile;
        };
        let phase = f64::from(flutes.seed.wrapping_mul(0x9e3779b9)) / 4_294_967_296.0 * TAU;
        let envelope = smooth(t / 0.14) * (1.0 - 0.75 * smooth((t - 0.81) / 0.19));
        profile * (1.0 + flutes.depth * envelope * (theta * f64::from(flutes.count) + phase).cos())
    }

    fn surface(&self, t: f64, theta: f64, inner: bool) -> Point {
        let radial = self.radial(t, theta) - if inner { self.wall } else { 0.0 };
        let (sin, cos) = theta.sin_cos();
        [radial * cos, self.height * t, radial * sin]
    }

    fn normal(&self, t: f64, theta: f64, inner: bool) -> Result<Point, String> {
        let step = 0.00001;
        let vertical = sub(
            self.surface((t + step).min(1.0), theta, inner),
            self.surface((t - step).max(0.0), theta, inner),
        );
        let angular = sub(
            self.surface(t, theta + step, inner),
            self.surface(t, theta - step, inner),
        );
        let horizontal = cross(vertical, angular);
        let length = horizontal[0].hypot(horizontal[1]).hypot(horizontal[2]);
        if length <= 0.0 || !length.is_finite() {
            return Err("Vase dimensions cannot produce a finite mesh normal".into());
        }
        Ok(horizontal.map(|component| component / length * if inner { -1.0 } else { 1.0 }))
    }

    pub fn build(&self) -> Result<Mesh, String> {
        let (vertices, triangles) = self.counts();
        let mut mesh = Mesh {
            positions: Vec::with_capacity(vertices),
            normals: Vec::with_capacity(vertices),
            uvs: Vec::with_capacity(vertices),
            triangles: Vec::with_capacity(triangles),
            material_indices: vec![0; triangles],
            materials: vec!["surface".into()],
            uv_generated: true,
        };
        self.wall_surface(&mut mesh, false)?;
        self.wall_surface(&mut mesh, true)?;
        self.disk(&mut mesh, false)?;
        self.disk(&mut mesh, true)?;
        self.lip(&mut mesh)?;
        debug_assert_eq!(mesh.positions.len(), vertices);
        debug_assert_eq!(mesh.triangles.len(), triangles);
        Ok(mesh)
    }

    fn wall_surface(&self, mesh: &mut Mesh, inner: bool) -> Result<(), String> {
        let sides = usize::from(self.sides);
        let rings = usize::from(self.rings);
        let start = mesh.positions.len();
        let floor = if inner { self.wall / self.height } else { 0.0 };
        for ring in 0..=rings {
            let progress = ring as f64 / rings as f64;
            let t = if ring == rings {
                1.0
            } else {
                floor + (1.0 - floor) * progress
            };
            for side in 0..=sides {
                let theta = self.angle(side);
                let u = if inner { 0.52 } else { 0.02 } + 0.46 * side as f64 / sides as f64;
                let uv = [u, 0.02 + progress * 0.73];
                vertex(
                    mesh,
                    self.surface(t, theta, inner),
                    self.normal(t, theta, inner)?,
                    uv,
                );
            }
        }
        for ring in 0..rings {
            for side in 0..sides {
                let index = start + ring * (sides + 1) + side;
                quad(mesh, index, index + 1, index + sides + 2, index + sides + 1)?;
            }
        }
        Ok(())
    }

    fn disk(&self, mesh: &mut Mesh, inner: bool) -> Result<(), String> {
        let sides = usize::from(self.sides);
        let t = if inner { self.wall / self.height } else { 0.0 };
        let normal = [0.0, if inner { 1.0 } else { -1.0 }, 0.0];
        let center_uv = [if inner { 0.48 } else { 0.17 }, 0.875];
        let center = mesh.positions.len();
        vertex(mesh, [0.0, self.height * t, 0.0], normal, center_uv);
        for side in 0..sides {
            let theta = self.angle(side);
            let (sin, cos) = theta.sin_cos();
            vertex(
                mesh,
                self.surface(t, theta, inner),
                normal,
                [center_uv[0] + 0.09 * cos, center_uv[1] + 0.09 * sin],
            );
        }
        for side in 0..sides {
            face(
                mesh,
                [center, center + 1 + side, center + 1 + (side + 1) % sides],
            )?;
        }
        Ok(())
    }

    fn lip(&self, mesh: &mut Mesh) -> Result<(), String> {
        let sides = usize::from(self.sides);
        let start = mesh.positions.len();
        for inner in [false, true] {
            for side in 0..sides {
                let theta = self.angle(side);
                let (sin, cos) = theta.sin_cos();
                let radius = if inner { 0.056 } else { 0.095 };
                vertex(
                    mesh,
                    self.surface(1.0, theta, inner),
                    [0.0, 1.0, 0.0],
                    [0.81 + radius * cos, 0.875 + radius * sin],
                );
            }
        }
        for side in 0..sides {
            // The lip uses radial UVs. Both rings share the first vertex at the seam.
            let index = start + side;
            let next = start + (side + 1) % sides;
            quad(mesh, index, next, next + sides, index + sides)?;
        }
        Ok(())
    }
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn vertex(mesh: &mut Mesh, point: Point, normal: Point, uv: Uv) {
    mesh.positions.push(point);
    mesh.normals.push(normal);
    mesh.uvs.push(uv);
}

fn face(mesh: &mut Mesh, mut ids: [usize; 3]) -> Result<(), String> {
    let [a, b, c] = ids.map(|index| mesh.positions[index]);
    let normal = normalize(cross(sub(b, a), sub(c, a)))
        .ok_or("Vase dimensions collapse a triangle at mesh precision")?;
    if dot(normal, mesh.normals[ids[0]]) < 0.0 {
        ids.swap(1, 2);
    }
    mesh.triangles.push(ids.map(|id| id as u32));
    Ok(())
}

fn quad(mesh: &mut Mesh, a: usize, b: usize, c: usize, d: usize) -> Result<(), String> {
    face(mesh, [a, b, c])?;
    face(mesh, [a, c, d])
}
