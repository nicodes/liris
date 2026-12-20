use std::f64::consts::TAU;

use crate::bounded_output::LimitedOutput;

use super::{
    Document, EvaluatedMesh, Point, Uv, cross, dot, is_valid_sculpt_material_name, normalize, sub,
    texture::SCULPT_TEXTURE_MAX_TILE,
};

mod detail;
pub use detail::{SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE, SculptBakeCoverage, SculptBakeProjection};
pub(super) mod trace;
use trace::Bvh;

pub const SCULPT_BAKE_MIN_SIZE: u32 = 16;
pub const SCULPT_BAKE_MAX_SIZE: u32 = 1024;
pub const SCULPT_BAKE_DEFAULT_SIZE: u32 = 128;
pub const SCULPT_BAKE_MAX_RAYS: u32 = 128;
pub const SCULPT_BAKE_DEFAULT_RAYS: u32 = 64;
pub const SCULPT_BAKE_MAX_DISTANCE: f64 = 4.0;
pub const SCULPT_BAKE_RAY_BUDGET: u64 = 16_777_216;
const UV_WORK_LIMIT: u64 = 32_000_000;
const PNG_LIMIT: u64 = 8 * 1024 * 1024;
const UNCOVERED: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SculptBakeMap {
    Normal,
    DetailNormal,
    WorldNormal,
    AmbientOcclusion,
}

impl SculptBakeMap {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "normal" => Ok(Self::Normal),
            "detail-normal" => Ok(Self::DetailNormal),
            "world-normal" => Ok(Self::WorldNormal),
            "ambient-occlusion" => Ok(Self::AmbientOcclusion),
            _ => Err(
                "Sculpt bake map must be normal, detail-normal, world-normal or ambient-occlusion"
                    .into(),
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::DetailNormal => "detail-normal",
            Self::WorldNormal => "world-normal",
            Self::AmbientOcclusion => "ambient-occlusion",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SculptBakeOptions {
    pub material: String,
    pub tile: u32,
    pub map: SculptBakeMap,
    pub size: u32,
    pub rays: u32,
    pub distance: f64,
    pub projection: SculptBakeProjection,
}

impl Default for SculptBakeOptions {
    fn default() -> Self {
        Self {
            material: String::new(),
            tile: 1001,
            map: SculptBakeMap::Normal,
            size: SCULPT_BAKE_DEFAULT_SIZE,
            rays: SCULPT_BAKE_DEFAULT_RAYS,
            distance: 1.0,
            projection: SculptBakeProjection::default(),
        }
    }
}

impl SculptBakeOptions {
    pub fn validate(&self) -> Result<(), String> {
        if !is_valid_sculpt_material_name(&self.material) {
            return Err("Sculpt bake requires a valid material name".into());
        }
        if !(1001..=SCULPT_TEXTURE_MAX_TILE).contains(&self.tile) {
            return Err(format!(
                "Sculpt bake tile must be between 1001 and {SCULPT_TEXTURE_MAX_TILE}"
            ));
        }
        if !(SCULPT_BAKE_MIN_SIZE..=SCULPT_BAKE_MAX_SIZE).contains(&self.size) {
            return Err(format!(
                "Sculpt bake size must be between {SCULPT_BAKE_MIN_SIZE} and {SCULPT_BAKE_MAX_SIZE}"
            ));
        }
        if self.map == SculptBakeMap::DetailNormal {
            self.projection.validate()?;
        }
        if self.map == SculptBakeMap::AmbientOcclusion {
            if !(1..=SCULPT_BAKE_MAX_RAYS).contains(&self.rays) {
                return Err(format!(
                    "Sculpt bake rays must be between 1 and {SCULPT_BAKE_MAX_RAYS}"
                ));
            }
            if !(0.0 < self.distance && self.distance <= SCULPT_BAKE_MAX_DISTANCE) {
                return Err(format!(
                    "Sculpt bake distance must be greater than zero and at most {SCULPT_BAKE_MAX_DISTANCE}"
                ));
            }
        }
        Ok(())
    }
}

impl Document {
    /// Bakes one evaluated material and UV tile as a linear 16-bit PNG.
    pub fn bake_mesh_png(&self, options: &SculptBakeOptions) -> Result<Vec<u8>, String> {
        self.bake_mesh_png_cancellable(options, || false)
    }

    pub fn bake_mesh_png_cancellable(
        &self,
        options: &SculptBakeOptions,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.bake_mesh_with_coverage(options, cancelled)
            .map(|(bytes, _)| bytes)
    }

    /// Bakes a map and reports exact coverage for projection from a detail source.
    pub fn bake_mesh_with_coverage(
        &self,
        options: &SculptBakeOptions,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, Option<SculptBakeCoverage>), String> {
        options.validate()?;
        if let Some(object) = self.active_sculpt_object()
            && self
                .sculpt_modifier_stack(object)?
                .iter()
                .any(|modifier| modifier.enabled)
        {
            return Err(
                "Apply the active object's modifiers before baking and assigning mesh maps".into(),
            );
        }
        check_cancel(&mut cancelled)?;
        let high = if options.map == SculptBakeMap::DetailNormal {
            let source = self
                .sculpt
                .as_ref()
                .and_then(|sculpt| sculpt.bake_source.as_ref())
                .ok_or("Install a Sculpt detail source before projecting normals")?;
            Some(self.mesh_assets.get(source.asset())?)
        } else {
            None
        };
        let mesh = self.evaluated_mesh()?;
        let material = mesh
            .materials
            .iter()
            .position(|name| name == &options.material)
            .ok_or_else(|| format!("unknown Sculpt bake material {:?}", options.material))?;
        let coverage = Coverage::new(&mesh, material as u32, options, &mut cancelled)?;
        let channels = if options.map == SculptBakeMap::AmbientOcclusion {
            1
        } else {
            3
        };
        let mut pixels = Vec::with_capacity(coverage.owner.len() * channels * 2);
        let mut report = None;
        if let Some(high) = high {
            report = Some(detail::bake(
                &mesh,
                &high.mesh,
                options,
                &coverage,
                &mut pixels,
                &mut cancelled,
            )?);
        } else if channels == 1 {
            bake_ao(&mesh, options, &coverage, &mut pixels, &mut cancelled)?;
        } else {
            bake_normals(&mesh, options, &coverage, &mut pixels, &mut cancelled)?;
        }
        check_cancel(&mut cancelled)?;
        Ok((encode(options.size, channels, &pixels)?, report))
    }
}

fn check_cancel(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("Sculpt map bake cancelled".into())
    } else {
        Ok(())
    }
}

fn encode(size: u32, channels: usize, pixels: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = LimitedOutput::new(PNG_LIMIT, "Sculpt map PNG");
    let mut encoder = png::Encoder::new(&mut out, size, size);
    encoder.set_color(if channels == 1 {
        png::ColorType::Grayscale
    } else {
        png::ColorType::Rgb
    });
    encoder.set_depth(png::BitDepth::Sixteen);
    let mut writer = encoder.write_header().map_err(|err| err.to_string())?;
    writer
        .write_image_data(pixels)
        .map_err(|err| err.to_string())?;
    writer.finish().map_err(|err| err.to_string())?;
    Ok(out.bytes)
}

struct Coverage {
    owner: Vec<u32>,
    mapped: Vec<Option<UvTriangle>>,
    size: usize,
}

#[derive(Clone, Copy)]
struct UvTriangle {
    vertices: [Uv; 3],
    determinant: f64,
}

impl UvTriangle {
    fn new(vertices: [Uv; 3]) -> Option<Self> {
        let [a, b, c] = vertices;
        let determinant = orient(a, b, c);
        (determinant != 0.0).then_some(Self {
            vertices,
            determinant,
        })
    }

