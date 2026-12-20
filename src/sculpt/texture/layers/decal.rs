use serde::{Deserialize, Serialize};

use crate::sculpt::{MAX_COORD, Mesh, Point, Uv, cross, dot, normalize, sub};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

pub const SOURCE_SIDE: u32 = 2048;
pub const SOURCE_PIXELS: u64 = (SOURCE_SIDE as u64) * (SOURCE_SIDE as u64);
pub const TILE_SIDE: u32 = 2048;
const MAX_BOX_VISITS: u64 = 16_777_216;
const MAX_TRIANGLE_TEXEL_PRODUCT: u64 = 536_870_912;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Projector {
    pub center: Point,
    pub normal: Point,
    pub up: Point,
    pub size: [f64; 2],
    pub roll: f64,
    pub depth: f64,
}

#[derive(Clone, Copy)]
struct Basis {
    normal: Point,
    right: Point,
    up: Point,
}

impl Projector {
    fn basis(self) -> Result<Basis, String> {
        if self
            .center
            .into_iter()
            .any(|v| !v.is_finite() || v.abs() > MAX_COORD)
            || self
                .size
                .into_iter()
                .chain([self.depth])
                .any(|v| !(1e-6..=MAX_COORD).contains(&v))
            || !(-360.0..=360.0).contains(&self.roll)
        {
            return Err("invalid decal center, size, depth, or roll".into());
        }
        if self
            .normal
            .into_iter()
            .chain(self.up)
            .any(|v| !v.is_finite())
        {
            return Err("decal normal and up must be finite".into());
        }
        let normal = normalize(self.normal).ok_or("decal normal must be finite and nonzero")?;
        let up = normalize(self.up).ok_or("decal up must be finite and nonzero")?;
        let side = cross(up, normal);
        if dot(side, side) < 1e-12 {
            return Err("decal up must not be parallel to its normal".into());
        }
        let right = normalize(side).ok_or("decal axes must be finite")?;
        let up = cross(normal, right);
        let (sin, cos) = self.roll.to_radians().sin_cos();
        Ok(Basis {
            normal,
            right: std::array::from_fn(|i| right[i] * cos + up[i] * sin),
            up: std::array::from_fn(|i| up[i] * cos - right[i] * sin),
        })
    }

    pub(super) fn validate(self) -> Result<(), String> {
        self.basis().map(|_| ())
    }

    fn map(self, basis: Basis, surface: Point) -> Option<Uv> {
        let point = sub(surface, self.center);
        let u = 0.5 + dot(point, basis.right) / self.size[0];
        let v = 0.5 - dot(point, basis.up) / self.size[1];
        (dot(point, basis.normal).abs() <= self.depth * 0.5
            && (0.0..1.0).contains(&u)
            && (0.0..1.0).contains(&v))
        .then_some([u, v])
    }
}

#[derive(Clone, Copy)]
struct Triangle {
    uv: [Uv; 3],
    position: [Point; 3],
    front: bool,
    area: f64,
}

fn orient(a: Uv, b: Uv, p: Uv) -> f64 {
    // Use one equation for either direction of a shared edge so rounding
    // cannot place a texel center inside both neighboring triangles.
    let forward = a[0] < b[0] || a[0] == b[0] && a[1] <= b[1];
    let (lo, hi, sign) = if forward { (a, b, 1.0) } else { (b, a, -1.0) };
    sign * ((hi[0] - lo[0]) * (p[1] - lo[1]) - (hi[1] - lo[1]) * (p[0] - lo[0]))
}

fn includes_edge(a: Uv, b: Uv) -> bool {
    b[1] < a[1] || b[1] == a[1] && b[0] > a[0]
}

impl Triangle {
    fn new(mesh: &Mesh, ids: [u32; 3], origin: Uv, size: [u32; 2], basis: Basis) -> Option<Self> {
        let position = ids.map(|id| mesh.positions[id as usize]);
        let area_normal = cross(sub(position[1], position[0]), sub(position[2], position[0]));
        let facing = normalize(area_normal)?;
        let uv = ids.map(|id| {
            let [u, v] = mesh.uvs[id as usize];
            [
                (u - origin[0]) * f64::from(size[0]),
                (1.0 - (v - origin[1])) * f64::from(size[1]),
            ]
        });
        let area = orient(uv[0], uv[1], uv[2]);
        if area.abs() <= 1e-12 {
            return None;
        }
        let front = dot(facing, basis.normal) > 1e-9;
        let mut triangle = Self {
            uv,
            position,
            front,
            area: area.abs(),
        };
        if area < 0.0 {
            triangle.uv.swap(1, 2);
            triangle.position.swap(1, 2);
        }
        Some(triangle)
    }

