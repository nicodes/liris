use std::{
    collections::HashSet,
    io::{self, Cursor, Write},
    rc::Rc,
};

use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    Document, EvaluatedMesh, TextureWrap, Uv,
    atlas::{self, Atlas, Atlases},
    cross,
    glb::srgb_to_linear,
    normalize, sub,
};
use crate::bounded_output::LimitedOutput;

/// Maximum packaged Sculpt USDZ output size, in bytes.
pub const USDZ_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Maximum combined standalone USD scene and asset size, in bytes.
pub const USD_MAX_BYTES: usize = USDZ_MAX_BYTES;
pub(crate) const USD_DOWNLOAD_ROOT: &str = "model.usd";
const ROOT: &str = "model.usda";
const MATERIALS: &str = "/Model/Materials";

struct Material {
    id: String,
    faces: Vec<usize>,
    atlas: Option<Rc<Atlas>>,
    /// The first material with this atlas. Its number is in the names of the texture files.
    source: usize,
}

pub(crate) struct UsdScene {
    pub(crate) layer: Vec<u8>,
    pub(crate) directory: String,
    pub(crate) assets: Vec<(String, Vec<u8>)>,
}

pub(crate) fn usd_texture_directory(filename: &std::ffi::OsStr) -> String {
    let digest = crate::raster::digest(filename.as_encoded_bytes());
    format!("textures-{}", &digest[..16])
}

impl Document {
    /// Packages a transformed Sculpt mesh and its material textures as a self-contained USDZ.
    pub fn export_usdz(&self) -> Result<Vec<u8>, String> {
        let scene = self.build_usd("textures", false)?;
        package(ROOT, scene, CompressionMethod::Stored, 64)
    }

    /// Writes a standalone USDA scene that needs no external texture files.
    pub fn export_usd(&self) -> Result<Vec<u8>, String> {
        let scene = self.build_usd("textures", true)?;
        if !scene.assets.is_empty() {
            return Err("Textured USD needs a file destination for its companion textures".into());
        }
        Ok(scene.layer)
    }

    /// Bundles a standalone USD and its companion textures in a regular ZIP.
    pub fn export_usd_zip(&self) -> Result<Vec<u8>, String> {
        let directory = usd_texture_directory(std::ffi::OsStr::new(USD_DOWNLOAD_ROOT));
        package(
            USD_DOWNLOAD_ROOT,
            self.build_usd(&directory, true)?,
            CompressionMethod::Deflated,
            1,
        )
    }

    pub(crate) fn build_usd(&self, directory: &str, standalone: bool) -> Result<UsdScene, String> {
        self.with_sculpt_evaluation(|document| document.build_evaluated_usd(directory, standalone))
    }

    fn build_evaluated_usd(&self, directory: &str, standalone: bool) -> Result<UsdScene, String> {
        let mesh = self.evaluated_mesh()?;
        let sculpt = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let mut reserved = HashSet::new();
        if standalone {
            reserved.extend(
                mesh.materials
                    .iter()
                    .filter(|name| valid_identifier(name))
                    .map(String::as_str),
            );
        }
        let mut materials: Vec<_> = mesh
            .materials
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let id = if reserved.contains(name.as_str()) {
                    name.clone()
                } else {
                    let mut candidate = format!("Material_{index}");
                    while reserved.contains(candidate.as_str()) {
                        candidate.push('_');
                    }
                    candidate
                };
                Material {
                    id,
                    faces: Vec::new(),
                    atlas: None,
                    source: 0,
                }
            })
            .collect();
        for (face, &material) in mesh.material_indices.iter().enumerate() {
            materials[material as usize].faces.push(face);
        }
        let mut atlases = Atlases::new();
        let mut bytes_left = USDZ_MAX_BYTES;
        for index in 0..materials.len() {
            let (before, material) = materials.split_at_mut(index);
            let material = &mut material[0];
            if material.faces.is_empty() {
                continue;
            }
            let uvs = material
                .faces
                .iter()
                .flat_map(|&face| mesh.triangles[face])
                .map(|vertex| mesh.uvs[vertex as usize]);
            material.atlas = Atlas::build(
                self,
                sculpt,
                &mesh.materials[index],
                mesh.material_srgb(index),
                uvs,
                &mut atlases,
                atlas::Options {
                    bytes_left,
                    include_mesh_maps: standalone,
                },
            )?;
            if let Some(atlas) = &material.atlas {
                let shared = before.iter().position(|other| {
                    other
                        .atlas
                        .as_ref()
                        .is_some_and(|other| Rc::ptr_eq(other, atlas))
                });
                material.source = shared.unwrap_or(index);
                if shared.is_some() {
                    continue;
                }
                bytes_left -= [&atlas.png, &atlas.packed, &atlas.normal, &atlas.occlusion]
                    .into_iter()
                    .flatten()
                    .map(Vec::len)
                    .sum::<usize>();
            }
        }

        let mut layer = LimitedOutput::new(bytes_left as u64, "USD scene layer");
        write_layer(&mut layer, &mesh, &materials, directory).map_err(|error| error.to_string())?;
        let mut assets = Vec::new();
        for (index, material) in materials.iter().enumerate() {
            if let Some(atlas) = material.atlas.as_ref().filter(|_| material.source == index) {
                for (kind, bytes) in [
                    (Texture::BaseColor, &atlas.png),
                    (Texture::MetallicRoughness, &atlas.packed),
                    (Texture::Normal, &atlas.normal),
                    (Texture::Occlusion, &atlas.occlusion),
                ] {
                    if let Some(bytes) = bytes {
                        assets.push((kind.filename(index), bytes.clone()));
                    }
                }
            }
        }
        Ok(UsdScene {
            layer: layer.bytes,
            directory: directory.into(),
            assets,
        })
    }
}

