use std::{collections::HashMap, io::Write};

use serde_json::{Value, json};

use super::{Document, EvaluatedMesh, MaterialSurface, Point, TextureWrap, cross, normalize, sub};
use crate::bounded_output::LimitedOutput;

mod animated;
mod motion_import;
pub use motion_import::AnimatedGlbImportSummary;
mod accessor;
mod character;
#[cfg(test)]
mod character_tests;
mod image;
mod import;
mod model;
#[cfg(test)]
mod open_tests;
mod read;
mod scene;
mod skin;
#[cfg(test)]
mod skin_tests;
use super::atlas::{self, Atlas, Atlases};
pub use animated::{AnimatedGlbRange, AnimatedSceneGlbExport, AnimatedSceneGlbSummary};
pub use character::{AddedClip, AddedClips, ClipPlacement};
pub(super) use import::{clip, linear_to_srgb};
pub(super) use model::object_id;
pub use model::{GlbPlacement, ModelClip, ModelObject, ModelReport};
pub use read::SkippedFeature;
pub use scene::{SceneGlbExport, SceneGlbSummary};
pub(super) use skin::Characters;
use skin::SkinnedMesh;

pub const GLB_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Metadata {
    accessors: Vec<Value>,
    views: Vec<Value>,
    materials: Vec<Value>,
    skins: Vec<Value>,
    textures: Vec<Value>,
    images: Vec<Value>,
    /// The image with these bytes, so that each picture is in the file one time.
    pictures: HashMap<String, usize>,
    samplers: Vec<Value>,
    animations: Vec<Value>,
}

struct Buffer {
    output: LimitedOutput,
    meta: Metadata,
}

impl Buffer {
    fn new() -> Self {
        Self {
            output: LimitedOutput::new(GLB_MAX_BYTES as u64, "GLB binary data"),
            meta: Metadata::default(),
        }
    }

    fn remaining(&self) -> usize {
        GLB_MAX_BYTES - self.output.bytes.len()
    }

    fn add_view(
        &mut self,
        target: Option<u32>,
        write: impl FnOnce(&mut LimitedOutput) -> std::io::Result<()>,
    ) -> Result<usize, String> {
        let padding = (4 - self.output.bytes.len() % 4) % 4;
        self.output
            .write_all(&[0; 3][..padding])
            .map_err(io_error)?;
        let offset = self.output.bytes.len();
        write(&mut self.output).map_err(io_error)?;
        let index = self.meta.views.len();
        let mut view =
            json!({"buffer":0,"byteOffset":offset,"byteLength":self.output.bytes.len()-offset});
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.meta.views.push(view);
        Ok(index)
    }

    fn floats<const N: usize>(
        &mut self,
        values: &[[f32; N]],
        ty: &str,
        bounds: bool,
    ) -> Result<usize, String> {
        self.float_accessor(values, ty, bounds, Some(34962))
    }

    fn float_accessor<const N: usize>(
        &mut self,
        values: &[[f32; N]],
        ty: &str,
        bounds: bool,
        target: Option<u32>,
    ) -> Result<usize, String> {
        let view = self.add_view(target, |out| {
            for value in values.iter().flatten() {
                out.write_all(&value.to_le_bytes())?;
            }
            Ok(())
        })?;
        let index = self.meta.accessors.len();
        let mut accessor =
            json!({"bufferView":view,"componentType":5126,"count":values.len(),"type":ty});
        if bounds {
            let mut low = vec![f32::INFINITY; N];
            let mut high = vec![f32::NEG_INFINITY; N];
            for item in values {
                for (axis, &value) in item.iter().enumerate() {
                    low[axis] = low[axis].min(value);
                    high[axis] = high[axis].max(value);
                }
            }
            accessor["min"] = json!(low);
            accessor["max"] = json!(high);
        }
        self.meta.accessors.push(accessor);
        Ok(index)
    }

    fn indices(&mut self, values: &[[u32; 3]], vertex_count: usize) -> Result<usize, String> {
        // The maximum integer value of a component type is reserved by glTF.
        let small = vertex_count <= u16::MAX as usize;
        let view = self.add_view(Some(34963), |out| {
            for &index in values.iter().flatten() {
                if small {
                    out.write_all(&(index as u16).to_le_bytes())?;
                } else {
                    out.write_all(&index.to_le_bytes())?;
                }
            }
            Ok(())
        })?;
        let index = self.meta.accessors.len();
        self.meta.accessors.push(
            json!({"bufferView":view,"componentType":if small {5123} else {5125},
            "count":values.len()*3,"type":"SCALAR","min":[0],"max":[vertex_count-1]}),
        );
        Ok(index)
    }

