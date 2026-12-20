use std::{collections::HashMap, io::Write};

use serde_json::{Value, json};

use super::{Document, EvaluatedMesh, Point, cross, normalize, sub};
use crate::bounded_output::LimitedOutput;

mod import;
mod read;
use super::atlas::{self, Atlas};
pub use import::GlbPlacement;
pub(super) use import::linear_to_srgb;

pub const GLB_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Metadata {
    accessors: Vec<Value>,
    views: Vec<Value>,
    materials: Vec<Value>,
    primitives: Vec<Value>,
    textures: Vec<Value>,
    images: Vec<Value>,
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
        let view = self.add_view(Some(34962), |out| {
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
        atlas: Option<&Atlas>,
    ) -> Result<usize, String> {
        let mut pbr = json!({"metallicFactor":0,"roughnessFactor":1});
        if let Some(atlas) = atlas {
            let color = atlas.png.as_deref().expect("GLB atlas has a color map");
            pbr["baseColorTexture"] = json!({"index": self.texture(name, color)?});
            if let Some(packed) = &atlas.packed {
                let index = self.texture(&format!("{name} metallic roughness"), packed)?;
                pbr["metallicRoughnessTexture"] = json!({"index": index});
                pbr["metallicFactor"] = json!(1);
            }
        } else {
            let [r, g, b] = linear.unwrap_or_else(|| fallback.map(srgb_to_linear));
            pbr["baseColorFactor"] = json!([r, g, b, 1.0]);
        }
        let index = self.meta.materials.len();
        self.meta
            .materials
            .push(json!({"name":name,"doubleSided":true,"pbrMetallicRoughness":pbr}));
        Ok(index)
    }

    fn texture(&mut self, name: &str, bytes: &[u8]) -> Result<usize, String> {
        let image = self.meta.images.len();
        let view = self.add_view(None, |out| out.write_all(bytes))?;
        self.meta
            .images
            .push(json!({"name":name,"bufferView":view,"mimeType":"image/png"}));
        let texture = self.meta.textures.len();
        self.meta.textures.push(json!({"source":image,"sampler":0}));
        Ok(texture)
    }

    fn finish(self) -> Result<Vec<u8>, String> {
        let meta = self.meta;
        let mut root = json!({
            "asset":{"version":"2.0","generator":"Liris"},
            "scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":meta.primitives}],
            "accessors":meta.accessors,"bufferViews":meta.views,
            "buffers":[{"byteLength":self.output.bytes.len()}],
            "materials":meta.materials
        });
        if !meta.textures.is_empty() {
            root["textures"] = json!(meta.textures);
            root["images"] = json!(meta.images);
            root["samplers"] =
                json!([{"magFilter":9729,"minFilter":9729,"wrapS":33071,"wrapT":33071}]);
        }
        let mut json = LimitedOutput::new(GLB_MAX_BYTES as u64, "GLB metadata");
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
    ) -> Result<(), String> {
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
        let indices = buffer.indices(&self.indices, self.vertices.len())?;
        let material = buffer.material(
            name,
            mesh.material_srgb(material),
            mesh.material_colors.get(material).copied().flatten(),
            atlas,
        )?;
        buffer.meta.primitives.push(
            json!({"attributes":{"POSITION":position,"NORMAL":normal,"TEXCOORD_0":texcoord},
            "indices":indices,"material":material,"mode":4}),
        );
        Ok(())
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
    pub fn export_glb(&self) -> Result<Vec<u8>, String> {
        self.with_sculpt_evaluation(Self::export_evaluated_glb)
    }

    fn export_evaluated_glb(&self) -> Result<Vec<u8>, String> {
        let mesh = self.evaluated_mesh()?;
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let mut materials = vec![Vec::new(); mesh.materials.len()];
        for (&triangle, &material) in mesh.triangles.iter().zip(mesh.material_indices) {
            materials[material as usize].push(triangle);
        }
        let mut buffer = Buffer::new();
        let mut pixels_left = atlas::pixel_budget();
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
                &mut pixels_left,
                atlas::Options {
                    bytes_left: buffer.remaining(),
                    include_mesh_maps: false,
                },
            )?;
            primitive.encode(&mut buffer, &mesh, index, atlas.as_ref())?;
        }
        buffer.finish()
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
        assert_eq!(
            root["materials"][1]["pbrMetallicRoughness"]["metallicFactor"],
            0
        );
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
