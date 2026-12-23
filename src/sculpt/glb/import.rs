//! Turns the meshes and materials of a glTF file into Sculpt geometry.
use std::collections::{BTreeMap, HashMap, HashSet};

use super::super::{
    Bounds, Document, MAX_COORD, MAX_MATERIALS, MAX_UV, Mesh, Point, Sculpt, TexturePlacement, Uv,
    bounded, cross,
    density::{DENSE_MAX_TRIANGLES, DENSE_MAX_VERTICES},
    dot, normalize,
    obj::{material_name_valid, projected_uv},
    pool::MeshAsset,
    rigging::data::VertexWeights,
    sub,
    surface::{MaterialSurface, TextureWrap},
    vertex_key,
};
use super::{
    accessor, character,
    image::{Images, Pixels},
    read::{Primitive, Root, Skipped, TextureInfo, TextureTransform},
    srgb_to_linear,
};
use crate::raster::{Image, encode_image};

/// Triangles thinner than this share of their longest side squared are not visible.
const SLIVER: f64 = 1e-12;

pub(super) struct ModelFile<'a> {
    pub(super) root: &'a Root,
    pub(super) binary: &'a [u8],
    pub(super) skipped: Skipped,
    images: Images,
    /// Encoded color textures by picture, color factor and use of alpha.
    colors: HashMap<(usize, [u64; 4], bool), Image>,
}

impl<'a> ModelFile<'a> {
    pub(super) fn new(root: &'a Root, binary: &'a [u8], skipped: Skipped) -> Self {
        Self {
            root,
            binary,
            skipped,
            images: Images::default(),
            colors: HashMap::new(),
        }
    }

    fn color_texture(
        &mut self,
        texture: &TextureInfo,
        factor: [f64; 4],
        keep_alpha: bool,
        use_of: &str,
    ) -> Result<Image, String> {
        // Several textures often name one picture, and to encode it is slow.
        let picture = self.root.textures.get(texture.index);
        let picture = picture.and_then(|entry| entry.source).unwrap_or(usize::MAX);
        let key = (picture, factor.map(f64::to_bits), keep_alpha);
        if let Some(image) = self.colors.get(&key) {
            return Ok(image.clone());
        }
        let source = self.images.get(self.root, self.binary, texture, use_of)?;
        let mut rgba = source.rgba.clone();
        let tables = factor.map(|factor| -> [u8; 256] {
            std::array::from_fn(|value| {
                let linear = srgb_to_linear(value as f64 / 255.0) * factor;
                (linear_to_srgb(linear) * 255.0).round() as u8
            })
        });
        for pixel in rgba.chunks_exact_mut(4) {
            for axis in 0..3 {
                if factor[axis] != 1.0 {
                    pixel[axis] = tables[axis][pixel[axis] as usize];
                }
            }
            pixel[3] = if keep_alpha {
                (f64::from(pixel[3]) * factor[3]).round() as u8
            } else {
                255
            };
        }
        let image = encode_image(source.width, source.height, rgba)?;
        self.colors.insert(key, image.clone());
        Ok(image)
    }
}

/// How the triangles of one material read their texture coordinates.
#[derive(Clone)]
struct MaterialUse {
    slot: u32,
    textured: bool,
    uv_set: usize,
    transform: TextureTransform,
    wrap: [TextureWrap; 2],
}

struct Attributes {
    positions: Vec<Point>,
    normals: Option<Vec<Point>>,
    uvs: Option<Vec<Uv>>,
    /// Empty for a mesh without a skeleton.
    weights: Vec<VertexWeights>,
}

/// The parts of one corner of a triangle that make it a vertex of its own.
struct Corner {
    position: Point,
    uv: Uv,
    normal: Point,
    material: u32,
    weights: Option<VertexWeights>,
}

/// Collects primitives into one mesh with its materials.
pub(super) struct MeshBuilder {
    mesh: Mesh,
    colors: Vec<Option<Point>>,
    surfaces: Vec<MaterialSurface>,
    textures: Vec<TexturePlacement>,
    materials: HashMap<Option<usize>, MaterialUse>,
    names: HashSet<String>,
    vertices: HashMap<([u64; 8], u32), u32>,
    /// One entry for each vertex of a character, and empty for other models.
    weights: Vec<VertexWeights>,
    generated_bounds: Option<Bounds>,
}