    fn material(
        &mut self,
        name: &str,
        fallback: Point,
        linear: Option<Point>,
        surface: MaterialSurface,
        atlas: Option<&Atlas>,
    ) -> Result<usize, String> {
        let [roughness, metallic] = surface.scalars();
        let mut pbr = json!({"metallicFactor":metallic,"roughnessFactor":roughness});
        let wrap = surface.wrap;
        if let Some(atlas) = atlas {
            let color = atlas.png.as_deref().expect("GLB atlas has a color map");
            pbr["baseColorTexture"] = json!({"index": self.texture(name, color, wrap)?});
            if let Some(packed) = &atlas.packed {
                let index = self.texture(&format!("{name} metallic roughness"), packed, wrap)?;
                pbr["metallicRoughnessTexture"] = json!({"index": index});
                pbr["metallicFactor"] = json!(1);
                pbr["roughnessFactor"] = json!(1);
            }
        } else {
            let [r, g, b] = linear.unwrap_or_else(|| fallback.map(srgb_to_linear));
            pbr["baseColorFactor"] = json!([r, g, b, 1.0]);
        }
        let index = self.meta.materials.len();
        let mut material =
            json!({"name":name,"doubleSided":!surface.single_sided,"pbrMetallicRoughness":pbr});
        if let Some(cutout) = surface.cutout.filter(|_| atlas.is_some()) {
            material["alphaMode"] = json!("MASK");
            material["alphaCutoff"] = json!(cutout);
        }
        self.meta.materials.push(material);
        Ok(index)
    }

    fn texture(
        &mut self,
        name: &str,
        bytes: &[u8],
        wrap: Option<[TextureWrap; 2]>,
    ) -> Result<usize, String> {
        let [wrap_s, wrap_t] = wrap
            .unwrap_or([TextureWrap::Clamp; 2])
            .map(|wrap| match wrap {
                TextureWrap::Repeat => 10497,
                TextureWrap::Mirror => 33648,
                TextureWrap::Clamp => 33071,
            });
        let sampler = json!({"magFilter":9729,"minFilter":9729,"wrapS":wrap_s,"wrapT":wrap_t});
        let known = self.meta.samplers.iter().position(|item| *item == sampler);
        let sampler = known.unwrap_or_else(|| {
            self.meta.samplers.push(sampler);
            self.meta.samplers.len() - 1
        });
        let digest = crate::raster::digest(bytes);
        let image = if let Some(&image) = self.meta.pictures.get(&digest) {
            image
        } else {
            let view = self.add_view(None, |out| out.write_all(bytes))?;
            let image = self.meta.images.len();
            self.meta
                .images
                .push(json!({"name":name,"bufferView":view,"mimeType":"image/png"}));
            self.meta.pictures.insert(digest, image);
            image
        };
        let texture = json!({"source":image,"sampler":sampler});
        let known = self.meta.textures.iter().position(|item| *item == texture);
        Ok(known.unwrap_or_else(|| {
            self.meta.textures.push(texture);
            self.meta.textures.len() - 1
        }))
    }

    fn finish(self, primitives: &[Value]) -> Result<Vec<u8>, String> {
        self.finish_scene(
            json!({"nodes":[0]}),
            vec![json!({"mesh":0})],
            vec![json!({"primitives":primitives})],
            GLB_MAX_BYTES,
        )
    }