    fn bounds(self, size: [u32; 2]) -> [std::ops::Range<usize>; 2] {
        std::array::from_fn(|axis| {
            let coords = self.uv.map(|p| p[axis] - 0.5);
            let min = coords.into_iter().fold(f64::INFINITY, f64::min);
            let max = coords.into_iter().fold(f64::NEG_INFINITY, f64::max);
            let extent = f64::from(size[axis]);
            min.ceil().clamp(0.0, extent) as usize..(max.floor() + 1.0).clamp(0.0, extent) as usize
        })
    }

    fn surface(self, p: Uv) -> Option<Point> {
        let [a, b, c] = self.uv;
        let weights = [orient(b, c, p), orient(c, a, p), orient(a, b, p)];
        let edges = [(b, c), (c, a), (a, b)];
        if weights
            .into_iter()
            .zip(edges)
            .any(|(w, (a, b))| w < 0.0 || w == 0.0 && !includes_edge(a, b))
        {
            return None;
        }
        Some(std::array::from_fn(|axis| {
            (self.position[0][axis] * weights[0]
                + self.position[1][axis] * weights[1]
                + self.position[2][axis] * weights[2])
                / self.area
        }))
    }
}

fn sample(source: &[u8], size: [u32; 2], [u, v]: Uv) -> [u8; 4] {
    let axis = |value: f64, extent: u32| {
        let coordinate = (value * f64::from(extent) - 0.5).clamp(0.0, f64::from(extent - 1));
        let i = coordinate.floor() as usize;
        [
            (i, 1.0 - coordinate.fract()),
            ((i + 1).min(extent as usize - 1), coordinate.fract()),
        ]
    };
    let mut premultiplied = [0.0; 4];
    for (y, wy) in axis(v, size[1]) {
        for (x, wx) in axis(u, size[0]) {
            let pixel = &source[(y * size[0] as usize + x) * 4..][..4];
            let weight = wx * wy * f64::from(pixel[3]);
            for i in 0..3 {
                premultiplied[i] += weight * f64::from(pixel[i]);
            }
            premultiplied[3] += weight;
        }
    }
    let alpha = premultiplied[3].round() as u8;
    if alpha == 0 {
        return [0; 4];
    }
    [
        (premultiplied[0] / premultiplied[3]).round() as u8,
        (premultiplied[1] / premultiplied[3]).round() as u8,
        (premultiplied[2] / premultiplied[3]).round() as u8,
        alpha,
    ]
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct ProjectionReport {
    pub(super) sampled_texels: usize,
    pub(super) painted_texels: usize,
    pub(super) skipped_degenerate: usize,
}

struct ProjectionPlan {
    material: usize,
    size: [u32; 2],
    basis: Basis,
    origin: Uv,
    texels: u64,
    skipped_degenerate: usize,
    projector: Projector,
}

/// Validate and charge projected geometry before allocating a layer or owner map.
fn preflight(
    mesh: &Mesh,
    material: usize,
    tile: u32,
    size: [u32; 2],
    projector: Projector,
    work: &mut u64,
) -> Result<ProjectionPlan, String> {
    if size.into_iter().any(|side| side == 0 || side > TILE_SIDE) {
        return Err("decal destination exceeds its image bounds".into());
    }
    let basis = projector.basis()?;
    let texels = u64::from(size[0]) * u64::from(size[1]);
    let tile = tile.checked_sub(1001).ok_or("invalid decal UV tile")?;
    let origin = [f64::from(tile % 10), f64::from(tile / 10)];
    let target_faces = || {
        mesh.triangles
            .iter()
            .copied()
            .zip(mesh.material_indices.iter().copied())
            .filter(|(_, index)| *index as usize == material)
    };
    let mut accounted = 0;
    let mut relevant = 0;
    let mut skipped_degenerate = 0;
    for (ids, _) in target_faces() {
        let Some(triangle) = Triangle::new(mesh, ids, origin, size, basis) else {
            skipped_degenerate += 1;
            continue;
        };
        let [x, y] = triangle.bounds(size);
        let visits = x.len() as u64 * y.len() as u64;
        if visits == 0 {
            continue;
        }
        relevant += 1;
        accounted += visits;
        if accounted > MAX_BOX_VISITS || texels * relevant > MAX_TRIANGLE_TEXEL_PRODUCT {
            return Err("decal exceeds the bounded triangle and texel work; use a smaller tile or simpler mesh".into());
        }
    }
    if relevant == 0 {
        return Err("decal has no nondegenerate target triangles in this UV tile".into());
    }
    super::charge(work, texels + accounted + mesh.triangles.len() as u64)?;
    Ok(ProjectionPlan {
        material,
        size,
        basis,
        origin,
        texels,
        skipped_degenerate,
        projector,
    })
}

fn rasterize(
    mesh: &Mesh,
    plan: ProjectionPlan,
    source_size: [u32; 2],
    source: &[u8],
) -> Result<(Vec<u8>, ProjectionReport), String> {
    if source_size
        .into_iter()
        .any(|side| side == 0 || side > SOURCE_SIDE)
        || source.len() as u64 != u64::from(source_size[0]) * u64::from(source_size[1]) * 4
    {
        return Err("decal source exceeds its image bounds".into());
    }
    let ProjectionPlan {
        material,
        size,
        basis,
        origin,
        texels,
        skipped_degenerate,
        projector,
    } = plan;
    let mut owners = vec![false; texels as usize];
    let mut pixels = vec![0; 4 * texels as usize];
    let mut report = ProjectionReport {
        sampled_texels: 0,
        painted_texels: 0,
        skipped_degenerate,
    };
    for (ids, material_index) in mesh
        .triangles
        .iter()
        .copied()
        .zip(mesh.material_indices.iter().copied())
    {
        if material_index as usize != material {
            continue;
        }
        let Some(triangle) = Triangle::new(mesh, ids, origin, size, basis) else {
            continue;
        };
        let [xs, ys] = triangle.bounds(size);
        for y in ys {
            for x in xs.clone() {
                let Some(point) = triangle.surface([x as f64 + 0.5, y as f64 + 0.5]) else {
                    continue;
                };
                let index = y * size[0] as usize + x;
                let rgba = if triangle.front {
                    projector
                        .map(basis, point)
                        .map_or([0; 4], |uv| sample(source, source_size, uv))
                } else {
                    [0; 4]
                };
                let out = &mut pixels[index * 4..][..4];
                if owners[index] {
                    if out[3] != 0 || rgba[3] != 0 {
                        return Err("overlapping UV faces would share decal texels; use a non-overlapping UV layout".into());
                    }
                    continue;
                }
                owners[index] = true;
                report.sampled_texels += 1;
                if rgba[3] != 0 {
                    report.painted_texels += 1;
                    out.copy_from_slice(&rgba);
                }
            }
        }
    }
    if report.sampled_texels == 0 {
        return Err("decal target triangles cover no sampled UV texel centers".into());
    }
    Ok((pixels, report))
}

#[cfg(test)]
fn project(
    mesh: &Mesh,
    tile: u32,
    size: [u32; 2],
    source_size: [u32; 2],
    source: &[u8],
    projector: Projector,
    work: &mut u64,
) -> Result<(Vec<u8>, ProjectionReport), String> {
    rasterize(
        mesh,
        preflight(mesh, 0, tile, size, projector, work)?,
        source_size,
        source,
    )
}

use super::{Layer, decal_source_pixels, layer_index, stack_assets, validate_new};
use crate::{
    Document,
    raster::{
        decode_texture_png, digest, encode_image, normalize_texture_png_checked, pixel_count,
        valid_digest,
    },
};
pub const DECAL_SOURCE_MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    asset: String,
    width: u32,
    height: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::sculpt::texture) struct Decal {
    source: Source,
    mesh: String,
    projector: Projector,
}