    fn weights(self, point: Uv) -> Point {
        let [a, b, c] = self.vertices;
        let v = orient(a, point, c) / self.determinant;
        let w = orient(a, b, point) / self.determinant;
        [1.0 - v - w, v, w]
    }
}

fn orient([ax, ay]: Uv, [bx, by]: Uv, [cx, cy]: Uv) -> f64 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

impl Coverage {
    fn new(
        mesh: &EvaluatedMesh<'_>,
        material: u32,
        options: &SculptBakeOptions,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, String> {
        let size = options.size as usize;
        let mut owner = vec![UNCOVERED; size * size];
        let mut mapped = vec![None; mesh.triangles.len()];
        let tile = options.tile - 1001;
        let origin = [f64::from(tile % 10), f64::from(tile / 10)];
        let scale = f64::from(options.size);
        let range = |coordinates: [f64; 3]| {
            let min = coordinates.into_iter().fold(f64::INFINITY, f64::min);
            let max = coordinates.into_iter().fold(f64::NEG_INFINITY, f64::max);
            let round = |coord: f64| (coord - 0.5).ceil().clamp(0.0, scale) as usize;
            round(min)..round(max + 1e-9)
        };
        let mut work = 0;
        let mut covered = 0_u64;
        for (index, (&indices, &material_index)) in
            mesh.triangles.iter().zip(mesh.material_indices).enumerate()
        {
            if index.is_multiple_of(256) {
                check_cancel(cancelled)?;
            }
            if material_index != material {
                continue;
            }
            let vertices = indices.map(|id| {
                let [u, v] = mesh.uvs[id as usize];
                [(u - origin[0]) * scale, (1.0 - (v - origin[1])) * scale]
            });
            let Some(triangle) = UvTriangle::new(vertices) else {
                continue;
            };
            let [a, b, c] = indices.map(|id| mesh.positions[id as usize]);
            if cross(sub(b, a), sub(c, a)) == [0.0; 3] {
                continue;
            }
            let rows = range(vertices.map(|v| v[1]));
            let cols = range(vertices.map(|v| v[0]));
            if rows.is_empty() || cols.is_empty() {
                continue;
            }
            work += (rows.len() * cols.len()) as u64;
            if work > UV_WORK_LIMIT {
                return Err(
                    "Sculpt bake exceeds the UV raster work budget; try a smaller size".into(),
                );
            }
            for y in rows {
                if y.is_multiple_of(32) {
                    check_cancel(cancelled)?;
                }
                for x in cols.clone() {
                    let at = y * size + x;
                    if owner[at] != UNCOVERED {
                        continue;
                    }
                    if triangle
                        .weights([x as f64 + 0.5, y as f64 + 0.5])
                        .into_iter()
                        .all(|value| value >= -1e-12)
                    {
                        owner[at] = index as u32;
                        covered += 1;
                    }
                }
            }
            mapped[index] = Some(triangle);
        }
        if covered == 0 {
            return Err(format!(
                "Sculpt material {:?} has no covered samples in tile {}",
                options.material, options.tile
            ));
        }
        if options.map == SculptBakeMap::AmbientOcclusion
            && covered * u64::from(options.rays) > SCULPT_BAKE_RAY_BUDGET
        {
            return Err(
                "Sculpt bake exceeds the total ray budget; try a smaller size or fewer rays".into(),
            );
        }
        Ok(Self {
            owner,
            mapped,
            size,
        })
    }

    fn weights(&self, texel: usize, triangle: usize) -> Point {
        self.mapped[triangle].expect("covered triangle").weights([
            (texel % self.size) as f64 + 0.5,
            (texel / self.size) as f64 + 0.5,
        ])
    }
}

fn interpolate([a, b, c]: [Point; 3], [_, v, w]: Point) -> Point {
    std::array::from_fn(|axis| {
        (b[axis] - a[axis]).mul_add(v, (c[axis] - a[axis]).mul_add(w, a[axis]))
    })
}

fn scale(point: Point, factor: f64) -> Point {
    point.map(|axis| axis * factor)
}

fn face_normal(points: [Point; 3]) -> Point {
    normalize(cross(sub(points[1], points[0]), sub(points[2], points[0])))
        .unwrap_or([0.0, 0.0, 1.0])
}

fn normal_sample(value: f64) -> u16 {
    if value.abs() <= 1e-12 {
        32768
    } else {
        unit_sample(value * 0.5 + 0.5)
    }
}

fn unit_sample(value: f64) -> u16 {
    (value.clamp(0.0, 1.0) * 65535.0).round() as u16
}

struct FaceFrame {
    normal: Point,
    tangents: TangentFrame,
}

#[derive(Clone, Copy)]
pub(super) struct TangentFrame {
    tangent: Point,
    bitangent: Point,
}

impl TangentFrame {
    pub(super) fn new(points: [Point; 3], uv: [Uv; 3]) -> Option<Self> {
        let [a, b, c] = uv;
        let determinant = orient(a, b, c);
        if determinant == 0.0 {
            return None;
        }
        let det_sign = determinant.signum();
        let d1 = sub(points[1], points[0]);
        let d2 = sub(points[2], points[0]);
        let tangent = sub(
            scale(d1, (c[1] - a[1]) * det_sign),
            scale(d2, (b[1] - a[1]) * det_sign),
        );
        let bitangent = sub(
            scale(d2, (b[0] - a[0]) * det_sign),
            scale(d1, (c[0] - a[0]) * det_sign),
        );
        Some(Self {
            tangent: normalize(tangent)?,
            bitangent: normalize(bitangent)?,
        })
    }