    fn finish_scene(
        self,
        scene: Value,
        nodes: Vec<Value>,
        meshes: Vec<Value>,
        metadata_limit: usize,
    ) -> Result<Vec<u8>, String> {
        let meta = self.meta;
        let mut root = json!({
            "asset":{"version":"2.0","generator":"Liris"},
            "scene":0,"scenes":[scene],"nodes":nodes,
            "meshes":meshes,
            "accessors":meta.accessors,"bufferViews":meta.views,
            "buffers":[{"byteLength":self.output.bytes.len()}],
            "materials":meta.materials
        });
        if !meta.textures.is_empty() {
            root["textures"] = json!(meta.textures);
            root["images"] = json!(meta.images);
            root["samplers"] = json!(meta.samplers);
        }
        if !meta.skins.is_empty() {
            root["skins"] = json!(meta.skins);
        }
        if !meta.animations.is_empty() {
            root["animations"] = json!(meta.animations);
        }
        let mut json = LimitedOutput::new(metadata_limit as u64, "GLB metadata");
        serde_json::to_writer(&mut json, &root).map_err(|error| error.to_string())?;
        let mut body = self.output.bytes;
        let mut json = json.bytes;
        let json_size = json.len().next_multiple_of(4);
        let body_size = body.len().next_multiple_of(4);
        let size = 28 + json_size + body_size;
        if size > GLB_MAX_BYTES {
            return Err("encoded GLB exceeds 32 MiB".into());
        }
        json.resize(json_size, b' ');
        body.resize(body_size, 0);
        let mut out = Vec::new();
        out.try_reserve_exact(size)
            .map_err(|error| error.to_string())?;
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&(json_size as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&json);
        out.extend_from_slice(&(body_size as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&body);
        Ok(out)
    }
}

struct Primitive {
    vertices: Vec<u32>,
    indices: Vec<[u32; 3]>,
}

impl Primitive {
    fn new(triangles: &[[u32; 3]]) -> Self {
        let mut remap = HashMap::new();
        let mut vertices = Vec::new();
        let indices = triangles
            .iter()
            .map(|tri| {
                tri.map(|original| {
                    *remap.entry(original).or_insert_with(|| {
                        let index = vertices.len() as u32;
                        vertices.push(original);
                        index
                    })
                })
            })
            .collect();
        Self { vertices, indices }
    }

    fn encode(
        &self,
        buffer: &mut Buffer,
        mesh: &EvaluatedMesh<'_>,
        material: usize,
        atlas: Option<&Atlas>,
        skin: Option<(&SkinnedMesh<'_>, usize)>,
    ) -> Result<Value, String> {
        let name = &mesh.materials[material];
        let positions: Vec<_> = self
            .vertices
            .iter()
            .map(|&index| mesh.positions[index as usize].map(|component| component as f32))
            .collect();
        let mut normals = Vec::with_capacity(self.vertices.len());
        let mut uv = Vec::with_capacity(self.vertices.len());
        let mut original_uv = Vec::with_capacity(self.vertices.len());
        for &index in &self.vertices {
            let normal =
                normalize(mesh.normals[index as usize]).ok_or("GLB mesh has an invalid normal")?;
            normals.push(normal.map(|value| value as f32));
            let original = mesh.uvs[index as usize];
            original_uv.push(original);
            let [u, v] = atlas.map_or(original, |atlas| atlas.remap(original));
            uv.push([u as f32, (1.0 - v) as f32]);
        }
        for triangle in &self.indices {
            let [a, b, c] = triangle.map(|index| positions[index as usize].map(f64::from));
            if normalize(cross(sub(b, a), sub(c, a))).is_none() {
                return Err(format!(
                    "GLB triangle in material {name:?} collapses at float32 position precision"
                ));
            }
            if atlas.is_some() {
                let [a, b, c] = triangle.map(|i| original_uv[i as usize]);
                let [p, q, r] = triangle.map(|i| uv[i as usize].map(f64::from));
                if area(a, b, c) != 0.0 && area(p, q, r) == 0.0 {
                    return Err(format!(
                        "GLB triangle in material {name:?} collapses at float32 UV precision"
                    ));
                }
            }
        }
        let position = buffer.floats(&positions, "VEC3", true)?;
        let normal = buffer.floats(&normals, "VEC3", false)?;
        let texcoord = buffer.floats(&uv, "VEC2", false)?;
        let mut attributes = json!({"POSITION":position,"NORMAL":normal,"TEXCOORD_0":texcoord});
        if let Some((mesh, skin)) = skin {
            mesh.attributes(buffer, skin, &self.vertices, &mut attributes)?;
        }
        let indices = buffer.indices(&self.indices, self.vertices.len())?;
        Ok(json!({"attributes":attributes,"indices":indices,"mode":4}))
    }
}

pub(super) fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn area([a, b]: [f64; 2], [c, d]: [f64; 2], [e, f]: [f64; 2]) -> f64 {
    (c - a) * (f - b) - (d - b) * (e - a)
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}

impl Document {
    /// Exports transformed Sculpt geometry and embedded base-color texture atlases as glTF 2.0.
    /// A character keeps its skeleton, its weights and its clips.
    pub fn export_glb(&self) -> Result<Vec<u8>, String> {
        let (characters, rest) = self.characters_for_glb(false)?;
        if let Some(rest) = rest {
            return rest.with_sculpt_evaluation(|scene| scene.export_character_glb(&characters));
        }
        self.with_sculpt_evaluation(Self::export_evaluated_glb)
    }