impl Decal {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.projector.validate()?;
        if !valid_digest(&self.source.asset)
            || !valid_digest(&self.mesh)
            || !(1..=SOURCE_SIDE).contains(&self.source.width)
            || !(1..=SOURCE_SIDE).contains(&self.source.height)
        {
            return Err("invalid Sculpt decal source or base mesh".into());
        }
        Ok(())
    }

    pub(super) fn source_pixels(&self) -> u64 {
        pixel_count(self.source.width, self.source.height)
    }

    pub(in crate::sculpt::texture) fn source_reference(&self) -> (&str, u32, u32) {
        (&self.source.asset, self.source.width, self.source.height)
    }

    pub(in crate::sculpt::texture) fn mesh(&self) -> &str {
        &self.mesh
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextureDecalEdit {
    material: String,
    tile: u32,
    layer: String,
    action: Action,
    #[serde(default, deserialize_with = "crate::present")]
    projector: Option<Projector>,
    #[serde(default, deserialize_with = "crate::present")]
    source_png: Option<String>,
    #[serde(default, deserialize_with = "crate::present")]
    name: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Add,
    Set,
    Remove,
}

fn source_bytes(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.len() > DECAL_SOURCE_MAX_BYTES.div_ceil(3) * 4 {
        return Err("embedded decal PNG exceeds 8 MiB".into());
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "Invalid embedded decal PNG bytes")?;
    if bytes.len() > DECAL_SOURCE_MAX_BYTES {
        return Err("embedded decal PNG exceeds 8 MiB".into());
    }
    Ok(bytes)
}

impl Document {
    pub(crate) fn validate_texture_decal_dependencies(&self) -> Result<(), String> {
        for sculpt in self
            .sculpt
            .iter()
            .chain(self.sculpt_scene.iter().flat_map(|scene| scene.parked()))
        {
            sculpt.validate_decal_dependencies()?;
        }
        Ok(())
    }

    pub(crate) fn edit_texture_decal(
        &mut self,
        edit: TextureDecalEdit,
        work: &mut u64,
    ) -> Result<Option<ProjectionReport>, String> {
        let index = self.texture_slot_index(&edit.material, edit.tile)?;
        let sculpt = self.sculpt.as_ref().expect("texture slot");
        let texture = &sculpt.textures[index];
        let mut stack = texture.stack();
        if matches!(edit.action, Action::Remove) {
            if edit.projector.is_some() || edit.source_png.is_some() || edit.name.is_some() {
                return Err("remove decal accepts only material, tile and layer".into());
            }
            if stack[layer_index(&stack, &edit.layer)?].decal.is_none() {
                return Err("selected texture layer is not a decal".into());
            }
            self.remove_texture_layer(&edit.material, edit.tile, &edit.layer, work)?;
            return Ok(None);
        }
        if !sculpt.modifiers.is_empty() || sculpt.rig.is_some() || sculpt.organic.is_some() {
            return Err("decal projection requires an unmodified base mesh without a rig".into());
        }
        let material = sculpt
            .summary
            .materials
            .iter()
            .position(|name| name == &edit.material)
            .ok_or("unknown decal target material")?;
        let (layer, old_source) = match edit.action {
            Action::Add => {
                let name = edit.name.clone().unwrap_or_else(|| edit.layer.clone());
                validate_new(&stack, &edit.layer, &name)?;
                if edit.projector.is_none() || edit.source_png.is_none() {
                    return Err("adding a decal requires a projector and source PNG".into());
                }
                stack.push(Layer::new(edit.layer.clone(), name, texture.asset.clone()));
                (stack.len() - 1, None)
            }
            Action::Set => {
                let layer = layer_index(&stack, &edit.layer)?;
                let old = stack[layer]
                    .decal
                    .as_ref()
                    .ok_or("selected texture layer is not a decal")?;
                if old.mesh != sculpt.asset {
                    return Err("the decal base mesh changed".into());
                }
                if edit.projector.is_none() && edit.source_png.is_none() && edit.name.is_none() {
                    return Err("set decal requires a projector, source PNG or name".into());
                }
                (layer, Some(old.clone()))
            }
            Action::Remove => unreachable!(),
        };
        let projector = edit
            .projector
            .or_else(|| old_source.as_ref().map(|decal| decal.projector))
            .ok_or("missing decal projector")?;
        projector.validate()?;
        if let Some(name) = edit.name {
            stack[layer].name = name;
        }
        stack[layer].validate()?;
        let old_pixels = old_source.as_ref().map_or(0, Decal::source_pixels);
        let other_sources = decal_source_pixels(&stack) - old_pixels;
        let destination = [texture.width, texture.height];
        if destination.into_iter().any(|side| side > TILE_SIDE) {
            return Err(
                "decal projection requires a destination of at most 2048 pixels per side".into(),
            );
        }
        // A projected layer is counted in the stack before the source PNG is
        // decoded, with its source dimensions checked during PNG preflight.
        let assets = stack_assets(&stack);
        let mesh = &self.mesh_assets.get(&sculpt.asset)?.mesh;
        let plan = preflight(mesh, material, edit.tile, destination, projector, work)?;
        let budget = |w: u32, h: u32| {
            if w > SOURCE_SIDE || h > SOURCE_SIDE || pixel_count(w, h) > SOURCE_PIXELS {
                return Err(
                    "decal PNG must fit within 2048 pixels per side and 4 megapixels".into(),
                );
            }
            sculpt.check_stack_budget(index, assets, other_sources + pixel_count(w, h))
        };
        let prepared = edit
            .source_png
            .as_deref()
            .map(|value| normalize_texture_png_checked(&source_bytes(value)?, budget))
            .transpose()?;
        let source = match &prepared {
            Some(image) => Source {
                asset: digest(&image.png),
                width: image.width,
                height: image.height,
            },
            None => old_source.ok_or("missing decal source")?.source,
        };
        budget(source.width, source.height)?;
        let png = prepared
            .as_ref()
            .or_else(|| self.assets.image(&source.asset))
            .ok_or("missing embedded decal source")?;
        let rgba = decode_texture_png(&png.png)?;
        super::charge(work, pixel_count(source.width, source.height))?;
        let (pixels, report) = rasterize(mesh, plan, [source.width, source.height], &rgba)?;
        let rendered = encode_image(destination[0], destination[1], pixels)?;
        let baked = digest(&rendered.png);
        let decal = Decal {
            source,
            mesh: sculpt.asset.clone(),
            projector,
        };
        if let Some(source) = prepared {
            self.assets.insert(decal.source.asset.clone(), source);
        }
        self.assets.insert(baked.clone(), rendered);
        stack[layer].asset = baked;
        stack[layer].decal = Some(decal);
        self.publish_stack(index, stack, work)?;
        Ok(Some(report))
    }

    pub(crate) fn sculpt_decal_base_bounds(&self) -> Option<Value> {
        let sculpt = self.sculpt.as_ref()?;
        let asset = self.mesh_assets.get(&sculpt.asset).ok()?;
        Some(json!(asset.summary.bounds))
    }

    /// Lists editable decals for the active Sculpt mesh.
    pub fn sculpt_texture_decals(&self) -> Result<Value, String> {
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let decals: Vec<_> = sculpt.textures.iter().flat_map(|texture| {
            texture.layers.iter().flatten().filter_map(|layer| {
                layer.decal.as_ref().map(|decal| json!({
                    "layer":layer.id,"name":layer.name,"material":texture.material,"tile":texture.tile,
                    "source":decal.source,"projector":decal.projector,"mesh":decal.mesh,"asset":layer.asset,
                    "visible":layer.visible,"opacity":layer.opacity,"mask":layer.mask,
                }))
            })
        }).collect();
        Ok(json!({"decals":decals}))
    }

    /// Evaluates the same edit as applying it, returning the isolated draft and affected UV slot.
    pub fn preview_sculpt_texture_decal(
        &self,
        edit: Value,
    ) -> Result<(Self, String, u32, Value), String> {
        let edit: TextureDecalEdit =
            serde_json::from_value(edit).map_err(|error| error.to_string())?;
        let material = edit.material.clone();
        let tile = edit.tile;
        let mut candidate = self.clone();
        let mut work = 0;
        let report = candidate.edit_texture_decal(edit, &mut work)?;
        Ok((candidate, material, tile, json!(report)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane() -> Mesh {
        Mesh {
            positions: vec![
                [-1.0, -1.0, 0.0],
                [1.0, -1.0, 0.0],
                [1.0, 1.0, 0.0],
                [-1.0, 1.0, 0.0],
            ],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            material_indices: vec![0, 0],
            materials: vec!["Enamel".into()],
            uv_generated: false,
        }
    }

    fn projector() -> Projector {
        Projector {
            center: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            up: [0.0, 1.0, 0.0],
            size: [1.0, 1.0],
            roll: 0.0,
            depth: 0.2,
        }
    }

    fn at(pixels: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
        &pixels[(y * width + x) * 4..][..4]
    }

    #[test]
    fn planar_decal_rasterizes_original_uvs_with_oriented_alpha_and_deterministic_motion() {
        let mesh = plane();
        let red = [240, 20, 30, 255];
        let blue = [20, 40, 240, 128];
        let image = [red, blue].concat();
        let mut work = 0;
        let (a, first) = project(
            &mesh,
            1001,
            [16, 12],
            [1, 2],
            &image,
            projector(),
            &mut work,
        )
        .unwrap();
        assert_eq!(first.sampled_texels, 16 * 12);
        assert_eq!(first.painted_texels, 8 * 6);
        assert_eq!(at(&a, 16, 7, 3), red);
        assert_eq!(at(&a, 16, 7, 8), blue);
        assert_eq!(at(&a, 16, 3, 5), [0; 4]);
        let balanced = sample(&[240, 20, 30, 255, 0, 240, 0, 0], [2, 1], [0.5, 0.5]);
        assert_eq!(balanced, [240, 20, 30, 128]);
        let shifted = Projector {
            center: [0.5, 0.0, 0.0],
            roll: 90.0,
            ..projector()
        };
        let mut work = 0;
        let (b, _) = project(&mesh, 1001, [16, 12], [1, 2], &image, shifted, &mut work).unwrap();
        assert_eq!(at(&b, 16, 14, 6), blue);
        assert_eq!(at(&b, 16, 8, 6), red);
        assert_eq!(at(&b, 16, 7, 6), [0; 4]);
        let mut work = 0;
        assert_eq!(
            project(&mesh, 1001, [16, 12], [1, 2], &image, shifted, &mut work)
                .unwrap()
                .0,
            b
        );
        assert_eq!(mesh.uvs, plane().uvs);
    }

    #[test]
    fn planar_decal_rejects_affected_uv_overlap_and_obeys_front_depth_and_slot() {
        let mut mesh = plane();
        let p = projector();
        let tint = [190, 128, 45, 255];
        // No projection reaches the rear triangle, but sharing its texels
        // would still make the baked artwork appear there.
        mesh.positions
            .extend([[-1.0, -1.0, 0.9], [1.0, -1.0, 0.9], [1.0, 1.0, 0.9]]);
        mesh.uvs.extend([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]);
        mesh.triangles.push([4, 5, 6]);
        mesh.material_indices.push(0);
        let mut work = 0;
        assert!(
            project(&mesh, 1001, [20, 20], [1, 1], &tint, p, &mut work)
                .err()
                .unwrap()
                .contains("overlapping UV")
        );
        mesh.material_indices[2] = 1;
        assert!(project(&mesh, 1001, [20, 20], [1, 1], &tint, p, &mut 0).is_ok());
        let back = Projector {
            normal: [0.0, 0.0, -1.0],
            ..p
        };
        assert_eq!(
            project(&mesh, 1001, [20, 20], [1, 1], &tint, back, &mut 0)
                .unwrap()
                .1
                .painted_texels,
            0
        );
        let distant = Projector {
            center: [0.0, 0.0, 0.25],
            ..p
        };
        assert_eq!(
            project(&mesh, 1001, [20, 20], [1, 1], &tint, distant, &mut 0)
                .unwrap()
                .1
                .painted_texels,
            0
        );
        assert!(project(&mesh, 1002, [20, 20], [1, 1], &tint, p, &mut 0).is_err());
        for uv in &mut mesh.uvs {
            uv[0] += 1.0;
        }
        assert!(project(&mesh, 1002, [20, 20], [1, 1], &tint, p, &mut 0).is_ok());
        assert!(project(&mesh, 1001, [20, 20], [1, 1], &tint, p, &mut 0).is_err());
    }

    #[test]
    fn planar_decal_refuses_bad_basis_and_bounds_work_before_output() {
        let mut mesh = plane();
        let tint = [200, 140, 80, 220];
        for normal in [[0.0; 3], [0.0, 1.0, 0.0], [f64::NAN, 1.0, 0.0]] {
            let p = Projector {
                normal,
                ..projector()
            };
            assert!(project(&mesh, 1001, [16, 16], [1, 1], &tint, p, &mut 0).is_err());
        }
        mesh.triangles = vec![[0, 1, 2]; 140];
        mesh.material_indices = vec![0; 140];
        let mut work = 0;
        assert!(
            project(
                &mesh,
                1001,
                [2048, 2048],
                [1, 1],
                &tint,
                projector(),
                &mut work
            )
            .err()
            .unwrap()
            .contains("texel work")
        );
        assert_eq!(work, 0);
        mesh.triangles = vec![[0, 0, 0]];
        mesh.material_indices = vec![0];
        assert!(
            project(&mesh, 1001, [16, 16], [1, 1], &tint, projector(), &mut 0)
                .err()
                .unwrap()
                .contains("nondegenerate")
        );
    }
}

#[cfg(test)]
mod document_tests {
    use super::*;

    #[test]
    fn decal_edit_retains_source_across_reprojection_and_guards_uv_replacement() {
        let mut doc = Document::from_obj(
            b"o Box\nusemtl Enamel\nv -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/4/1\n",
        )
        .unwrap();
        doc.edit(&[
            json!({"op":"create_texture","material":"Enamel","tile":1001,
            "width":24,"height":20,"background":"#335874"}),
        ])
        .unwrap();
        let source = encode_image(2, 1, vec![235, 144, 50, 255, 27, 184, 94, 128]).unwrap();
        let mut edit = json!({"action":"add","layer":"stamp","material":"Enamel","tile":1001,
            "source_png":STANDARD.encode(&*source.png),
            "projector":{"center":[-0.4,0.0,0.0],"normal":[0.0,0.0,1.0],"up":[0.0,1.0,0.0],
            "size":[0.5,0.8],"roll":0.0,"depth":0.2}});
        let previous = doc.texture_png("Enamel", 1001).unwrap().to_vec();
        let (preview, material, tile, report) =
            doc.preview_sculpt_texture_decal(edit.clone()).unwrap();
        assert_eq!(report["skipped_degenerate"], 0);
        assert_eq!(doc.texture_png("Enamel", 1001).unwrap(), previous);
        doc.edit(&[json!({"op":"edit_texture_decal","edit":edit})])
            .unwrap();
        assert_eq!(
            doc.texture_png("Enamel", 1001).unwrap(),
            preview.texture_png(&material, tile).unwrap()
        );
        doc.edit(&[json!({"op":"add_texture_mask","layer":"stamp","material":"Enamel","tile":1001,"background":"white"})])
            .unwrap();
        let original = doc.sculpt_texture_decals().unwrap()["decals"][0].clone();
        edit["action"] = json!("set");
        edit["projector"]["center"] = json!([0.4, 0.1, 0.0]);
        edit["projector"]["roll"] = json!(34.0);
        edit.as_object_mut().unwrap().remove("source_png");
        doc.edit(&[json!({"op":"edit_texture_decal","edit":edit})])
            .unwrap();
        let moved = doc.sculpt_texture_decals().unwrap()["decals"][0].clone();
        assert_eq!(original["source"], moved["source"]);
        assert_eq!(original["mask"], moved["mask"]);
        assert_ne!(original["asset"], moved["asset"]);

        let object = doc.active_sculpt_object().unwrap().to_owned();
        let old_mesh = moved["mesh"].as_str().unwrap();
        let mut updated = doc.mesh_assets.get(old_mesh).unwrap().mesh.as_ref().clone();
        updated.uvs[0][0] = 0.04;
        let error = doc
            .replace_sculpt_object_mesh(&object, old_mesh, updated)
            .unwrap_err();
        assert!(error.contains("mesh or its UVs"));
        assert_eq!(moved, doc.sculpt_texture_decals().unwrap()["decals"][0]);
    }
}
