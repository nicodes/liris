use std::collections::{HashMap, HashSet};

use super::super::{
    Document, MAX_COORD, MAX_MATERIALS, MAX_TRIANGLES, MAX_UV, MAX_VERTICES, Mesh, ObjPlacement,
    Point, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_PIXELS, TexturePlacement, bounded, cross,
    is_valid_sculpt_material_name, normalize, pool::MeshAsset, sub, vertex_key,
};
use super::srgb_to_linear;
use crate::raster::{
    Image, decode_linear_texture_png, decode_texture_png, encode_image,
    normalize_texture_png_checked,
};

use super::read::{Accessor, Root, TextureInfo};

/// Fully validated mesh placement with its normalized color and scalar textures.
pub struct GlbPlacement {
    mesh: ObjPlacement,
    textures: Vec<TexturePlacement>,
    colors: Vec<Option<Point>>,
}

pub(super) struct Rows<'a> {
    data: &'a [u8],
    stride: usize,
    pub(super) count: usize,
    size: usize,
    pub(super) component: u32,
}

impl<'a> Rows<'a> {
    pub(super) fn new(
        root: &Root,
        bin: &'a [u8],
        index: usize,
        kind: &str,
        components: usize,
        limit: usize,
    ) -> Result<Self, String> {
        let item = root
            .accessors
            .get(index)
            .ok_or("invalid GLB accessor index")?;
        let view = root
            .buffer_views
            .get(item.buffer_view)
            .ok_or("invalid GLB accessor bufferView")?;
        let data = view.range(bin)?;
        let component_size = match item.component_type {
            5121 => 1,
            5123 => 2,
            5125 | 5126 => 4,
            _ => return Err("unsupported GLB accessor component type".into()),
        };
        let size = component_size * components;
        let stride = view.byte_stride.unwrap_or(size);
        if item.kind != kind
            || item.count == 0
            || item.count > limit
            || stride < size
            || !stride.is_multiple_of(component_size)
            || !item.byte_offset.is_multiple_of(component_size)
            || (kind == "SCALAR" && view.byte_stride.is_some())
        {
            return Err("invalid GLB accessor layout or count".into());
        }
        let end = item
            .count
            .checked_sub(1)
            .and_then(|count| count.checked_mul(stride))
            .and_then(|bytes| bytes.checked_add(size))
            .and_then(|bytes| bytes.checked_add(item.byte_offset))
            .ok_or("oversized GLB accessor")?;
        let data = data
            .get(item.byte_offset..end)
            .ok_or("GLB accessor exceeds its bufferView")?;
        Ok(Self {
            data,
            stride,
            count: item.count,
            size,
            component: item.component_type,
        })
    }

    fn row(&self, index: usize) -> &[u8] {
        let offset = index * self.stride;
        &self.data[offset..offset + self.size]
    }

    pub(super) fn floating<const N: usize>(&self, index: usize) -> [f64; N] {
        let floats = self.row(index);
        std::array::from_fn(|i| {
            f64::from(f32::from_le_bytes(
                floats[i * 4..i * 4 + 4]
                    .try_into()
                    .expect("float component"),
            ))
        })
    }

    fn integer(&self, index: usize, axis: usize) -> u32 {
        let data = self.row(index);
        match self.component {
            5121 => u32::from(data[axis]),
            5123 => u32::from(u16::from_le_bytes(
                data[axis * 2..axis * 2 + 2]
                    .try_into()
                    .expect("short component"),
            )),
            5125 => u32::from_le_bytes(data.try_into().expect("index component")),
            _ => unreachable!("validated integer accessor"),
        }
    }
}

fn accessor(root: &Root, index: usize) -> Result<&Accessor, String> {
    root.accessors
        .get(index)
        .ok_or_else(|| "invalid GLB accessor index".into())
}