    fn export_evaluated_glb(&self) -> Result<Vec<u8>, String> {
        let mesh = self.evaluated_mesh()?;
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let mut buffer = Buffer::new();
        let parts = self.encode_glb_mesh(sculpt, &mesh, &mut buffer, &mut Atlases::new(), None)?;
        buffer.finish(&parts[0])
    }

    /// Writes the materials and the geometry. The result has the primitives of
    /// each skin, or one list for a mesh without a skeleton.
    fn encode_glb_mesh(
        &self,
        sculpt: &super::Sculpt,
        mesh: &EvaluatedMesh<'_>,
        buffer: &mut Buffer,
        atlases: &mut Atlases,
        skinned: Option<&SkinnedMesh<'_>>,
    ) -> Result<Vec<Vec<Value>>, String> {
        let mut materials = vec![Vec::new(); mesh.materials.len()];
        for (&triangle, &material) in mesh.triangles.iter().zip(mesh.material_indices) {
            materials[material as usize].push(triangle);
        }
        let skins = skinned.map_or(1, SkinnedMesh::skins);
        let mut parts = vec![Vec::new(); skins];
        for (index, triangles) in materials.into_iter().enumerate() {
            if triangles.is_empty() {
                continue;
            }
            let primitive = Primitive::new(&triangles);
            let name = &mesh.materials[index];
            let atlas = Atlas::build(
                self,
                sculpt,
                name,
                mesh.material_srgb(index),
                primitive.vertices.iter().map(|&i| mesh.uvs[i as usize]),
                atlases,
                atlas::Options {
                    bytes_left: buffer.remaining(),
                    include_mesh_maps: false,
                },
            )?;
            let primitives = if skins == 1 {
                vec![primitive]
            } else {
                let of = skinned.expect("several skins");
                (0..skins)
                    .map(|skin| Primitive::new(&of.triangles(mesh, index, skin)))
                    .collect()
            };
            let mut encoded = Vec::new();
            for (skin, primitive) in primitives.iter().enumerate() {
                if !primitive.indices.is_empty() {
                    let skinned = skinned.map(|mesh| (mesh, skin));
                    let part = primitive.encode(buffer, mesh, index, atlas.as_deref(), skinned)?;
                    encoded.push((skin, part));
                }
            }
            let material = buffer.material(
                name,
                mesh.material_srgb(index),
                mesh.material_colors.get(index).copied().flatten(),
                mesh.surface(index),
                atlas.as_deref(),
            )?;
            for (skin, mut part) in encoded {
                part["material"] = json!(material);
                parts[skin].push(part);
            }
        }
        Ok(parts)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::sculpt::render::COLORS;
    use crate::{png_render::encode_png, sculpt::texture::TexturePlacement};

    const MESH: &[u8] = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nvt 2 3\nvt 3 3\nvt 2 4\nvt 3 4\nvt 4 3\nvt 4 4\nusemtl Mark\nf 1/1 2/2 3/3\nf 2/2 4/6 3/3\nusemtl Flat\nf 2/2 4/4 3/3\n";

    fn decode(bytes: &[u8]) -> (Value, &[u8]) {
        let word = |offset: usize| {
            u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
        };
        assert_eq!(&bytes[..4], b"glTF");
        assert_eq!(word(4), 2);
        assert_eq!(word(8), bytes.len());
        let json_len = word(12);
        assert!(json_len.is_multiple_of(4));
        assert_eq!(&bytes[16..20], b"JSON");
        let content = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        let bin = 20 + json_len;
        assert_eq!(&bytes[bin + 4..bin + 8], b"BIN\0");
        assert_eq!(word(bin) + bin + 8, bytes.len());
        (content, &bytes[bin + 8..])
    }

    fn view<'a>(root: &Value, index: usize, bin: &'a [u8]) -> &'a [u8] {
        let view = &root["bufferViews"][index];
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        assert!(start.is_multiple_of(4));
        &bin[start..start + view["byteLength"].as_u64().unwrap() as usize]
    }