impl MeshBuilder {
    pub(super) fn new() -> Self {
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
            surfaces: Vec::new(),
            textures: Vec::new(),
            materials: HashMap::new(),
            names: HashSet::new(),
            vertices: HashMap::new(),
            weights: Vec::new(),
            generated_bounds: None,
        }
    }

    /// Adds one mesh of the file. `weights` are the morph target weights of its
    /// node, and `slots` the place of each joint of its skin in the character.
    pub(super) fn add(
        &mut self,
        file: &mut ModelFile<'_>,
        index: usize,
        weights: Option<&[f64]>,
        slots: Option<&[u16]>,
    ) -> Result<(), String> {
        let root = file.root;
        let label = root.mesh_label(index);
        let mesh = root
            .meshes
            .get(index)
            .ok_or_else(|| format!("{label} does not exist"))?;
        let weights = weights.or(mesh.weights.as_deref()).unwrap_or_default();
        self.generated_bounds = None;
        for (number, primitive) in mesh.primitives.iter().enumerate() {
            let at = format!("{label}, primitive {number}");
            if !matches!(primitive.mode.unwrap_or(4), 4..=6) {
                file.skipped
                    .add("points and lines", at, "Sculpt draws triangles only.");
                continue;
            }
            let material = self.material(file, primitive.material)?;
            let mut attributes = read_attributes(file, primitive, &material, weights, &at)?;
            if let Some(slots) = slots {
                attributes.weights = character::vertex_weights(
                    root,
                    file.binary,
                    primitive,
                    slots,
                    attributes.positions.len(),
                    &at,
                    &mut file.skipped,
                )?;
            }
            if attributes.uvs.is_none() && self.generated_bounds.is_none() {
                self.generated_bounds = Some(Bounds::of(attributes.positions.iter().copied())?);
            }
            self.triangles(file, primitive, &attributes, &material, &at)?;
        }
        Ok(())
    }

    fn triangles(
        &mut self,
        file: &mut ModelFile<'_>,
        primitive: &Primitive,
        attributes: &Attributes,
        material: &MaterialUse,
        at: &str,
    ) -> Result<(), String> {
        let count = attributes.positions.len();
        let indices = match primitive.indices {
            None => (0..count as u32).collect(),
            Some(index) => accessor::read::<1>(
                file.root,
                file.binary,
                index,
                DENSE_MAX_TRIANGLES * 3,
                &|| format!("{at}, indices"),
            )?
            .into_iter()
            .map(|[index]| index as u32)
            .collect::<Vec<_>>(),
        };
        if let Some(index) = indices.iter().find(|&&index| index as usize >= count) {
            return Err(format!(
                "{at}, indices: vertex {index} does not exist, because the primitive has {count} vertices"
            ));
        }
        for corners in corners(&indices, primitive.mode.unwrap_or(4)) {
            let points = corners.map(|corner| attributes.positions[corner as usize]);
            let edges = [
                sub(points[1], points[0]),
                sub(points[2], points[0]),
                sub(points[2], points[1]),
            ];
            let area = cross(edges[0], edges[1]);
            let longest = edges
                .map(|edge| dot(edge, edge))
                .into_iter()
                .fold(0.0, f64::max);
            let face = normalize(area).filter(|_| dot(area, area).sqrt() > longest * SLIVER);
            let Some(face) = face else {
                file.skipped
                    .add("triangles without area", at.into(), "They cannot be seen.");
                continue;
            };
            if self.mesh.triangles.len() == DENSE_MAX_TRIANGLES {
                return Err(format!(
                    "{at}: the object has more than {DENSE_MAX_TRIANGLES} triangles. Reduce the model before the export."
                ));
            }
            let uvs = self.face_uvs(attributes, material, corners, points, face);
            let mut triangle = [0; 3];
            for (index, corner) in corners.into_iter().enumerate() {
                let normal = attributes
                    .normals
                    .as_ref()
                    .and_then(|normals| normalize(normals[corner as usize]))
                    .unwrap_or(face);
                let corner = Corner {
                    position: points[index],
                    uv: uvs[index],
                    normal,
                    material: material.slot,
                    weights: attributes.weights.get(corner as usize).copied(),
                };
                triangle[index] = self.vertex(corner, at)?;
            }
            self.mesh.triangles.push(triangle);
            self.mesh.material_indices.push(material.slot);
        }
        Ok(())
    }

    fn face_uvs(
        &mut self,
        attributes: &Attributes,
        material: &MaterialUse,
        corners: [u32; 3],
        points: [Point; 3],
        face: Point,
    ) -> [Uv; 3] {
        let Some(uvs) = &attributes.uvs else {
            let axis = (0..3).fold(0, |axis, next| {
                if face[next].abs() > face[axis].abs() {
                    next
                } else {
                    axis
                }
            });
            self.mesh.uv_generated = true;
            let bounds = self.generated_bounds.expect("bounds of a mesh without UVs");
            return points.map(|point| projected_uv(point, bounds, axis));
        };
        // glTF counts V from the top of the picture and Sculpt from the bottom.
        let mut uvs = corners.map(|corner| {
            let [u, v] = uvs[corner as usize];
            [u, 1.0 - v]
        });
        if material.textured && uvs.iter().flatten().any(|uv| !(0.0..=1.0).contains(uv)) {
            self.surfaces[material.slot as usize].wrap = Some(material.wrap);
            for (axis, wrap) in material.wrap.into_iter().enumerate() {
                let low = uvs.iter().map(|uv| uv[axis]).fold(f64::INFINITY, f64::min);
                let shift = match wrap {
                    TextureWrap::Repeat => low.floor(),
                    TextureWrap::Mirror => 2.0 * (low * 0.5).floor(),
                    TextureWrap::Clamp => 0.0,
                };
                for uv in &mut uvs {
                    uv[axis] -= shift;
                }
            }
        }
        uvs
    }

    fn vertex(&mut self, corner: Corner, at: &str) -> Result<u32, String> {
        let Corner {
            position,
            mut uv,
            normal,
            material,
            weights,
        } = corner;
        // Two closed lips can touch and still follow different bones. A mesh keeps
        // equal vertices one time, so a hair of texture distance holds them apart.
        while let Some(weights) = weights {
            let saved = self
                .vertices
                .get(&(vertex_key(position, uv, normal), material));
            match saved {
                Some(&index) if self.weights[index as usize] != weights => {
                    uv[0] += if uv[0] > 0.5 { -1e-9 } else { 1e-9 };
                }
                _ => break,
            }
        }
        let next = self.mesh.positions.len();
        match self
            .vertices
            .entry((vertex_key(position, uv, normal), material))
        {
            std::collections::hash_map::Entry::Occupied(slot) => Ok(*slot.get()),
            std::collections::hash_map::Entry::Vacant(slot) => {
                if next == DENSE_MAX_VERTICES {
                    return Err(format!(
                        "{at}: the object has more than {DENSE_MAX_VERTICES} vertices. Reduce the model before the export."
                    ));
                }
                self.mesh.positions.push(position);
                self.mesh.normals.push(normal);
                self.mesh.uvs.push(uv);
                self.weights.extend(weights);
                Ok(*slot.insert(next as u32))
            }
        }
    }

    fn material(
        &mut self,
        file: &mut ModelFile<'_>,
        index: Option<usize>,
    ) -> Result<MaterialUse, String> {
        if let Some(material) = self.materials.get(&index) {
            return Ok(material.clone());
        }
        if self.mesh.materials.len() == MAX_MATERIALS {
            return Err(format!(
                "The object has more than {MAX_MATERIALS} materials. Combine materials before the export."
            ));
        }
        let default = super::read::Material::default();
        let root = file.root;
        let label = index.map_or_else(
            || "the default material".into(),
            |index| root.material_label(index),
        );
        let material = match index {
            Some(index) => root
                .materials
                .get(index)
                .ok_or_else(|| format!("{label} does not exist"))?,
            None => &default,
        };
        report_material(material, &label, &mut file.skipped);

        let pbr = &material.pbr_metallic_roughness;
        let factor = pbr
            .base_color_factor
            .unwrap_or([1.0; 4])
            .map(|value| value.clamp(0.0, 1.0));
        let cutout = match material.alpha_mode.as_deref() {
            Some("MASK") => Some(material.alpha_cutoff.unwrap_or(0.5).clamp(0.0, 1.0)),
            Some("BLEND") if pbr.base_color_texture.is_some() => Some(0.5),
            _ => None,
        }
        .filter(|_| pbr.base_color_texture.is_some());
        let mut surface = MaterialSurface {
            cutout,
            single_sided: material.double_sided != Some(true),
            ..MaterialSurface::default()
        };
        let name = self.material_name(material.name.as_deref(), index);
        let color = pbr
            .base_color_texture
            .as_ref()
            .map(|texture| {
                let use_of = format!("{label}, base color");
                file.color_texture(texture, factor, cutout.is_some(), &use_of)
            })
            .transpose()?;
        let scalars = pbr
            .metallic_roughness_texture
            .as_ref()
            .map(|texture| {
                let use_of = format!("{label}, metallic-roughness");
                file.images.get(root, file.binary, texture, &use_of)
            })
            .transpose()?;
        let textured = color.is_some() || scalars.is_some();
        let [r, g, b, _] = factor;
        match (color, scalars) {
            (color, Some(pixels)) => {
                let color = match color {
                    Some(color) => color,
                    None => {
                        let [r, g, b] =
                            [r, g, b].map(|value| (linear_to_srgb(value) * 255.0).round() as u8);
                        let count = pixels.width as usize * pixels.height as usize;
                        encode_image(pixels.width, pixels.height, [r, g, b, 255].repeat(count))?
                    }
                };
                let planes = scalar_planes(&pixels, pbr.factors(), color.width, color.height)?;
                self.textures.push(TexturePlacement::from_pbr(
                    color,
                    planes,
                    name.clone(),
                    1001,
                ));
            }
            (color, None) => {
                let [roughness, metallic] = pbr.factors();
                surface.roughness = Some(roughness);
                surface.metallic = Some(metallic);
                if let Some(color) = color {
                    self.textures
                        .push(TexturePlacement::from_image(color, name.clone(), 1001));
                }
            }
        }
        let texture = pbr
            .base_color_texture
            .as_ref()
            .or(pbr.metallic_roughness_texture.as_ref());
        let result = MaterialUse {
            slot: self.mesh.materials.len() as u32,
            textured,
            uv_set: texture.map_or(0, TextureInfo::uv_set),
            transform: texture.map_or_else(TextureTransform::default, TextureInfo::transform),
            wrap: texture.map_or([TextureWrap::Repeat; 2], |texture| wrap(root, texture)),
        };
        self.mesh.materials.push(name);
        self.colors.push((!textured).then_some([r, g, b]));
        self.surfaces.push(surface);
        self.materials.insert(index, result.clone());
        Ok(result)
    }

    /// A unique name that Sculpt accepts, as close as possible to the name in the file.
    fn material_name(&mut self, name: Option<&str>, index: Option<usize>) -> String {
        let mut base: String = name
            .unwrap_or_default()
            .chars()
            .map(|letter| {
                if material_name_valid(&format!("a{letter}a")) {
                    letter
                } else {
                    '_'
                }
            })
            .collect();
        base = clip(base.trim(), 120).trim_end().into();
        if base.is_empty() {
            base = index.map_or_else(
                || "Default".into(),
                |index| format!("Material {}", index + 1),
            );
        }
        let mut name = base.clone();
        let mut number = 2;
        while !self.names.insert(name.clone()) {
            name = format!("{base} {number}");
            number += 1;
        }
        name
    }

    /// Whether every primitive was skipped.
    pub(super) fn is_empty(&self) -> bool {
        self.mesh.triangles.is_empty()
    }

    /// The weights of all vertices, in the order of the mesh.
    pub(super) fn take_weights(&mut self) -> Vec<VertexWeights> {
        std::mem::take(&mut self.weights)
    }

    /// Stores the mesh and its textures as the active mesh of `document`.
    pub(super) fn place(self, document: &mut Document) -> Result<(), String> {
        let names = self.mesh.materials.clone();
        let (digest, asset) = MeshAsset::new_checked(self.mesh)?;
        let mut sculpt = Sculpt::from_asset(digest.clone(), &asset);
        if self.colors.iter().any(Option::is_some) {
            sculpt.material_colors = self.colors;
        }
        sculpt.surfaces = names
            .into_iter()
            .zip(self.surfaces)
            .filter(|(_, surface)| *surface != MaterialSurface::default())
            .collect::<BTreeMap<_, _>>();
        document.sculpt = Some(sculpt);
        document.mesh_assets.0.insert(digest, asset);
        for texture in self.textures {
            document.apply_texture(texture)?;
        }
        Ok(())
    }
}