fn validate_scene(root: &Root) -> Result<(), String> {
    if !root.animations.is_empty() {
        return Err("Animated GLB requires import-animated-scene-glb to preserve motion".into());
    }
    if root.scene != 0
        || root.scenes.len() != 1
        || root.scenes[0].nodes != [0]
        || root.nodes.len() != 1
        || root.meshes.len() != 1
    {
        return Err("GLB requires one scene with one static mesh node".into());
    }
    let node = &root.nodes[0];
    if node.mesh != Some(0)
        || !node.children.is_empty()
        || node.translation.is_some_and(|v| v != [0.0; 3])
        || node.rotation.is_some_and(|v| v != [0.0, 0.0, 0.0, 1.0])
        || node.scale.is_some_and(|v| v != [1.0; 3])
        || node.matrix.is_some_and(|v| {
            v != [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]
        })
        || (node.matrix.is_some()
            && (node.translation.is_some() || node.rotation.is_some() || node.scale.is_some()))
    {
        return Err("GLB mesh node must have an identity transform and no children".into());
    }
    if root.meshes[0].primitives.is_empty()
        || root.meshes[0].primitives.len() > MAX_MATERIALS
        || root.materials.len() > MAX_MATERIALS
        || root.textures.len() > MAX_MATERIALS
        || root.images.len() > MAX_MATERIALS
        || root.samplers.len() > MAX_MATERIALS
        || root.accessors.len() > MAX_MATERIALS * 4
        || root.buffer_views.len() > MAX_MATERIALS * 6
    {
        return Err("GLB exceeds Sculpt mesh or material limits".into());
    }
    Ok(())
}

struct Geometry {
    mesh: Mesh,
    colors: Vec<Option<Point>>,
    textures: Vec<TexturePlacement>,
    texture_pixels: u64,
    vertex_work: usize,
    vertices: HashMap<([u64; 8], u32), u32>,
}

impl Geometry {
    fn new() -> Self {
        Self {
            mesh: Mesh {
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                triangles: Vec::new(),
                material_indices: Vec::new(),
                materials: Vec::new(),
                uv_generated: false,
            },
            colors: Vec::new(),
            textures: Vec::new(),
            texture_pixels: 0,
            vertex_work: 0,
            vertices: HashMap::new(),
        }
    }