    #[test]
    fn writes_indexed_materials_transformed_geometry_and_opaque_atlas() {
        let mut doc = Document::from_obj(MESH).unwrap();
        let red = encode_png(1, 1, vec![255, 0, 0, 128]).unwrap();
        let green = encode_png(2, 1, vec![0, 255, 0, 255, 0, 255, 0, 255]).unwrap();
        doc.apply_texture(TexturePlacement::new(&red, "Mark", 1033).unwrap())
            .unwrap();
        doc.apply_texture(TexturePlacement::new(&green, "Mark", 1034).unwrap())
            .unwrap();
        doc.edit(&[json!({"op":"set_mesh","x":10,"y":-4,"z":2})])
            .unwrap();
        let bytes = doc.export_glb().unwrap();
        assert_eq!(bytes, doc.export_glb().unwrap());
        let (root, bin) = decode(&bytes);
        assert_eq!(root["materials"][0]["name"], "Mark");
        assert_eq!(root["materials"][1]["name"], "Flat");
        let flat = &root["materials"][1]["pbrMetallicRoughness"];
        assert_eq!(flat["metallicFactor"], 0.0);
        assert_eq!(flat["roughnessFactor"], 0.5);
        let linear = root["materials"][1]["pbrMetallicRoughness"]["baseColorFactor"][0]
            .as_f64()
            .unwrap();
        assert!((linear - srgb_to_linear(COLORS[1][0])).abs() < 1e-12);
        assert_eq!(root["samplers"][0]["wrapS"], 33071);
        let image = &root["images"][0];
        assert!(image.get("uri").is_none());
        let mut reader = png::Decoder::new(Cursor::new(view(
            &root,
            image["bufferView"].as_u64().unwrap() as usize,
            bin,
        )))
        .read_info()
        .unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut data).unwrap();
        assert_eq!((info.width, info.height), (4, 1));
        assert_eq!(&data[..3], &[202, 98, 109]);
        assert_eq!(&data[6..9], &[0, 255, 0]);

        let primitive = &root["meshes"][0]["primitives"][0];
        let positions =
            &root["accessors"][primitive["attributes"]["POSITION"].as_u64().unwrap() as usize];
        assert_eq!(positions["min"], json!([10.0, -4.0, 2.0]));
        assert_eq!(positions["max"], json!([11.0, -3.0, 2.0]));
        let uv =
            &root["accessors"][primitive["attributes"]["TEXCOORD_0"].as_u64().unwrap() as usize];
        let uv_bytes = view(&root, uv["bufferView"].as_u64().unwrap() as usize, bin);
        let floats: Vec<_> = uv_bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(floats, [0.0, 1.0, 0.5, 1.0, 0.0, 0.0, 1.0, 0.0]);
        let indices = &root["accessors"][primitive["indices"].as_u64().unwrap() as usize];
        assert_eq!(indices["count"], 6);
        assert_eq!(
            view(&root, indices["bufferView"].as_u64().unwrap() as usize, bin),
            &[0, 0, 1, 0, 2, 0, 1, 0, 3, 0, 2, 0]
        );
    }