fn valid_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn write_layer(
    out: &mut LimitedOutput,
    mesh: &EvaluatedMesh<'_>,
    materials: &[Material],
    directory: &str,
) -> io::Result<()> {
    let positions: Vec<_> = mesh
        .positions
        .iter()
        .map(|point| point.map(narrow))
        .collect();
    for (face, (&triangle, &material)) in
        mesh.triangles.iter().zip(mesh.material_indices).enumerate()
    {
        let [a, b, c] = triangle.map(|i| positions[i as usize].map(f64::from));
        if normalize(cross(sub(b, a), sub(c, a))).is_none() {
            return Err(io::Error::other(format!(
                "USDZ triangle {face} collapses at float32 position precision"
            )));
        }
        if let Some(atlas) = &materials[material as usize].atlas {
            let original = triangle.map(|i| mesh.uvs[i as usize]);
            let mapped = original.map(|uv| export_uv(uv, Some(atlas)).map(f64::from));
            if area(original) != 0.0 && area(mapped) == 0.0 {
                return Err(io::Error::other(format!(
                    "USDZ triangle {face} collapses at float32 UV precision"
                )));
            }
        }
    }

    let mut used_materials = materials
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.faces.is_empty());
    let (_, first) = used_materials
        .next()
        .expect("validated mesh has a material");
    let single = used_materials.next().is_none();
    out.write_all(
        br#"#usda 1.0
(
    defaultPrim = "Model"
    metersPerUnit = 1
    upAxis = "Y"
)

def Xform "Model" {
    def Mesh "Mesh" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    ) {
        uniform token subdivisionScheme = "none"
        uniform token orientation = "rightHanded"
        uniform bool doubleSided = true
"#,
    )?;
    let [a, b, c] = mesh.bounds.min.map(narrow);
    let [d, e, f] = mesh.bounds.max.map(narrow);
    writeln!(
        out,
        "        float3[] extent = [({a:?}, {b:?}, {c:?}), ({d:?}, {e:?}, {f:?})]"
    )?;
    write_array(out, "point3f[] points", positions, |out, [x, y, z]| {
        write!(out, "({x:?}, {y:?}, {z:?})")
    })?;
    write_array(
        out,
        "normal3f[] normals",
        mesh.normals.iter().copied(),
        |out, normal| {
            let [x, y, z] = normalize(normal)
                .ok_or_else(|| io::Error::other("USDZ mesh has an invalid normal"))?
                .map(narrow);
            write!(out, "({x:?}, {y:?}, {z:?})")
        },
    )?;
    out.write_all(b" (\n            interpolation = \"vertex\"\n        )")?;
    write_array(out, "int[] faceVertexCounts", mesh.triangles, |out, _| {
        write!(out, "3")
    })?;
    write_array(
        out,
        "int[] faceVertexIndices",
        mesh.triangles,
        |out, [a, b, c]| write!(out, "{a}, {b}, {c}"),
    )?;
    let uvs =
        mesh.triangles
            .iter()
            .zip(mesh.material_indices)
            .flat_map(|(&triangle, &material)| {
                let atlas = materials[material as usize].atlas.as_deref();
                triangle.map(|vertex| export_uv(mesh.uvs[vertex as usize], atlas))
            });
    write_array(out, "texCoord2f[] primvars:st", uvs, |out, [u, v]| {
        write!(out, "({u:?}, {v:?})")
    })?;
    out.write_all(b" (\n            interpolation = \"faceVarying\"\n        )\n")?;

    if single {
        writeln!(
            out,
            "        rel material:binding = <{MATERIALS}/{}>",
            first.id
        )?;
    } else {
        out.write_all(
            b"        uniform token subsetFamily:materialBind:familyType = \"partition\"\n",
        )?;
        for material in materials.iter().filter(|m| !m.faces.is_empty()) {
            write_subset(out, &material.id, &material.faces)?;
        }
    }

    out.write_all(b"    }\n    def Scope \"Materials\" {\n")?;
    for (index, material) in materials
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.faces.is_empty())
    {
        write_material(out, mesh, material, index, directory)?;
    }
    out.write_all(b"    }\n}\n")
}

