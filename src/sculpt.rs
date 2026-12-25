use std::{
    collections::BTreeMap,
    fmt::{self, Write},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Document, present};

pub mod animation;
mod bake;
mod bake_source;
pub(crate) mod camera;
pub mod density;
pub use bake::{
    SCULPT_BAKE_DEFAULT_RAYS, SCULPT_BAKE_DEFAULT_SIZE, SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE,
    SCULPT_BAKE_MAX_DISTANCE, SCULPT_BAKE_MAX_RAYS, SCULPT_BAKE_MAX_SIZE, SCULPT_BAKE_MIN_SIZE,
    SCULPT_BAKE_RAY_BUDGET, SculptBakeCoverage, SculptBakeMap, SculptBakeOptions,
    SculptBakeProjection,
};
pub use bake_source::SculptDetailSource;
mod atlas;
pub mod geometry;
mod glb;
mod left_out;
pub mod lighting;
pub use left_out::{ExportedCharacter as SculptExportedCharacter, SculptExportKind};
mod mesh_map;
pub use mesh_map::{
    MeshMapPlacement, SCULPT_MESH_MAP_MAX_BYTES, SCULPT_MESH_MAP_MAX_COUNT,
    SCULPT_MESH_MAP_MAX_DIMENSION, SculptMeshMap,
};
mod obj;
pub use glb::{
    AddedClip, AddedClips, AnimatedGlbImportSummary, AnimatedGlbRange, AnimatedSceneGlbExport,
    AnimatedSceneGlbSummary, ClipPlacement, GLB_MAX_BYTES, GlbPlacement, ModelClip, ModelObject,
    ModelReport, SceneGlbExport, SceneGlbSummary, SkippedFeature,
};
pub(crate) mod motion_review;
pub(crate) mod procedural;
mod render;
pub use render::SculptTextureRay;
pub mod rigging;
mod usdz;
pub(crate) use usdz::usd_texture_directory;
pub use usdz::{USD_MAX_BYTES, USDZ_MAX_BYTES};
pub(crate) mod texture;
pub use camera::Eye as SculptEye;
pub use render::{
    SCULPT_PNG_MAX_DIMENSION, SCULPT_PNG_MAX_PIXELS, SculptCameraFit, SculptInk,
    SculptRenderOptions,
};
use texture::Texture;
pub(super) use texture::validate_texture_dimensions;
pub use texture::{
    DECAL_SOURCE_MAX_BYTES, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_DIMENSION,
    SCULPT_TEXTURE_MAX_LAYERS, SCULPT_TEXTURE_MAX_PIXELS, SCULPT_TEXTURE_MAX_TILE,
    TexturePlacement, is_valid_sculpt_material_name,
};
pub mod components;
pub mod modifiers;
pub mod organic;
pub mod physics;
mod pool;
pub mod scene;
use pool::MeshAsset;
mod surface;
mod uv;
pub use surface::{MaterialSurface, TextureWrap};

pub(crate) use pool::{MeshPool, MeshRecord};

/// Maximum Wavefront OBJ input size.
pub const OBJ_IMPORT_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_VERTICES: usize = 80_000;
const MAX_TRIANGLES: usize = 120_000;
const MAX_MATERIALS: usize = 256;
const MAX_COORD: f64 = 1.0e12;
const MAX_UV: f64 = 1.0e6;
const MAX_SCALE: f64 = 1.0e6;

type Point = [f64; 3];
type Uv = [f64; 2];
type MaterialTiles = Arc<Vec<Vec<u32>>>;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bounds {
    min: Point,
    max: Point,
}

impl Bounds {
    fn of(points: impl IntoIterator<Item = Point>) -> Result<Self, String> {
        let mut points = points.into_iter();
        let first = points.next().ok_or("mesh has no positions")?;
        let mut bounds = Self {
            min: first,
            max: first,
        };
        for point in points {
            for (axis, coordinate) in point.into_iter().enumerate() {
                bounds.min[axis] = bounds.min[axis].min(coordinate);
                bounds.max[axis] = bounds.max[axis].max(coordinate);
            }
        }
        Ok(bounds)
    }