/// The longest start of `text` with at most `limit` bytes.
pub(in crate::sculpt) fn clip(text: &str, limit: usize) -> &str {
    let end = (0..=limit.min(text.len()))
        .rev()
        .find(|&end| text.is_char_boundary(end))
        .unwrap_or_default();
    &text[..end]
}

fn corners(indices: &[u32], mode: u32) -> Vec<[u32; 3]> {
    match mode {
        5 => indices
            .windows(3)
            .enumerate()
            .map(|(index, row)| {
                if index % 2 == 0 {
                    [row[0], row[1], row[2]]
                } else {
                    [row[0], row[2], row[1]]
                }
            })
            .collect(),
        6 => indices
            .windows(2)
            .skip(1)
            .map(|row| [indices[0], row[0], row[1]])
            .collect(),
        _ => indices
            .chunks_exact(3)
            .map(|row| [row[0], row[1], row[2]])
            .collect(),
    }
}

fn read_attributes(
    file: &mut ModelFile<'_>,
    primitive: &Primitive,
    material: &MaterialUse,
    weights: &[f64],
    at: &str,
) -> Result<Attributes, String> {
    let (root, binary) = (file.root, file.binary);
    let uv_name = format!("TEXCOORD_{}", material.uv_set);
    let position = *primitive
        .attributes
        .get("POSITION")
        .ok_or_else(|| format!("{at}: it has no POSITION, so it has no shape"))?;
    let mut positions = accessor::read::<3>(root, binary, position, DENSE_MAX_VERTICES, &|| {
        format!("{at}, POSITION")
    })?;
    let count = positions.len();
    let same_count = |name: &str, length: usize| {
        if length == count {
            return Ok(());
        }
        Err(format!(
            "{at}, {name}: it has {length} elements for {count} vertices"
        ))
    };
    let mut normals = primitive
        .attributes
        .get("NORMAL")
        .map(|&index| {
            accessor::read::<3>(root, binary, index, DENSE_MAX_VERTICES, &|| {
                format!("{at}, NORMAL")
            })
        })
        .transpose()?;
    if let Some(normals) = &normals {
        same_count("NORMAL", normals.len())?;
    }
    let uvs = primitive
        .attributes
        .get(&uv_name)
        .map(|&index| {
            accessor::read::<2>(root, binary, index, DENSE_MAX_VERTICES, &|| {
                format!("{at}, {uv_name}")
            })
        })
        .transpose()?
        .map(|uvs| {
            uvs.into_iter()
                .map(|uv| material.transform.apply(uv))
                .collect::<Vec<_>>()
        });
    if let Some(uvs) = &uvs {
        same_count(&uv_name, uvs.len())?;
        if uvs.iter().any(|&uv| !bounded(uv, MAX_UV)) {
            return Err(format!(
                "{at}, {uv_name}: a coordinate is larger than {MAX_UV}"
            ));
        }
    } else if material.textured {
        file.skipped.add(
            "missing texture coordinates",
            format!("{at}, {uv_name}"),
            "The texture lies on the model from three sides, not as its author placed it.",
        );
    }

    for (target, &weight) in primitive.targets.iter().zip(weights) {
        if weight == 0.0 {
            continue;
        }
        let blend = |name: &str, values: &mut Vec<Point>| {
            let Some(&index) = target.get(name) else {
                return Ok::<_, String>(());
            };
            let use_of = || format!("{at}, morph target {name}");
            let deltas = accessor::read::<3>(root, binary, index, DENSE_MAX_VERTICES, &use_of)?;
            same_count(name, deltas.len())?;
            for (value, delta) in values.iter_mut().zip(deltas) {
                for axis in 0..3 {
                    value[axis] += weight * delta[axis];
                }
            }
            Ok(())
        };
        blend("POSITION", &mut positions)?;
        if let Some(normals) = &mut normals {
            blend("NORMAL", normals)?;
        }
    }
    if !primitive.targets.is_empty() {
        file.skipped.add(
            "morph targets",
            at.into(),
            "The shape is fixed at the default weights of the file.",
        );
    }
    if positions.iter().any(|&point| !bounded(point, MAX_COORD)) {
        return Err(format!(
            "{at}, POSITION: a coordinate is larger than {MAX_COORD}"
        ));
    }
    for name in primitive.attributes.keys() {
        match name.as_str() {
            "COLOR_0" => file.skipped.add(
                "vertex colors",
                at.into(),
                "The parts have the plain color of their material.",
            ),
            name if name.starts_with('_') => file.skipped.add(
                &format!("vertex attribute {name}"),
                at.into(),
                "It is private data of the program that wrote the file.",
            ),
            _ => {}
        }
    }
    Ok(Attributes {
        positions,
        normals,
        uvs,
        weights: Vec::new(),
    })
}