    fn primitive(
        &mut self,
        root: &Root,
        bin: &[u8],
        primitive: &super::read::Primitive,
        material: u32,
        textured: bool,
    ) -> Result<(), String> {
        if primitive.mode.unwrap_or(4) != 4 {
            return Err("GLB supports TRIANGLES primitives only".into());
        }
        let attrs = &primitive.attributes;
        let limit = MAX_VERTICES;
        let pos = Rows::new(root, bin, attrs.position, "VEC3", 3, limit)?;
        let normal = Rows::new(root, bin, attrs.normal, "VEC3", 3, limit)?;
        let uv = Rows::new(root, bin, attrs.uv, "VEC2", 2, limit)?;
        let uv_desc = accessor(root, attrs.uv)?;
        if pos.component != 5126
            || normal.component != 5126
            || accessor(root, attrs.position)?.normalized
            || accessor(root, attrs.normal)?.normalized
            || pos.count != normal.count
            || pos.count != uv.count
            || !matches!(
                (uv.component, uv_desc.normalized),
                (5126, false) | (5121 | 5123, true)
            )
        {
            return Err(
                "GLB requires float positions/normals and float or normalized unsigned UV0".into(),
            );
        }
        let rows = primitive
            .indices
            .map(|index| {
                Rows::new(
                    root,
                    bin,
                    index,
                    "SCALAR",
                    1,
                    (MAX_TRIANGLES - self.mesh.triangles.len()) * 3,
                )
            })
            .transpose()?;
        if let (Some(index), Some(rows)) = (primitive.indices, &rows)
            && (!matches!(rows.component, 5121 | 5123 | 5125) || accessor(root, index)?.normalized)
        {
            return Err("invalid GLB triangle index accessor".into());
        }
        let count = rows.as_ref().map_or(pos.count, |rows| rows.count);
        if !count.is_multiple_of(3) || count / 3 > MAX_TRIANGLES - self.mesh.triangles.len() {
            return Err("GLB triangle index count is invalid or too large".into());
        }
        self.vertex_work += pos.count;
        if self.vertex_work > MAX_VERTICES * 4 {
            return Err("GLB exceeds the input vertex work limit".into());
        }
        let mut vertices = Vec::with_capacity(pos.count);
        for index in 0..pos.count {
            let point = pos.floating::<3>(index);
            let normal = normal.floating::<3>(index);
            if !bounded(point, MAX_COORD) || !bounded(normal, MAX_COORD) {
                return Err("GLB positions or normals exceed the finite coordinate limit".into());
            }
            let normal = normalize(normal).ok_or("GLB has a zero vertex normal")?;
            let [u, v] = if uv.component == 5126 {
                uv.floating::<2>(index)
            } else {
                let max = if uv.component == 5121 { 255.0 } else { 65535.0 };
                [
                    f64::from(uv.integer(index, 0)) / max,
                    f64::from(uv.integer(index, 1)) / max,
                ]
            };
            if ![u, v, 1.0 - v].iter().all(|x| x.abs() <= MAX_UV)
                || (textured && ![u, v].iter().all(|x| (0.0..=1.0).contains(x)))
            {
                return Err(
                    "GLB texture UV0 must use finite coordinates in the single 0–1 atlas tile"
                        .into(),
                );
            }
            vertices.push((point, [u, 1.0 - v], normal));
        }
        for index in (0..count).step_by(3) {
            let corners = [index, index + 1, index + 2]
                .map(|i| rows.as_ref().map_or(i, |rows| rows.integer(i, 0) as usize));
            if let Some(rows) = &rows {
                let restart = match rows.component {
                    5121 => u8::MAX as usize,
                    5123 => u16::MAX as usize,
                    _ => u32::MAX as usize,
                };
                if corners.contains(&restart) {
                    return Err("GLB primitive restart indices are unsupported".into());
                }
            }
            if corners.iter().any(|&corner| corner >= pos.count) {
                return Err("GLB triangle index exceeds vertex count".into());
            }
            let [a, b, c] = corners.map(|corner| vertices[corner].0);
            if normalize(cross(sub(b, a), sub(c, a))).is_none() {
                return Err("GLB contains a collapsed triangle".into());
            }
            let mut canonical = [0; 3];
            for (index, corner) in corners.into_iter().enumerate() {
                let (point, uv, normal) = vertices[corner];
                let key = (vertex_key(point, uv, normal), material);
                let vertex = match self.vertices.entry(key) {
                    std::collections::hash_map::Entry::Occupied(slot) => *slot.get(),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        if self.mesh.positions.len() == MAX_VERTICES {
                            return Err("GLB exceeds the Sculpt vertex limit".into());
                        }
                        let vertex = self.mesh.positions.len() as u32;
                        self.mesh.positions.push(point);
                        self.mesh.normals.push(normal);
                        self.mesh.uvs.push(uv);
                        *slot.insert(vertex)
                    }
                };
                canonical[index] = vertex;
            }
            self.mesh.triangles.push(canonical);
            self.mesh.material_indices.push(material);
        }
        Ok(())
    }

    fn material(
        &mut self,
        root: &Root,
        bin: &[u8],
        index: Option<usize>,
        names: &mut HashSet<String>,
    ) -> Result<(u32, bool), String> {
        let default = super::read::Material::default();
        let material = match index {
            Some(i) => root.materials.get(i).ok_or("invalid GLB material index")?,
            None => &default,
        };
        if material
            .alpha_mode
            .as_deref()
            .is_some_and(|mode| mode != "OPAQUE")
        {
            return Err("GLB alpha modes MASK and BLEND are unsupported".into());
        }
        let name = material.name.clone().unwrap_or_else(|| {
            index.map_or_else(
                || "Default".into(),
                |index| format!("Material {}", index + 1),
            )
        });
        if !is_valid_sculpt_material_name(&name) || !names.insert(name.clone()) {
            return Err(format!("invalid or duplicate GLB material name {name:?}"));
        }
        let pbr = &material.pbr_metallic_roughness;
        let [r, g, b, a] = pbr.base_color_factor.unwrap_or([1.0; 4]);
        if ![r, g, b, a].iter().all(|c| (0.0..=1.0).contains(c)) {
            return Err("GLB baseColorFactor must be in 0..=1".into());
        }
        let factor = [r, g, b];
        let textured = pbr.base_color_texture.is_some() || pbr.metallic_roughness_texture.is_some();
        if textured {
            if self.textures.len() == SCULPT_TEXTURE_MAX_COUNT {
                return Err("GLB exceeds the Sculpt texture count limit".into());
            }
            let base = pbr
                .base_color_texture
                .as_ref()
                .map(|assignment| texture_png(root, bin, assignment, "base color"))
                .transpose()?;
            let packed = pbr
                .metallic_roughness_texture
                .as_ref()
                .map(|assignment| texture_png(root, bin, assignment, "metallic-roughness"))
                .transpose()?;
            let base = base
                .map(|bytes| {
                    normalize_texture_png_checked(bytes, |w, h| {
                        self.charge_texture(w, h, if packed.is_some() { 4 } else { 1 })
                    })
                })
                .transpose()?;
            let placement = if let Some(packed) = packed {
                let (width, height, pixels) = decode_linear_texture_png(packed, |w, h| {
                    if base
                        .as_ref()
                        .is_some_and(|image| (image.width, image.height) != (w, h))
                    {
                        return Err(
                            "GLB base color and metallic-roughness texture dimensions must match"
                                .into(),
                        );
                    }
                    if base.is_none() {
                        self.charge_texture(w, h, 4)?;
                    }
                    Ok(())
                })?;
                let factors = pbr.factors()?;
                let pack = |index: usize| -> Result<Image, String> {
                    let mut data = Vec::with_capacity(pixels.len());
                    for pixel in pixels.chunks_exact(4) {
                        let value =
                            (f64::from(pixel[index + 1]) * 257.0 * factors[index]).round() as u16;
                        data.extend_from_slice(&value.to_be_bytes());
                        data.extend_from_slice(&[255, 255]);
                    }
                    encode_image(width, height, data)
                };
                let planes = [pack(0)?, pack(1)?];
                drop(pixels);
                let color = match base {
                    Some(image) => apply_base_factor(image, factor)?,
                    None => {
                        let [r, g, b] =
                            factor.map(|value| (linear_to_srgb(value) * 255.0).round() as u8);
                        encode_image(
                            width,
                            height,
                            [r, g, b, 255].repeat(width as usize * height as usize),
                        )?
                    }
                };
                TexturePlacement::from_pbr(color, planes, name.clone(), 1001)
            } else {
                let image = base.ok_or("missing GLB base color image")?;
                TexturePlacement::from_image(apply_base_factor(image, factor)?, name.clone(), 1001)
            };
            self.textures.push(placement);
        }
        let index = self.mesh.materials.len() as u32;
        self.mesh.materials.push(name);
        self.colors.push((!textured).then_some(factor));
        Ok((index, textured))
    }

    fn charge_texture(&mut self, width: u32, height: u32, copies: u64) -> Result<(), String> {
        self.texture_pixels += u64::from(width) * u64::from(height) * copies;
        if self.texture_pixels > SCULPT_TEXTURE_MAX_PIXELS {
            return Err("GLB exceeds the Sculpt texture pixel limit".into());
        }
        Ok(())
    }
}