    fn center(self) -> Point {
        std::array::from_fn(|axis| (self.min[axis] + self.max[axis]) * 0.5)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct MeshTransform {
    x: f64,
    y: f64,
    z: f64,
    scale: f64,
    rotate_x: f64,
    rotate_y: f64,
    rotate_z: f64,
}

impl Default for MeshTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            scale: 1.0,
            rotate_x: 0.0,
            rotate_y: 0.0,
            rotate_z: 0.0,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MeshPatch {
    #[serde(default, deserialize_with = "present")]
    x: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    y: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    z: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    scale: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    rotate_x: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    rotate_y: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    rotate_z: Option<f64>,
}

impl MeshTransform {
    fn patch(&mut self, patch: MeshPatch) -> Result<(), String> {
        let values = [
            patch.x,
            patch.y,
            patch.z,
            patch.scale,
            patch.rotate_x,
            patch.rotate_y,
            patch.rotate_z,
        ];
        if values.iter().all(Option::is_none) {
            return Err("set_mesh requires at least one transform field".into());
        }
        for (target, value) in [
            &mut self.x,
            &mut self.y,
            &mut self.z,
            &mut self.scale,
            &mut self.rotate_x,
            &mut self.rotate_y,
            &mut self.rotate_z,
        ]
        .into_iter()
        .zip(values)
        {
            if let Some(value) = value {
                *target = value;
            }
        }
        self.validate()
    }

    fn validate(self) -> Result<(), String> {
        if !bounded(
            [
                self.x,
                self.y,
                self.z,
                self.rotate_x,
                self.rotate_y,
                self.rotate_z,
            ],
            MAX_COORD,
        ) {
            return Err(
                "mesh translation and rotation must be finite and within the coordinate limit"
                    .into(),
            );
        }
        if !(0.0 < self.scale && self.scale <= MAX_SCALE) {
            return Err("mesh scale must be positive, finite and at most 1000000".into());
        }
        Ok(())
    }

    fn evaluation(self, center: Point) -> Evaluation {
        let angles = [self.rotate_x, self.rotate_y, self.rotate_z]
            .map(|angle| angle.rem_euclid(360.0).to_radians().sin_cos());
        Evaluation {
            angles,
            offset: [self.x, self.y, self.z],
            scale: self.scale,
            center,
        }
    }
}

struct Evaluation {
    angles: [(f64, f64); 3],
    offset: Point,
    scale: f64,
    center: Point,
}

impl Evaluation {
    fn normal(&self, [x, y, z]: Point) -> Point {
        let [(sx, cx), (sy, cy), (sz, cz)] = self.angles;
        let (y, z) = (cx * y - sx * z, sx * y + cx * z);
        let (x, z) = (cy * x + sy * z, -sy * x + cy * z);
        [cz * x - sz * y, sz * x + cz * y, z].map(clean_zero)
    }

    fn position(&self, point: Point) -> Point {
        // Preserve precise input coordinates for an identity linear transform.
        let rotated = if self.scale == 1.0 && self.angles == [(0.0, 1.0); 3] {
            point
        } else {
            let relative = self.normal(std::array::from_fn(|axis| {
                (point[axis] - self.center[axis]) * self.scale
            }));
            std::array::from_fn(|axis| relative[axis] + self.center[axis])
        };
        std::array::from_fn(|axis| clean_zero(rotated[axis] + self.offset[axis]))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    vertices: usize,
    triangles: usize,
    materials: Vec<String>,
    bounds: Bounds,
    uv_generated: bool,
    uv_out_of_range: usize,
    zero_area_uv_triangles: usize,
    uv_tiles: Vec<u32>,
    overlap_ratio: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sculpt {
    asset: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    geometry: Option<geometry::GeometryRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rig: Option<Arc<rigging::Rig>>,
    transform: MeshTransform,
    summary: Summary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bake_source: Option<bake_source::Source>,
    #[serde(
        default,
        deserialize_with = "deserialize_material_tiles",
        skip_serializing
    )]
    material_tiles: Option<MaterialTiles>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    textures: Vec<Texture>,
    #[serde(
        default,
        deserialize_with = "mesh_map::deserialize_maps",
        skip_serializing_if = "Vec::is_empty"
    )]
    mesh_maps: Vec<mesh_map::MeshMap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    material_colors: Vec<Option<Point>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    surfaces: BTreeMap<String, MaterialSurface>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    modifiers: Vec<modifiers::Modifier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    organic: Option<organic::OrganicStack>,
    #[serde(skip)]
    hidden_in_evaluation: bool,
}

fn deserialize_material_tiles<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<MaterialTiles>, D::Error> {
    Vec::deserialize(deserializer).map(Arc::new).map(Some)
}