fn report_material(material: &super::read::Material, label: &str, skipped: &mut Skipped) {
    let mut add = |feature: &str, effect: &'static str| skipped.add(feature, label.into(), effect);
    if material.alpha_mode.as_deref() == Some("BLEND") {
        add(
            "alpha blending",
            "The surface is solid where its texture has an alpha of at least 0.5, and open elsewhere.",
        );
    }
    if material.normal_texture.is_some() {
        add(
            "normal textures",
            "Fine relief is not shown. Add the picture with set-mesh-map.",
        );
    }
    if material.occlusion_texture.is_some() {
        add(
            "occlusion textures",
            "Baked contact shadow is not shown. Add the picture with set-mesh-map.",
        );
    }
    if material.emissive_texture.is_some()
        || material
            .emissive_factor
            .is_some_and(|factor| factor != [0.0; 3])
    {
        add("emission", "Glowing parts have their base color only.");
    }
    let pbr = &material.pbr_metallic_roughness;
    if let (Some(color), Some(scalar)) = (&pbr.base_color_texture, &pbr.metallic_roughness_texture)
        && (color.uv_set() != scalar.uv_set() || color.transform() != scalar.transform())
    {
        add(
            "separate metallic-roughness coordinates",
            "The metallic-roughness texture follows the coordinates of the base color.",
        );
    }
}