fn export_uv(original: Uv, atlas: Option<&Atlas>) -> [f32; 2] {
    atlas
        .map_or(original, |atlas| atlas.remap(original))
        .map(narrow)
}

fn area([[a, b], [c, d], [e, f]]: [Uv; 3]) -> f64 {
    (c - a) * (f - b) - (d - b) * (e - a)
}

fn narrow(value: f64) -> f32 {
    let value = value as f32;
    if value == 0.0 { 0.0 } else { value }
}

fn write_array<T>(
    out: &mut LimitedOutput,
    declaration: &str,
    values: impl IntoIterator<Item = T>,
    mut write_item: impl FnMut(&mut LimitedOutput, T) -> io::Result<()>,
) -> io::Result<()> {
    write!(out, "\n        {declaration} = [")?;
    for (index, value) in values.into_iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        out.write_all(b"\n            ")?;
        write_item(out, value)?;
    }
    out.write_all(b"\n        ]")
}

fn write_subset(out: &mut LimitedOutput, id: &str, faces: &[usize]) -> io::Result<()> {
    write!(
        out,
        r#"        def GeomSubset "{id}" (
            prepend apiSchemas = ["MaterialBindingAPI"]
        ) {{
            uniform token elementType = "face"
            uniform token familyName = "materialBind"
"#
    )?;
    write!(out, "            int[] indices = [")?;
    for (offset, face) in faces.iter().enumerate() {
        if offset != 0 {
            out.write_all(b", ")?;
        }
        write!(out, "{face}")?;
    }
    writeln!(
        out,
        "]\n            rel material:binding = <{MATERIALS}/{id}>\n        }}"
    )
}

fn write_material(
    out: &mut LimitedOutput,
    mesh: &EvaluatedMesh<'_>,
    material: &Material,
    index: usize,
    directory: &str,
) -> io::Result<()> {
    let id = &material.id;
    let path = format!("{MATERIALS}/{id}");
    let name = &mesh.materials[index];
    // JSON's quoted string syntax matches USDA for valid Sculpt material names.
    let name = serde_json::to_string(name).map_err(io::Error::other)?;
    write!(
        out,
        r#"        def Material "{id}" (
            displayName = {name}
        ) {{
            token outputs:surface.connect = <{path}/Surface.outputs:surface>
            def Shader "Surface" {{
                uniform token info:id = "UsdPreviewSurface"
"#
    )?;
    let surface = mesh.surface(index);
    let atlas = material.atlas.as_ref();
    let has_color = atlas.is_some_and(|atlas| atlas.png.is_some());
    if has_color {
        writeln!(
            out,
            "                color3f inputs:diffuseColor.connect = <{path}/BaseColor.outputs:rgb>"
        )?;
    } else {
        let [r, g, b] = mesh
            .material_colors
            .get(index)
            .copied()
            .flatten()
            .unwrap_or_else(|| mesh.material_srgb(index).map(srgb_to_linear))
            .map(narrow);
        writeln!(
            out,
            "                color3f inputs:diffuseColor = ({r:?}, {g:?}, {b:?})"
        )?;
    }
    let packed = atlas.is_some_and(|atlas| atlas.packed.is_some());
    let normal = atlas.is_some_and(|atlas| atlas.normal.is_some());
    let occlusion = atlas.is_some_and(|atlas| atlas.occlusion.is_some());
    if packed {
        writeln!(
            out,
            "                float inputs:roughness.connect = <{path}/MetallicRoughness.outputs:g>"
        )?;
        writeln!(
            out,
            "                float inputs:metallic.connect = <{path}/MetallicRoughness.outputs:b>"
        )?;
    } else {
        let [roughness, metallic] = surface.scalars();
        writeln!(
            out,
            "                float inputs:roughness = {roughness}\n                float inputs:metallic = {metallic}"
        )?;
    }
    if let Some(cutout) = surface.cutout.filter(|_| has_color) {
        writeln!(
            out,
            "                float inputs:opacity.connect = <{path}/BaseColor.outputs:a>\n                float inputs:opacityThreshold = {cutout}"
        )?;
    }
    if normal {
        writeln!(
            out,
            "                normal3f inputs:normal.connect = <{path}/Normal.outputs:rgb>"
        )?;
    }
    if occlusion {
        writeln!(
            out,
            "                float inputs:occlusion.connect = <{path}/Occlusion.outputs:r>"
        )?;
    }
    out.write_all(b"                token outputs:surface\n            }\n")?;
    if material.atlas.is_some() {
        out.write_all(
            br#"            def Shader "Texcoord" {
                uniform token info:id = "UsdPrimvarReader_float2"
                string inputs:varname = "st"
                float2 outputs:result
            }
"#,
        )?;
        for (present, kind) in [
            (has_color, Texture::BaseColor),
            (packed, Texture::MetallicRoughness),
            (normal, Texture::Normal),
            (occlusion, Texture::Occlusion),
        ] {
            if present {
                write_texture(out, &path, directory, material.source, kind, surface.wrap)?;
            }
        }
    }
    out.write_all(b"        }\n")
}

#[derive(Clone, Copy)]
enum Texture {
    BaseColor,
    MetallicRoughness,
    Normal,
    Occlusion,
}

impl Texture {
    fn filename(self, index: usize) -> String {
        let map = match self {
            Self::BaseColor => "base-color",
            Self::MetallicRoughness => "metallic-roughness",
            Self::Normal => "normal",
            Self::Occlusion => "occlusion",
        };
        format!("{map}-{index}.png")
    }
}

fn write_texture(
    out: &mut LimitedOutput,
    path: &str,
    directory: &str,
    index: usize,
    kind: Texture,
    wrap: Option<[TextureWrap; 2]>,
) -> io::Result<()> {
    let [wrap_s, wrap_t] = wrap
        .unwrap_or([TextureWrap::Clamp; 2])
        .map(|wrap| match wrap {
            TextureWrap::Repeat => "repeat",
            TextureWrap::Mirror => "mirror",
            TextureWrap::Clamp => "clamp",
        });
    let file = kind.filename(index);
    let (name, space, outputs) = match kind {
        Texture::BaseColor => (
            "BaseColor",
            "sRGB",
            "float3 outputs:rgb\n                float outputs:a",
        ),
        Texture::MetallicRoughness => (
            "MetallicRoughness",
            "raw",
            "float outputs:g\n                float outputs:b",
        ),
        Texture::Normal => (
            "Normal",
            "raw",
            "float4 inputs:scale = (2, 2, 2, 1)\n                float4 inputs:bias = (-1, -1, -1, 0)\n                float3 outputs:rgb",
        ),
        Texture::Occlusion => ("Occlusion", "raw", "float outputs:r"),
    };
    write!(
        out,
        r#"            def Shader "{name}" {{
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @{directory}/{file}@
                token inputs:sourceColorSpace = "{space}"
                float2 inputs:st.connect = <{path}/Texcoord.outputs:result>
                token inputs:wrapS = "{wrap_s}"
                token inputs:wrapT = "{wrap_t}"
                {outputs}
            }}
"#
    )
}

fn package(
    root: &str,
    scene: UsdScene,
    compression: CompressionMethod,
    alignment: u16,
) -> Result<Vec<u8>, String> {
    // Seekable writing patches local headers in-place and avoids ZIP data descriptors.
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(compression)
        .last_modified_time(zip::DateTime::default())
        .with_alignment(alignment);
    let mut add = |path: &str, data: &[u8]| -> Result<(), String> {
        archive
            .start_file(path, options)
            .map_err(|error| error.to_string())?;
        archive.write_all(data).map_err(|error| error.to_string())
    };
    add(root, &scene.layer)?;
    for (name, bytes) in &scene.assets {
        add(&format!("{}/{name}", scene.directory), bytes)?;
    }
    let bytes = archive
        .finish()
        .map_err(|error| error.to_string())?
        .into_inner();
    if bytes.len() > USDZ_MAX_BYTES {
        return Err("encoded USD archive exceeds 32 MiB".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use serde_json::json;
    use zip::ZipArchive;

    use super::*;

    fn texture_pixels(archive: &mut ZipArchive<Cursor<&[u8]>>, index: usize) -> Vec<u8> {
        let mut entry = archive.by_index(index).unwrap();
        let mut png = Vec::new();
        entry.read_to_end(&mut png).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(
            (frame.width, frame.height, frame.color_type),
            (1, 2, png::ColorType::Rgb)
        );
        pixels
    }

    #[test]
    fn exports_aligned_scene_and_packed_atlases_with_material_subsets() {
        let source = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\n\
            vt 0 0\nvt 1 0\nvt 0 1\nvt 1 1\nvt 0 2\n\
            usemtl Panel\nf 1/1 2/2 3/3\nf 2/3 4/4 3/5\n\
            usemtl ../\"Trim\"\nf 4/4 3/3 2/2\n";
        let mut doc = Document::from_obj(source).unwrap();
        doc.edit(&[
            json!({"op":"set_mesh","x":4,"y":-2,"z":1,"rotate_x":90}),
            json!({"op":"create_texture","material":"Panel","tile":1001,"width":1,"height":1,"background":"#804020"}),
            json!({"op":"create_texture","material":"Panel","tile":1011,"width":1,"height":1,"background":"#204060"}),
            json!({"op":"fill_texture_channel","material":"Panel","tile":1001,"layer":"base","channel":"roughness","value":0.2}),
            json!({"op":"fill_texture_channel","material":"Panel","tile":1001,"layer":"base","channel":"metallic","value":0.8}),
        ]).unwrap();

        let bytes = doc.export_usdz().unwrap();
        assert_eq!(bytes, doc.export_usdz().unwrap());
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        let entries = [
            ROOT,
            "textures/base-color-0.png",
            "textures/metallic-roughness-0.png",
        ];
        assert_eq!(archive.len(), entries.len());
        for (index, name) in entries.into_iter().enumerate() {
            let entry = archive.by_index(index).unwrap();
            assert_eq!(entry.name().unwrap(), name);
            assert_eq!(entry.compression(), CompressionMethod::Stored);
            assert!(entry.data_start().unwrap().is_multiple_of(64));
            // Compression, encryption, and data descriptors have no place in this package.
            let header = entry.header_start() as usize;
            let flags = u16::from_le_bytes(bytes[header + 6..header + 8].try_into().unwrap());
            assert_eq!(flags & 0b1001, 0);
        }
        let mut layer = String::new();
        archive
            .by_index(0)
            .unwrap()
            .read_to_string(&mut layer)
            .unwrap();
        assert!(layer.starts_with("#usda 1.0\n"));
        assert!(
            layer.contains("defaultPrim = \"Model\"\n    metersPerUnit = 1\n    upAxis = \"Y\"")
        );
        assert!(layer.contains("float3[] extent = [(4.0, -1.5, 0.5), (5.0, -1.5, 1.5)]"));
        assert!(layer.contains("(0.0, -1.0,"));
        assert!(layer.contains("(0.0, 0.0),\n            (1.0, 0.0),\n            (0.0, 0.5),"));
        assert!(layer.contains("int[] indices = [0, 1]"));
        assert!(layer.contains("int[] indices = [2]"));
        assert!(layer.contains("rel material:binding = </Model/Materials/Material_1>"));
        assert!(layer.contains("displayName = \"../\\\"Trim\\\"\""));
        assert!(layer.contains(
            "roughness.connect = </Model/Materials/Material_0/MetallicRoughness.outputs:g>"
        ));
        assert!(layer.contains(
            "metallic.connect = </Model/Materials/Material_0/MetallicRoughness.outputs:b>"
        ));
        assert_eq!(layer.matches("asset inputs:file = @textures/").count(), 2);
        assert_eq!(texture_pixels(&mut archive, 1), [32, 64, 96, 128, 64, 32]);
        assert_eq!(texture_pixels(&mut archive, 2), [255, 128, 0, 255, 51, 204]);
    }

    #[test]
    fn rejects_empty_and_collapsed_meshes() {
        let blank = Document::new(10, 10).unwrap();
        assert!(blank.export_usdz().unwrap_err().contains("no Sculpt mesh"));
        let scene = b"v 1000000000 0 0\nv 1000000001 0 0\nv 1000000000 1 0\nf 1 2 3\n";
        let doc = Document::from_obj(scene).unwrap();
        assert!(
            doc.export_usdz()
                .unwrap_err()
                .contains("float32 position precision")
        );
    }
}