impl Sculpt {
    fn from_asset(digest: String, asset: &MeshAsset) -> Self {
        Self {
            asset: digest,
            geometry: None,
            rig: None,
            transform: MeshTransform::default(),
            summary: (*asset.summary).clone(),
            bake_source: None,
            material_tiles: Some(Arc::clone(&asset.material_tiles)),
            textures: Vec::new(),
            mesh_maps: Vec::new(),
            material_colors: Vec::new(),
            surfaces: BTreeMap::new(),
            modifiers: Vec::new(),
            organic: None,
            hidden_in_evaluation: false,
        }
    }

    fn validate_material_colors(&self) -> Result<(), String> {
        if !self.material_colors.is_empty()
            && (self.material_colors.len() != self.summary.materials.len()
                || self
                    .material_colors
                    .iter()
                    .flatten()
                    .flatten()
                    .any(|component| !(0.0..=1.0).contains(component)))
        {
            return Err("invalid Sculpt material base colors".into());
        }
        Ok(())
    }

    pub(super) fn material_tiles(&self) -> Option<&[Vec<u32>]> {
        self.material_tiles.as_deref().map(Vec::as_slice)
    }
}

#[derive(Clone, Debug)]
pub struct Mesh {
    pub positions: Vec<Point>,
    pub normals: Vec<Point>,
    pub uvs: Vec<Uv>,
    pub triangles: Vec<[u32; 3]>,
    pub material_indices: Vec<u32>,
    pub materials: Vec<String>,
    pub uv_generated: bool,
}

impl Mesh {
    fn summarize(&self) -> Result<(Summary, Vec<Vec<u32>>), String> {
        let bounds = Bounds::of(self.positions.iter().copied())?;
        let uv = uv::inspect(self)?;
        let summary = Summary {
            vertices: self.positions.len(),
            triangles: self.triangles.len(),
            materials: self.materials.clone(),
            bounds,
            uv_generated: self.uv_generated,
            uv_out_of_range: uv.outside,
            zero_area_uv_triangles: uv.zero,
            uv_tiles: uv.tiles,
            overlap_ratio: uv.overlap,
        };
        Ok((summary, uv.material_tiles))
    }

    fn evaluated_bounds(&self, evaluation: &Evaluation) -> Result<Bounds, String> {
        let positions: Vec<_> = self
            .positions
            .iter()
            .map(|&point| evaluation.position(point))
            .collect();
        if positions.iter().any(|point| !bounded(*point, MAX_COORD)) {
            return Err("transformed mesh exceeds the coordinate limit".into());
        }
        if self
            .normals
            .iter()
            .any(|&normal| !bounded(evaluation.normal(normal), MAX_COORD))
        {
            return Err("transformed mesh normals exceed the coordinate limit".into());
        }
        for tri in &self.triangles {
            let [a, b, c] = tri.map(|index| positions[index as usize]);
            if normalize(cross(sub(b, a), sub(c, a))).is_none() {
                return Err(
                    "mesh transform collapses a triangle at the current coordinate precision"
                        .into(),
                );
            }
        }
        Bounds::of(positions)
    }
}

#[derive(Serialize)]
struct EvaluatedMesh<'a> {
    positions: Vec<Point>,
    normals: Vec<Point>,
    uvs: &'a [Uv],
    triangles: &'a [[u32; 3]],
    material_indices: &'a [u32],
    #[serde(skip)]
    material_colors: &'a [Option<Point>],
    /// The transform turns the mesh into its mirror image.
    #[serde(skip)]
    mirrored: bool,
    #[serde(skip)]
    surfaces: &'a BTreeMap<String, MaterialSurface>,
    materials: &'a [String],
    bounds: Bounds,
}

impl EvaluatedMesh<'_> {
    fn surface(&self, material: usize) -> MaterialSurface {
        self.surfaces
            .get(&self.materials[material])
            .copied()
            .unwrap_or_default()
    }

    fn material_srgb(&self, index: usize) -> Point {
        self.material_colors
            .get(index)
            .copied()
            .flatten()
            .map_or(render::COLORS[index % render::COLORS.len()], |color| {
                color.map(glb::linear_to_srgb)
            })
    }
}

/// Prepared OBJ placement validated before applying a project revision.
pub struct ObjPlacement {
    asset: pool::MeshAsset,
    digest: String,
}

impl ObjPlacement {
    pub(super) fn new(bytes: &[u8]) -> Result<Self, String> {
        let mesh = obj::parse(bytes)?;
        let (digest, asset) = pool::MeshAsset::new(mesh)?;
        Ok(Self { asset, digest })
    }
}