fn wrap(root: &Root, texture: &TextureInfo) -> [TextureWrap; 2] {
    let sampler = root
        .textures
        .get(texture.index)
        .and_then(|texture| root.samplers.get(texture.sampler?));
    [
        sampler.and_then(|sampler| sampler.wrap_s),
        sampler.and_then(|sampler| sampler.wrap_t),
    ]
    .map(|mode| match mode {
        Some(33071) => TextureWrap::Clamp,
        Some(33648) => TextureWrap::Mirror,
        _ => TextureWrap::Repeat,
    })
}

/// Splits a packed texture into roughness and metallic planes of the given size.
fn scalar_planes(
    source: &Pixels,
    factors: [f64; 2],
    width: u32,
    height: u32,
) -> Result<[Image; 2], String> {
    let scale = |position: u32, size: u32, source: u32| {
        u64::from(position) * u64::from(source) / u64::from(size)
    };
    let plane = |index: usize| {
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            let row = scale(y, height, source.height) * u64::from(source.width);
            for x in 0..width {
                let pixel = (row + scale(x, width, source.width)) as usize * 4;
                // Green holds roughness and blue holds metallic.
                let value = f64::from(source.rgba[pixel + index + 1]) * 257.0 * factors[index];
                data.extend_from_slice(&(value.round() as u16).to_be_bytes());
                data.extend_from_slice(&[255, 255]);
            }
        }
        encode_image(width, height, data)
    };
    Ok([plane(0)?, plane(1)?])
}

pub(in crate::sculpt) fn linear_to_srgb(value: f64) -> f64 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}