    fn basis(&self, normal: Point) -> Option<(Point, Point)> {
        let tangent = normalize(sub(self.tangent, scale(normal, dot(normal, self.tangent))))?;
        let cross = cross(normal, tangent);
        let bitangent = if dot(cross, self.bitangent) < 0.0 {
            scale(cross, -1.0)
        } else {
            cross
        };
        Some((tangent, bitangent))
    }

    pub(super) fn perturb(&self, normal: Point, [x, y, z]: Point) -> Point {
        if (x == 0.0 && y == 0.0 && z >= 0.0) || normal == [0.0; 3] {
            return normal;
        }
        let Some((tangent, bitangent)) = self.basis(normal) else {
            return normal;
        };
        normalize(std::array::from_fn(|i| {
            tangent[i] * x + bitangent[i] * y + normal[i] * z
        }))
        .unwrap_or(normal)
    }
}

impl FaceFrame {
    fn new(points: [Point; 3], uv: [Uv; 3]) -> Self {
        Self {
            normal: face_normal(points),
            tangents: TangentFrame::new(points, uv).unwrap_or(TangentFrame {
                tangent: [0.0; 3],
                bitangent: [0.0; 3],
            }),
        }
    }

    fn encode(&self, normal: Point) -> Point {
        let face = if dot(normal, self.normal) < 0.0 {
            scale(self.normal, -1.0)
        } else {
            self.normal
        };
        let (tangent, bitangent) = self
            .tangents
            .basis(normal)
            .unwrap_or_else(|| hemisphere_basis(normal));
        [dot(face, tangent), dot(face, bitangent), dot(face, normal)]
    }
}

fn bake_normals(
    mesh: &EvaluatedMesh<'_>,
    options: &SculptBakeOptions,
    coverage: &Coverage,
    out: &mut Vec<u8>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let frames: Vec<_> = coverage
        .mapped
        .iter()
        .zip(mesh.triangles)
        .map(|(map, indices)| {
            map.map(|_| {
                FaceFrame::new(
                    indices.map(|i| mesh.positions[i as usize]),
                    indices.map(|i| mesh.uvs[i as usize]),
                )
            })
        })
        .collect();
    for (texel, &owner) in coverage.owner.iter().enumerate() {
        if texel.is_multiple_of(1024) {
            check_cancel(cancelled)?;
        }
        let normal = if owner == UNCOVERED {
            [0.0, 0.0, 1.0]
        } else {
            let index = owner as usize;
            let frame = frames[index].as_ref().expect("covered face");
            let normals = mesh.triangles[index].map(|i| mesh.normals[i as usize]);
            let normal = normalize(interpolate(normals, coverage.weights(texel, index)))
                .unwrap_or(frame.normal);
            if options.map == SculptBakeMap::WorldNormal {
                normal
            } else {
                frame.encode(normal)
            }
        };
        for sample in normal.map(normal_sample) {
            out.extend_from_slice(&sample.to_be_bytes());
        }
    }
    Ok(())
}

fn hemisphere_basis(normal: Point) -> (Point, Point) {
    let [x, y, z] = normal;
    let axis = if x.abs() <= y.abs() && x.abs() <= z.abs() {
        [1.0, 0.0, 0.0]
    } else if y.abs() <= z.abs() {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let tangent = normalize(cross(axis, normal)).expect("basis normal is a nonzero unit vector");
    (tangent, cross(normal, tangent))
}

fn bake_ao(
    mesh: &EvaluatedMesh<'_>,
    options: &SculptBakeOptions,
    coverage: &Coverage,
    out: &mut Vec<u8>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let positions = trace::normalize_positions(mesh);
    let mut scene = Bvh::new(mesh, &positions, cancelled)?;
    let samples: Vec<Point> = (0..options.rays)
        .map(|i| {
            let fraction = (f64::from(i) + 0.5) / f64::from(options.rays);
            let phi = TAU * (f64::from(i.reverse_bits()) / 4_294_967_296.0);
            let (sin, cos) = phi.sin_cos();
            [
                fraction.sqrt() * cos,
                fraction.sqrt() * sin,
                (1.0 - fraction).sqrt(),
            ]
        })
        .collect();
    for (texel, &owner) in coverage.owner.iter().enumerate() {
        if texel.is_multiple_of(64) {
            check_cancel(cancelled)?;
        }
        let mut ao = 1.0;
        if owner != UNCOVERED {
            let index = owner as usize;
            let indices = mesh.triangles[index];
            let vertices = indices.map(|i| positions[i as usize]);
            let weights = coverage.weights(texel, index);
            let position = interpolate(vertices, weights);
            let normal = normalize(interpolate(
                indices.map(|i| mesh.normals[i as usize]),
                weights,
            ))
            .unwrap_or_else(|| face_normal(vertices));
            let (tangent, bitangent) = hemisphere_basis(normal);
            let origin =
                std::array::from_fn(|axis| normal[axis].mul_add(trace::EPSILON, position[axis]));
            let mut loss = 0.0;
            for &[x, y, z] in &samples {
                let direction =
                    std::array::from_fn(|i| tangent[i] * x + bitangent[i] * y + normal[i] * z);
                if let Some(hit) =
                    scene.nearest(origin, direction, options.distance, owner, cancelled)?
                {
                    loss += 1.0 - hit / options.distance;
                }
            }
            ao -= loss / f64::from(options.rays);
        }
        out.extend_from_slice(&unit_sample(ao).to_be_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