impl Document {
    /// Imports one Wavefront OBJ as a new Sculpt project.
    pub fn from_obj(bytes: &[u8]) -> Result<Self, String> {
        let placement = ObjPlacement::new(bytes)?;
        let mut document = Self::new(1920, 1080)?;
        document.apply_obj(placement)?;
        Ok(document)
    }

    pub(super) fn apply_obj(&mut self, placement: ObjPlacement) -> Result<(), String> {
        if self.sculpt.is_some() {
            return Err("project already contains a Sculpt mesh".into());
        }
        let ObjPlacement { asset, digest } = placement;
        self.sculpt = Some(Sculpt::from_asset(digest.clone(), &asset));
        self.mesh_assets.0.insert(digest, asset);
        Ok(())
    }

    pub(super) fn set_mesh(&mut self, patch: MeshPatch) -> Result<(), String> {
        let sculpt = self.sculpt.as_mut().ok_or("document has no Sculpt mesh")?;
        let asset = self.mesh_assets.get(&sculpt.asset)?;
        sculpt.transform.patch(patch)?;
        sculpt.summary.bounds = asset
            .mesh
            .evaluated_bounds(&sculpt.transform.evaluation(asset.summary.bounds.center()))?;
        Ok(())
    }

    pub(super) fn remove_mesh(&mut self) -> Result<(), String> {
        if self.sculpt_scene.is_some() {
            let id = self
                .active_sculpt_object()
                .ok_or("document has no Sculpt mesh")?
                .to_owned();
            return self.edit_sculpt_scene(scene::SceneEdit {
                operations: vec![scene::SceneOperation::Remove { id }],
            });
        }
        self.sculpt.take().ok_or("document has no Sculpt mesh")?;
        Ok(())
    }

    fn evaluated_mesh(&self) -> Result<EvaluatedMesh<'_>, String> {
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let asset = self.mesh_assets.get(&sculpt.asset)?;
        let mesh = &asset.mesh;
        let evaluation = sculpt.transform.evaluation(asset.summary.bounds.center());
        Ok(EvaluatedMesh {
            positions: mesh
                .positions
                .iter()
                .map(|&point| evaluation.position(point))
                .collect(),
            normals: mesh
                .normals
                .iter()
                .map(|&normal| evaluation.normal(normal))
                .collect(),
            uvs: &mesh.uvs,
            triangles: &mesh.triangles,
            material_indices: &mesh.material_indices,
            material_colors: &sculpt.material_colors,
            mirrored: false,
            surfaces: &sculpt.surfaces,
            materials: &mesh.materials,
            bounds: sculpt.summary.bounds,
        })
    }

    /// Returns evaluated geometry with zero-based triangle and material indices.
    pub fn mesh_json(&self) -> Result<Value, String> {
        self.with_sculpt_evaluation(|document| {
            serde_json::to_value(document.evaluated_mesh()?).map_err(|error| error.to_string())
        })
    }

    /// Exports the mesh as a triangulated Wavefront OBJ.
    pub fn export_obj(&self) -> Result<String, String> {
        self.with_sculpt_evaluation(Self::export_evaluated_obj)
    }

    fn export_evaluated_obj(&self) -> Result<String, String> {
        let mesh = self.evaluated_mesh()?;
        let limit = if mesh.positions.len() > MAX_VERTICES || mesh.triangles.len() > MAX_TRIANGLES {
            density::DENSE_OBJ_EXPORT_MAX_BYTES
        } else {
            OBJ_IMPORT_MAX_BYTES
        };
        let mut output = String::from("# Liris Sculpt\no Mesh\n");
        for [x, y, z] in mesh.positions {
            let _ = writeln!(
                output,
                "v {} {} {}",
                ObjNumber(x),
                ObjNumber(y),
                ObjNumber(z)
            );
            check_obj_size(&output, limit)?;
        }
        for &[u, v] in mesh.uvs {
            let _ = writeln!(output, "vt {} {}", ObjNumber(u), ObjNumber(v));
            check_obj_size(&output, limit)?;
        }
        for [x, y, z] in mesh.normals {
            let _ = writeln!(
                output,
                "vn {} {} {}",
                ObjNumber(x),
                ObjNumber(y),
                ObjNumber(z)
            );
            check_obj_size(&output, limit)?;
        }
        let mut material = None;
        for (&triangle, &index) in mesh.triangles.iter().zip(mesh.material_indices) {
            if material != Some(index) {
                let _ = writeln!(output, "usemtl {}", mesh.materials[index as usize]);
                material = Some(index);
            }
            output.push('f');
            for corner in triangle {
                let i = corner + 1;
                let _ = write!(output, " {i}/{i}/{i}");
            }
            output.push('\n');
            check_obj_size(&output, limit)?;
        }
        Ok(output)
    }
}