fn texture_png<'a>(
    root: &Root,
    bin: &'a [u8],
    assignment: &TextureInfo,
    kind: &str,
) -> Result<&'a [u8], String> {
    if assignment.tex_coord != 0 {
        return Err(format!("GLB {kind} texture requires UV0"));
    }
    let texture = &root.textures[assignment.index];
    let image = &root.images[texture.source];
    if image.mime_type != "image/png" {
        return Err(format!("GLB {kind} texture must be an embedded PNG"));
    }
    if let Some(index) = texture.sampler {
        let sampler = &root.samplers[index];
        if [sampler.wrap_s, sampler.wrap_t]
            .into_iter()
            .flatten()
            .any(|wrap| !matches!(wrap, 10497 | 33071))
        {
            return Err(format!("unsupported GLB {kind} texture wrap mode"));
        }
    }
    root.buffer_views[image.buffer_view].range(bin)
}

fn apply_base_factor(image: Image, factor: Point) -> Result<Image, String> {
    let mut pixels = decode_texture_png(&image.png)?;
    let mut changed = false;
    for pixel in pixels.chunks_exact_mut(4) {
        for (channel, factor) in pixel[..3].iter_mut().zip(factor) {
            if factor != 1.0 {
                *channel = (linear_to_srgb(srgb_to_linear(f64::from(*channel) / 255.0) * factor)
                    * 255.0)
                    .round() as u8;
                changed = true;
            }
        }
        changed |= pixel[3] != 255;
        pixel[3] = 255;
    }
    if changed {
        encode_image(image.width, image.height, pixels)
    } else {
        Ok(image)
    }
}