    #[test]
    fn materials_share_the_original_picture_of_their_texture() {
        let mut doc = Document::from_obj(
            b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl One\nf 1/1 2/2 3/3\nusemtl Two\nf 1/1 2/2 3/3\nusemtl Glass\nf 1/1 2/2 3/3\n",
        )
        .unwrap();
        let solid = encode_png(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let clear = encode_png(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128]).unwrap();
        for (material, picture) in [("One", &solid), ("Two", &solid), ("Glass", &clear)] {
            doc.apply_texture(TexturePlacement::new(picture, material, 1001).unwrap())
                .unwrap();
        }
        let bytes = doc.export_glb().unwrap();
        let (root, bin) = decode(&bytes);
        assert_eq!(root["images"].as_array().unwrap().len(), 2);
        let picture = |material: usize| {
            let color = &root["materials"][material]["pbrMetallicRoughness"]["baseColorTexture"];
            let texture = &root["textures"][color["index"].as_u64().unwrap() as usize];
            let image = &root["images"][texture["source"].as_u64().unwrap() as usize];
            view(&root, image["bufferView"].as_u64().unwrap() as usize, bin)
        };
        let original = doc.texture_png("One", 1001).unwrap();
        // A binary buffer view keeps the exact bytes of the picture.
        assert_eq!(picture(0), original);
        assert_eq!(picture(1), original);
        // A surface without a cutout is opaque, so this picture needs the color below it.
        assert_ne!(picture(2), doc.texture_png("Glass", 1001).unwrap());

        let scene = doc.build_usd("textures", false).unwrap();
        let names: Vec<_> = scene.assets.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["base-color-0.png", "base-color-2.png"]);
        assert_eq!(scene.assets[0].1, original);
        let layer = String::from_utf8(scene.layer).unwrap();
        assert_eq!(layer.matches("@textures/base-color-0.png@").count(), 2);
    }

    fn scene_fixture() -> Document {
        let mut doc = Document::from_obj(
            b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl Surface\nf 1/1 2/2 3/3\n",
        )
        .unwrap();
        let red = encode_png(1, 1, vec![255, 0, 0, 255]).unwrap();
        doc.apply_texture(TexturePlacement::new(&red, "Surface", 1001).unwrap())
            .unwrap();
        doc.edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
            {"action":"rename","id":"object","name":"Parent"},
            {"action":"duplicate","source":"object","id":"child","name":"Child"},
            {"action":"transform","id":"object","local":[[0,-2,0,10],[3,0,0,20],[0,0,4,30]]},
            {"action":"transform","id":"child","local":[[1,0,0,1],[0,1,0,2],[0,0,1,3]]},
            {"action":"reparent","id":"child","parent":"object"},
            {"action":"select","id":"child"}
        ]}})])
        .unwrap();
        let green = encode_png(1, 1, vec![0, 255, 0, 255]).unwrap();
        doc.apply_texture(TexturePlacement::new(&green, "Surface", 1001).unwrap())
            .unwrap();
        doc
    }

    fn transform_point(node: &Value, point: Point) -> Point {
        let matrix = node["matrix"].as_array().unwrap();
        std::array::from_fn(|row| {
            (0..3)
                .map(|column| matrix[column * 4 + row].as_f64().unwrap() * point[column])
                .sum::<f64>()
                + matrix[12 + row].as_f64().unwrap()
        })
    }

    fn scene_vertex(root: &Value, bin: &[u8], node: usize, vertex: usize) -> Point {
        let mesh = root["nodes"][node]["mesh"].as_u64().unwrap() as usize;
        let accessor = root["meshes"][mesh]["primitives"][0]["attributes"]["POSITION"]
            .as_u64()
            .unwrap() as usize;
        let bytes = view(
            root,
            root["accessors"][accessor]["bufferView"].as_u64().unwrap() as usize,
            bin,
        );
        std::array::from_fn(|i| {
            f64::from(f32::from_le_bytes(
                bytes[vertex * 12 + i * 4..][..4].try_into().unwrap(),
            ))
        })
    }

    #[test]
    fn scene_glb_preserves_parent_placement_and_same_named_materials_per_object() {
        let doc = scene_fixture();
        let export = doc.export_scene_glb(None).unwrap();
        let (root, bin) = decode(&export.bytes);
        assert_eq!(export.summary.objects, 2);
        assert!(!export.summary.affine_transforms_baked);
        assert_eq!(root["scenes"][0]["nodes"], json!([0]));
        assert_eq!(root["nodes"][0]["name"], "Parent");
        assert_eq!(root["nodes"][0]["children"], json!([1]));
        assert_eq!(root["nodes"][1]["name"], "Child");
        let expected = [[6.0, 23.0, 42.0], [6.0, 26.0, 42.0], [4.0, 23.0, 42.0]];
        for (vertex, position) in expected.into_iter().enumerate() {
            let child = transform_point(&root["nodes"][1], scene_vertex(&root, bin, 1, vertex));
            assert_eq!(transform_point(&root["nodes"][0], child), position);
        }
        for (i, rgb) in [[255, 0, 0], [0, 255, 0]].into_iter().enumerate() {
            let material = &root["materials"][i];
            assert_eq!(material["name"], "Surface");
            assert_eq!(root["meshes"][i]["primitives"][0]["material"], i);
            let texture = material["pbrMetallicRoughness"]["baseColorTexture"]["index"]
                .as_u64()
                .unwrap() as usize;
            let image = root["textures"][texture]["source"].as_u64().unwrap() as usize;
            let image = &root["images"][image];
            assert!(image.get("uri").is_none());
            let mut reader = png::Decoder::new(Cursor::new(view(
                &root,
                image["bufferView"].as_u64().unwrap() as usize,
                bin,
            )))
            .read_info()
            .unwrap();
            let mut data = vec![0; reader.output_buffer_size().unwrap()];
            reader.next_frame(&mut data).unwrap();
            assert_eq!(&data[..3], &rgb);
        }
        let imported = Document::from_glb(&export.bytes).unwrap();
        let prior = doc.inspect_sculpt_scene().unwrap();
        let reopened = imported.inspect_sculpt_scene().unwrap();
        assert_eq!(reopened.objects[1].parent, Some(reopened.objects[0].id));
        for (expected, actual) in prior.objects.iter().zip(&reopened.objects) {
            assert_eq!(expected.name, actual.name);
            assert_eq!(expected.world, actual.world);
            assert!(actual.has_textures);
        }
        assert_eq!(imported.export_scene_glb(None).unwrap().bytes, export.bytes);
    }

    #[test]
    fn scene_glb_keeps_hidden_parent_anchors_and_bakes_shear() {
        let mut doc = scene_fixture();
        doc.edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
            {"action":"transform","id":"child","local":[[1,0.5,0,1],[0,1,0,2],[0,0,1,3]]}
        ]}})])
        .unwrap();
        doc.sculpt_object_state_mut("object")
            .unwrap()
            .hidden_in_evaluation = true;
        let export = doc.export_scene_glb(None).unwrap();
        let (root, bin) = decode(&export.bytes);
        assert_eq!(export.summary.objects, 1);
        assert_eq!(export.summary.hidden_objects, 1);
        assert!(export.summary.affine_transforms_baked);
        assert!(root["nodes"][0].get("mesh").is_none());
        assert_eq!(root["nodes"][0]["children"], json!([1]));
        let vertex = scene_vertex(&root, bin, 1, 2);
        let local = transform_point(&root["nodes"][1], vertex);
        assert_eq!(transform_point(&root["nodes"][0], local), [4.0, 24.5, 42.0]);
        // The empty parent moves the child and is not an object itself.
        let imported = Document::from_glb(&export.bytes).unwrap();
        let scene = imported.inspect_sculpt_scene().unwrap();
        assert_eq!(scene.objects.len(), 1);
        assert_eq!(
            (scene.objects[0].id, scene.objects[0].parent),
            ("child", None)
        );
        assert_eq!(scene.objects[0].world.position(vertex), [4.0, 24.5, 42.0]);
    }

    #[test]
    fn scene_glb_can_bake_a_selected_object_animation_frame() {
        let mut doc = scene_fixture();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":4}),
            json!({"op":"sculpt_animation","edit":{"operations":[
                {"action":"set_object_key","object":"child","key":{"frame":2,"pose":{
                    "translation":[2,4,8],"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]
                }}}
            ]}}),
        ])
        .unwrap();
        let base = doc.export_scene_glb(None).unwrap().bytes;
        let export = doc.export_scene_glb(Some(2)).unwrap();
        let (root, bin) = decode(&export.bytes);
        assert_eq!(export.summary.frame, Some(2));
        let child = transform_point(&root["nodes"][1], scene_vertex(&root, bin, 1, 0));
        assert_eq!(transform_point(&root["nodes"][0], child), [2.0, 26.0, 62.0]);
        assert!(root.get("animations").is_none());
        assert!(doc.export_scene_glb(Some(4)).is_err());
        assert_eq!(doc.export_scene_glb(None).unwrap().bytes, base);
    }

    #[test]
    fn animated_scene_glb_uses_trs_and_the_exclusive_end_on_a_fractional_clock() {
        let mut doc = scene_fixture();
        let q = std::f64::consts::FRAC_1_SQRT_2;
        doc.edit(&[
            json!({"op":"set_timeline","fps":"30000/1001","frames":5}),
            json!({"op":"sculpt_animation","edit":{"operations":[
                {"action":"set_object_key","object":"child","key":{"frame":0,"interpolation":"hold","pose":{
                    "translation":[1,2,3],"rotation_xyzw":[0,0,q,q],"scale":[1,2,1]
                }}},
                {"action":"set_object_key","object":"child","key":{"frame":3,"pose":{
                    "translation":[4,5,6],"rotation_xyzw":[0,0,-q,-q],"scale":[2,1,1]
                }}}
            ]}}),
        ]).unwrap();
        let stat = doc.export_scene_glb(None).unwrap();
        let export = doc
            .export_animated_scene_glb(AnimatedGlbRange { start: 1, end: 5 })
            .unwrap();
        let (root, bin) = decode(&export.bytes);
        let (reference, _) = decode(&stat.bytes);
        assert_eq!(root["meshes"], reference["meshes"]);
        assert_eq!(root["textures"], reference["textures"]);
        assert_eq!(doc.export_scene_glb(None).unwrap().bytes, stat.bytes);
        assert_eq!(export.summary.frames, 4);
        assert_eq!(export.summary.animated_nodes, 1);
        assert_eq!(export.summary.duration_numerator, 4004);
        assert_eq!(export.summary.duration_denominator, 30000);
        assert_eq!(root["nodes"][0], reference["nodes"][0]);
        assert_eq!(root["nodes"][1]["translation"], json!([1.0, 2.0, 3.0]));
        assert!(root["nodes"][1].get("matrix").is_none());
        let clip = &root["animations"][0];
        assert_eq!(clip["channels"].as_array().unwrap().len(), 3);
        assert_eq!(
            clip["channels"][1]["target"],
            json!({"node":1,"path":"rotation"})
        );
        let floats = |index: &Value| -> Vec<f32> {
            let accessor = &root["accessors"][index.as_u64().unwrap() as usize];
            let view_index = accessor["bufferView"].as_u64().unwrap() as usize;
            assert!(root["bufferViews"][view_index].get("target").is_none());
            view(&root, view_index, bin)
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
                .collect()
        };
        let times = floats(&clip["samplers"][0]["input"]);
        let step = 1001.0_f64 / 30000.0;
        assert_eq!(
            times,
            [
                0.0,
                step as f32,
                ((2.0 * step) as f32).next_down(),
                (2.0 * step) as f32,
                (3.0 * step) as f32,
                (4.0 * step) as f32,
            ]
        );
        let positions = floats(&clip["samplers"][0]["output"]);
        assert_eq!(&positions[6..12], &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(&positions[12..15], &positions[15..18]);
        let rotations = floats(&clip["samplers"][1]["output"]);
        assert!(
            rotations
                .chunks_exact(4)
                .all(|value| value == [0.0, 0.0, q as f32, q as f32])
        );
        let (import, report) = Document::from_animated_scene_glb(&export.bytes, None).unwrap();
        assert_eq!(report.source_start_frame, Some(1));
        assert_eq!(report.clock, export.summary.clock);
        assert_eq!(report.duration_numerator, 4004);
        assert_eq!(report.editable_keys, 4);
        assert!(Document::from_animated_scene_glb(&export.bytes, Some(24.0)).is_err());
        let (still, model) = Document::from_glb_with_report(&export.bytes, None).unwrap();
        assert!(still.sculpt_animation().is_none());
        assert_eq!(model.clips.len(), 1);
        let imported: Document =
            serde_json::from_value(serde_json::to_value(import).unwrap()).unwrap();
        let track = &imported.sculpt_animation().unwrap().objects["child"];
        assert_eq!(
            track[1].interpolation,
            crate::sculpt::animation::SculptInterpolation::Hold
        );
        for frame in 0..4 {
            let old = doc.sample_sculpt_animation(frame + 1).unwrap();
            let new = imported.sample_sculpt_animation(frame).unwrap();
            for i in 0..2 {
                let world = |value: &Value| {
                    serde_json::from_value::<[[f64; 4]; 3]>(
                        value["scene"]["objects"][i]["world"].clone(),
                    )
                    .unwrap()
                };
                for (a, b) in world(&old)
                    .into_iter()
                    .flatten()
                    .zip(world(&new).into_iter().flatten())
                {
                    assert!((a - b).abs() < 1e-6);
                }
            }
        }
        assert_eq!(
            imported.inspect_sculpt_scene().unwrap().objects[1].parent,
            Some("parent")
        );
        assert!(
            doc.export_animated_scene_glb(AnimatedGlbRange { start: 0, end: 6 })
                .is_err()
        );
        doc.edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
            {"action":"transform","id":"object","local":[[1,0.5,0,0],[0,1,0,0],[0,0,1,0]]}
        ]}})])
        .unwrap();
        assert!(
            doc.export_animated_scene_glb(AnimatedGlbRange { start: 1, end: 5 })
                .unwrap_err()
                .contains("local sheared transform")
        );
        assert!(
            doc.export_scene_glb(None)
                .unwrap()
                .summary
                .affine_transforms_baked
        );
    }

    #[test]
    fn rejects_mesh_that_collapses_only_at_f32_precision() {
        let scene = b"v 1000000000 0 0\nv 1000000001 0 0\nv 1000000000 1 0\nf 1 2 3\n";
        let doc = Document::from_obj(scene).unwrap();
        assert!(
            doc.export_glb()
                .unwrap_err()
                .contains("float32 position precision")
        );
        assert!(Document::new(10, 10).unwrap().export_glb().is_err());
    }
}