struct ObjNumber(f64);

impl fmt::Display for ObjNumber {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 != 0.0 && self.0.abs() < 1e-4 {
            write!(formatter, "{:e}", self.0)
        } else {
            fmt::Display::fmt(&self.0, formatter)
        }
    }
}

fn check_obj_size(output: &str, limit: usize) -> Result<(), String> {
    if output.len() > limit {
        return Err(format!("OBJ export exceeds {limit} bytes"));
    }
    Ok(())
}

fn bounded<const N: usize>(values: [f64; N], cap: f64) -> bool {
    values.into_iter().all(|value| value.abs() <= cap)
}

fn clean_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|axis| a[axis] - b[axis])
}

fn cross([ax, ay, az]: Point, [bx, by, bz]: Point) -> Point {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn normalize(point: Point) -> Option<Point> {
    let magnitude = point.into_iter().map(f64::abs).fold(0.0_f64, f64::max);
    if magnitude == 0.0 || !magnitude.is_finite() {
        return None;
    }
    let scaled = point.map(|value| value / magnitude);
    let length = dot(scaled, scaled).sqrt();
    Some(scaled.map(|value| clean_zero(value / length)))
}

fn vertex_key(position: Point, uv: Uv, normal: Point) -> [u64; 8] {
    let [x, y, z] = position;
    let [u, v] = uv;
    let [nx, ny, nz] = normal;
    [x, y, z, u, v, nx, ny, nz].map(|value| clean_zero(value).to_bits())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SQUARE: &str = "v 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nf 1 2 3 4\n";

    #[test]
    fn obj_uses_relative_indices_and_deterministic_pca() {
        let points = SQUARE.replace("f 1 2 3 4", "f -4 -3 -2 -1");
        let a = Document::from_obj(SQUARE.as_bytes()).unwrap();
        let b = Document::from_obj(points.as_bytes()).unwrap();
        assert_eq!(a.inspect(), b.inspect());
        let mesh = a.mesh_json().unwrap();
        assert_eq!(mesh["triangles"], json!([[0, 1, 2], [0, 2, 3]]));
        assert_eq!(mesh["normals"], json!(vec![[0.0, 0.0, 1.0]; 4]));
        for (actual, expected) in mesh["uvs"].as_array().unwrap().iter().zip([
            [1.0 / 256.0, 0.5],
            [0.5, 1.0 / 256.0],
            [255.0 / 256.0, 0.5],
            [0.5, 255.0 / 256.0],
        ]) {
            for (index, expected) in expected.into_iter().enumerate() {
                assert!((actual[index].as_f64().unwrap() - expected).abs() < 1e-12);
            }
        }
        assert_eq!(a.inspect()["sculpt"]["summary"]["uv_tiles"], json!([1001]));
        let output = a.export_obj().unwrap();
        assert_eq!(
            Document::from_obj(output.as_bytes())
                .unwrap()
                .mesh_json()
                .unwrap(),
            mesh
        );
    }

    #[test]
    fn obj_averages_missing_normals_preserves_seams_and_reports_real_overlap() {
        let doc = Document::from_obj(b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 1 1 -1\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nusemtl front\nf 1/1/1 2/2/1 3/3/1\nusemtl side\nf 2/1 5/2 3/3\n").unwrap();
        let mesh = doc.mesh_json().unwrap();
        assert_eq!(mesh["materials"], json!(["front", "side"]));
        assert_eq!(mesh["positions"].as_array().unwrap().len(), 6);
        assert_eq!(mesh["material_indices"], json!([0, 1]));
        assert_eq!(mesh["normals"][1], mesh["normals"][3]);
        assert_eq!(mesh["normals"][2], mesh["normals"][5]);
        assert!(mesh["normals"][1][0].as_f64().unwrap() > 0.7);
        assert_eq!(doc.inspect()["sculpt"]["summary"]["overlap_ratio"], 1.0);

        // These triangles share an edge and their UV bounding boxes fully overlap.
        let disjoint = SQUARE.replace(
            "f 1 2 3 4",
            "vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf 1/1 2/2 3/3\nf 1/1 3/3 4/4",
        );
        let doc = Document::from_obj(disjoint.as_bytes()).unwrap();
        assert_eq!(doc.inspect()["sculpt"]["summary"]["overlap_ratio"], 0.0);
    }

    #[test]
    fn obj_counts_cross_tile_coverage_and_ignores_exact_upper_edges() {
        let source = SQUARE.replace(
            "f 1 2 3 4",
            "vt 0 0\nvt 2 0\nvt 2 1\nvt 0 1\nf 1/1 2/2 3/3 4/4",
        );
        let doc = Document::from_obj(source.as_bytes()).unwrap();
        let summary = &doc.inspect()["sculpt"]["summary"];
        assert_eq!(summary["uv_tiles"], json!([1001, 1002]));
        assert_eq!(summary["uv_out_of_range"], 2);
        assert_eq!(summary["zero_area_uv_triangles"], 0);
        assert_eq!(summary["overlap_ratio"], 0.0);
    }

    #[test]
    fn obj_rotates_nonplanar_geometry_and_reopens_precise_saved_state() {
        let input = b"v 0.12345678912345678 0 0\nv 2 0 0\nv 2 2 0.5\nv 0 2 0\nf 1 2 3 4\n";
        let mut document = Document::from_obj(input).unwrap();
        let original = document.mesh_json().unwrap();
        document.edit(&[json!({"op":"set_mesh","x":1.234_567_891_234_568,"y":-0.625,"z":0.1,"scale":1.25,"rotate_x":12.3456789123456,"rotate_y":37.521,"rotate_z":-15.17})]).unwrap();
        let evaluated = document.mesh_json().unwrap();
        assert_ne!(evaluated["positions"], original["positions"]);
        assert_ne!(evaluated["normals"], original["normals"]);
        assert_eq!(evaluated["uvs"], original["uvs"]);
        assert_eq!(
            evaluated["bounds"],
            document.inspect()["sculpt"]["summary"]["bounds"]
        );
        let bytes = serde_json::to_vec(&document).unwrap();
        let reopened: Document = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reopened.mesh_json().unwrap(), evaluated);
        assert_eq!(
            reopened.export_obj().unwrap(),
            document.export_obj().unwrap()
        );
        let mut saved: Value = serde_json::from_slice(&bytes).unwrap();
        saved["sculpt"]["summary"]["bounds"]["min"][0] = json!(123.0);
        assert!(serde_json::from_value::<Document>(saved).is_err());
        let mut saved: Value = serde_json::from_slice(&bytes).unwrap();
        saved["mesh_assets"][0]["mesh"] = json!("YWJj");
        assert!(serde_json::from_value::<Document>(saved).is_err());
        let previous = document.inspect();
        assert!(
            document
                .edit(&[
                    json!({"op":"set_mesh","x":2.0}),
                    json!({"op":"set_mesh","scale":0.0})
                ])
                .is_err()
        );
        assert_eq!(document.inspect(), previous);
        assert!(
            document
                .edit(&[json!({"op":"remove_mesh","wrong":1})])
                .is_err()
        );
        assert!(document.edit(&[json!({"op":"set_mesh","x":null})]).is_err());
        assert!(document.edit(&[json!({"op":"set_mesh"})]).is_err());
    }

    #[test]
    fn obj_rejects_invalid_records_indices_and_unbounded_tile_work() {
        for tail in [
            "f 1 2 5",
            "f 1 2 0",
            "f -5 -1 -2",
            "f 1/ 2 3",
            "f 1 1 1",
            "f 1 3 2 4",
            "f 1 2 3 1",
            "v NaN 0 0\nf 1 2 3",
            "l 1 2",
            "vt 0 0\nvt 10 0\nvt 0 1000000\nf 1/1 2/2 3/3",
        ] {
            let source = SQUARE.replace("f 1 2 3 4", tail);
            assert!(Document::from_obj(source.as_bytes()).is_err(), "{source}");
        }
        assert!(Document::from_obj(&vec![b' '; OBJ_IMPORT_MAX_BYTES + 1]).is_err());
        let isolated = SQUARE.replace(
            "f 1 2 3 4",
            "mtllib /definitely-not-present.mtl\nusemtl Gloss white\nf 1 2 3 4",
        );
        assert!(
            Document::from_obj(isolated.as_bytes())
                .unwrap()
                .export_obj()
                .unwrap()
                .contains("usemtl Gloss white\n")
        );
    }
}