pub(in crate::sculpt) fn linear_to_srgb(value: f64) -> f64 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

impl GlbPlacement {
    pub(crate) fn new(bytes: &[u8]) -> Result<Self, String> {
        let (root, bin) = super::read::read(bytes)?;
        validate_scene(&root)?;
        for material in &root.materials {
            if material
                .alpha_mode
                .as_deref()
                .is_some_and(|mode| mode != "OPAQUE")
            {
                return Err("unsupported GLB alpha mode".into());
            }
        }
        Self::from_mesh(&root, bin, 0)
    }

    pub(super) fn from_mesh(root: &Root, bin: &[u8], index: usize) -> Result<Self, String> {
        let mesh = &root.meshes[index];
        if mesh.primitives.is_empty() || mesh.primitives.len() > MAX_MATERIALS {
            return Err("GLB mesh has too few or too many primitives".into());
        }
        let mut geometry = Geometry::new();
        let mut mappings = HashMap::new();
        let mut names = HashSet::new();
        for primitive in &mesh.primitives {
            let (material, textured) = if let Some(&material) = mappings.get(&primitive.material) {
                material
            } else {
                let material = geometry.material(root, bin, primitive.material, &mut names)?;
                mappings.insert(primitive.material, material);
                material
            };
            geometry.primitive(root, bin, primitive, material, textured)?;
        }
        let (digest, asset) = MeshAsset::new(geometry.mesh)?;
        let output = Self {
            mesh: ObjPlacement { asset, digest },
            textures: geometry.textures,
            colors: geometry.colors,
        };
        for texture in &output.textures {
            let material = output
                .mesh
                .asset
                .summary
                .materials
                .iter()
                .position(|name| name == texture.material())
                .ok_or("GLB texture material missing")?;
            if !output.mesh.asset.material_tiles[material].contains(&1001) {
                return Err("GLB textured material has no area in the 0–1 UV atlas".into());
            }
        }
        Ok(output)
    }
}

impl Document {
    /// Imports one self-contained binary glTF mesh and its baked material textures as a new Sculpt project.
    pub fn from_glb(bytes: &[u8]) -> Result<Self, String> {
        let placement = GlbPlacement::new(bytes)?;
        let mut doc = Self::new(1920, 1080)?;
        doc.apply_glb(placement)?;
        Ok(doc)
    }

    pub(crate) fn apply_glb(&mut self, placement: GlbPlacement) -> Result<(), String> {
        let GlbPlacement {
            mesh,
            textures,
            colors,
        } = placement;
        self.apply_obj(mesh)?;
        if colors.iter().any(Option::is_some) {
            self.sculpt.as_mut().expect("mesh placed").material_colors = colors;
        }
        for texture in textures {
            self.apply_texture(texture)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectEdit, ProjectFile};
    use serde_json::{Value, json};

    const SOURCE: &[u8] =
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl Shell\nf 1/1 2/2 3/3\n";

    fn rewrite(source: &[u8], mut change: impl FnMut(&mut Value, &mut Vec<u8>)) -> Vec<u8> {
        let json_len = u32::from_le_bytes(source[12..16].try_into().unwrap()) as usize;
        let mut root: Value = serde_json::from_slice(&source[20..20 + json_len]).unwrap();
        let mut bin = source[28 + json_len..].to_vec();
        change(&mut root, &mut bin);
        let mut json = serde_json::to_vec(&root).unwrap();
        json.resize(json.len().next_multiple_of(4), b' ');
        let size = (28 + json.len() + bin.len()) as u32;
        let mut out = b"glTF".to_vec();
        for number in [2, size, json.len() as u32] {
            out.extend(number.to_le_bytes());
        }
        out.extend(b"JSON");
        out.extend(json);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }

    #[test]
    fn shared_and_unindexed_vertices_are_canonical_and_colors_survive_reload() {
        let source = Document::from_obj(SOURCE).unwrap().export_glb().unwrap();
        let imported = rewrite(&source, |root, _| {
            let prims = root["meshes"][0]["primitives"].as_array_mut().unwrap();
            let mut unindexed = prims[0].clone();
            unindexed.as_object_mut().unwrap().remove("indices");
            prims.push(unindexed);
            root["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] =
                json!([0.2, 0.4, 0.6, 1]);
        });
        let doc = Document::from_glb(&imported).unwrap();
        assert_eq!(
            doc.mesh_json().unwrap()["positions"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            doc.mesh_json().unwrap()["triangles"],
            json!([[0, 1, 2], [0, 1, 2]])
        );
        assert_eq!(
            doc.inspect()["sculpt"]["material_colors"],
            json!([[0.2, 0.4, 0.6]])
        );
        let reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());

        let directory = std::env::temp_dir();
        let path = directory.join(format!("liris-test-glb-{}.json", std::process::id()));
        let file = ProjectFile::new(&path);
        file.create(Document::new(20, 20).unwrap()).unwrap();
        let result = file
            .update(Some(0), ProjectEdit::place_glb(&imported).unwrap())
            .unwrap();
        assert_eq!(
            result.document.mesh_json().unwrap(),
            doc.mesh_json().unwrap()
        );
        assert!(
            file.update(Some(1), ProjectEdit::place_glb(&imported).unwrap())
                .is_err()
        );
        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert!(undone.document.mesh_json().is_err());
        assert!(
            file.update(Some(2), ProjectEdit::Redo)
                .unwrap()
                .document
                .mesh_json()
                .is_ok()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn reads_strided_positions_normalized_uv_and_drops_unused_vertices() {
        let native = Document::from_obj(SOURCE).unwrap();
        let asset = native.export_glb().unwrap();
        let strided = rewrite(&asset, |root, bin| {
            for (index, size, stride, kind) in
                [(0, 12, 16, 5126), (1, 12, 12, 5126), (2, 8, 4, 5123)]
            {
                let view_index = root["accessors"][index]["bufferView"].as_u64().unwrap() as usize;
                let old = root["bufferViews"][view_index]["byteOffset"]
                    .as_u64()
                    .unwrap() as usize;
                let offset = bin.len();
                for vertex in [0, 1, 2, 0] {
                    let start = old + size * vertex;
                    if kind == 5123 {
                        for axis in [0, 4] {
                            let value = f32::from_le_bytes(
                                bin[start + axis..start + axis + 4].try_into().unwrap(),
                            );
                            bin.extend_from_slice(
                                &((value * 65_535.0).round() as u16).to_le_bytes(),
                            );
                        }
                    } else {
                        bin.extend_from_within(start..start + size);
                        bin.resize(bin.len() + stride - size, 0);
                    }
                }
                root["accessors"][index]["count"] = json!(4);
                root["bufferViews"][view_index]["byteOffset"] = json!(offset);
                root["bufferViews"][view_index]["byteLength"] = json!(stride * 4);
                root["bufferViews"][view_index]["byteStride"] = json!(stride);
                if kind == 5123 {
                    root["accessors"][index]["componentType"] = json!(kind);
                    root["accessors"][index]["normalized"] = json!(true);
                }
            }
            root["buffers"][0]["byteLength"] = json!(bin.len());
        });
        let imported = Document::from_glb(&strided).unwrap();
        assert_eq!(imported.mesh_json().unwrap(), native.mesh_json().unwrap());
        assert!(
            serde_json::from_value::<Document>(serde_json::to_value(&imported).unwrap()).is_ok()
        );
    }

    #[test]
    fn imports_embedded_png_and_bakes_base_color_factor() {
        let mut doc = Document::from_obj(SOURCE).unwrap();
        let png = crate::png_render::encode_png(1, 1, vec![220, 140, 100, 255]).unwrap();
        doc.apply_texture(TexturePlacement::new(&png, "Shell", 1001).unwrap())
            .unwrap();
        let asset = doc.export_glb().unwrap();
        let asset = rewrite(&asset, |root, _| {
            root["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] = json!([0.5, 1, 1, 1])
        });
        let imported = Document::from_glb(&asset).unwrap();
        let texture = imported.texture_png("Shell", 1001).unwrap();
        let channels = decode_texture_png(texture).unwrap();
        assert_eq!(&channels[1..], &[140, 100, 255]);
        let expected = (linear_to_srgb(srgb_to_linear(220.0 / 255.0) * 0.5) * 255.0).round() as u8;
        assert_eq!(channels[0], expected);
        assert_eq!(
            imported.mesh_json().unwrap()["uvs"],
            doc.mesh_json().unwrap()["uvs"]
        );
    }

    fn material_maps() -> Vec<u8> {
        let source = std::str::from_utf8(SOURCE)
            .unwrap()
            .replace("vt 1 0", "vt 2 0");
        let mut doc = Document::from_obj(source.as_bytes()).unwrap();
        doc.edit(&[
            json!({"op":"create_texture","material":"Shell","tile":1001,"width":2,"height":1,"background":"#804020"}),
            json!({"op":"create_texture","material":"Shell","tile":1002,"width":1,"height":1,"background":"#204060"}),
            json!({"op":"fill_texture_channel","material":"Shell","tile":1001,"layer":"base","channel":"roughness","value":0.2}),
            json!({"op":"fill_texture_channel","material":"Shell","tile":1001,"layer":"base","channel":"metallic","value":0.8}),
        ]).unwrap();
        doc.export_glb().unwrap()
    }

    fn samples(doc: &Document, channel: &str) -> Vec<u16> {
        let png = doc
            .texture_channel_png("Shell", 1001, channel, Some("base"))
            .unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        pixels
            .chunks_exact(2)
            .map(|sample| u16::from_be_bytes([sample[0], sample[1]]))
            .collect()
    }

    #[test]
    fn packed_maps_share_atlas_and_apply_factors_before_editable_storage() {
        let asset = material_maps();
        let (root, bin) = super::super::read::read(&asset).unwrap();
        let pbr = &root.materials[0].pbr_metallic_roughness;
        assert_eq!(pbr.factors().unwrap(), [1.0, 1.0]);
        let png = texture_png(
            &root,
            bin,
            pbr.metallic_roughness_texture.as_ref().unwrap(),
            "metallic-roughness",
        )
        .unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        assert!(reader.info().srgb.is_none());
        assert_eq!(reader.info().color_type, png::ColorType::Rgb);
        let (width, height, rgba) = decode_linear_texture_png(png, |_, _| Ok(())).unwrap();
        assert_eq!((width, height), (4, 1));
        assert_eq!(
            rgba,
            [255, 51, 204, 255]
                .repeat(2)
                .into_iter()
                .chain([255, 128, 0, 255].repeat(2))
                .collect::<Vec<_>>()
        );

        let asset = rewrite(&asset, |root, _| {
            let pbr = &mut root["materials"][0]["pbrMetallicRoughness"];
            pbr["roughnessFactor"] = json!(0.5);
            pbr["metallicFactor"] = json!(0.25);
        });
        let doc = Document::from_glb(&asset).unwrap();
        assert_eq!(samples(&doc, "roughness"), [6554, 6554, 16448, 16448]);
        assert_eq!(samples(&doc, "metallic"), [13107, 13107, 0, 0]);
        let path =
            std::env::temp_dir().join(format!("liris-test-glb-pbr-{}.json", std::process::id()));
        let file = ProjectFile::new(&path);
        file.create(Document::new(20, 20).unwrap()).unwrap();
        let placed = file
            .update(Some(0), ProjectEdit::place_glb(&asset).unwrap())
            .unwrap();
        assert_eq!(
            samples(&placed.document, "metallic"),
            samples(&doc, "metallic")
        );
        assert!(
            file.update(Some(1), ProjectEdit::Undo)
                .unwrap()
                .document
                .mesh_json()
                .is_err()
        );
        let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(
            samples(&redone.document, "roughness"),
            samples(&doc, "roughness")
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn charges_all_reconstructed_layers_before_decode() {
        let mut geometry = Geometry::new();
        geometry.charge_texture(2048, 2048, 4).unwrap();
        assert!(
            geometry
                .charge_texture(1, 1, 1)
                .unwrap_err()
                .contains("pixel limit")
        );
    }

    #[test]
    fn standalone_map_and_invalid_packed_metadata() {
        let asset = material_maps();
        let standalone = rewrite(&asset, |root, _| {
            let pbr = root["materials"][0]["pbrMetallicRoughness"]
                .as_object_mut()
                .unwrap();
            pbr.remove("baseColorTexture");
            pbr.insert("baseColorFactor".into(), json!([0.25, 0.0, 1.0, 1.0]));
        });
        let doc = Document::from_glb(&standalone).unwrap();
        assert_eq!(
            decode_texture_png(doc.texture_png("Shell", 1001).unwrap()).unwrap(),
            [137, 0, 255, 255].repeat(4)
        );
        for (key, value, expected) in [
            ("roughnessFactor", json!(1.01), "factors"),
            (
                "metallicRoughnessTexture",
                json!({"index":1,"texCoord":1}),
                "UV0",
            ),
            ("metallicRoughnessTexture", json!({"index":2}), "reference"),
        ] {
            let bad = rewrite(&asset, |root, _| {
                root["materials"][0]["pbrMetallicRoughness"][key] = value.clone();
            });
            assert!(Document::from_glb(&bad).unwrap_err().contains(expected));
        }

        let bad = rewrite(&asset, |root, bin| {
            let png = crate::png_render::encode_png(1, 1, [255, 0, 0, 255].to_vec()).unwrap();
            let offset = bin.len();
            bin.extend_from_slice(&png);
            bin.resize(bin.len().next_multiple_of(4), 0);
            root["buffers"][0]["byteLength"] = json!(bin.len());
            let view = root["images"][1]["bufferView"].as_u64().unwrap() as usize;
            root["bufferViews"][view] =
                json!({"buffer":0,"byteOffset":offset,"byteLength":png.len()});
        });
        assert!(
            Document::from_glb(&bad)
                .unwrap_err()
                .contains("dimensions must match")
        );
    }

    #[test]
    fn rejects_external_media_restart_indices_and_overflow() {
        let source = Document::from_obj(SOURCE).unwrap().export_glb().unwrap();
        let external = rewrite(&source, |root, _| {
            root["images"] = json!([{"uri":"file:///asset.png"}])
        });
        assert!(Document::from_glb(&external).is_err());
        let broken = rewrite(&source, |root, _| {
            root["accessors"][0]["byteOffset"] = json!(usize::MAX)
        });
        assert!(Document::from_glb(&broken).is_err());
        let restart = rewrite(&source, |root, bin| {
            let accessor = root["meshes"][0]["primitives"][0]["indices"]
                .as_u64()
                .unwrap() as usize;
            let view = root["accessors"][accessor]["bufferView"].as_u64().unwrap() as usize;
            let start = root["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
            bin[start..start + 2].copy_from_slice(&u16::MAX.to_le_bytes());
        });
        assert!(
            Document::from_glb(&restart)
                .unwrap_err()
                .contains("restart")
        );
        let rigged = rewrite(&source, |root, _| root["nodes"][0]["skin"] = json!(0));
        assert!(Document::from_glb(&rigged).is_err());
    }
}
