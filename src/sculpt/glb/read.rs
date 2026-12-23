//! Reads the container and metadata of one self-contained binary glTF 2.0 file.
//!
//! glTF calls an extension optional unless the file lists it as required. This
//! reader keeps to that rule: it opens the file, and records in [`Skipped`]
//! each part of the file that Sculpt does not use. It refuses only a file that
//! it cannot show correctly, and names the part that is the problem.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

pub(super) const MAX_JSON: usize = 8 * 1024 * 1024;
const MAX_EXAMPLES: usize = 3;

/// One kind of content in a model file that Sculpt opened without using it.
#[derive(Clone, Debug, Serialize)]
pub struct SkippedFeature {
    pub feature: String,
    pub count: usize,
    /// The first places in the file that use the feature.
    pub at: Vec<String>,
    /// What the difference is in Sculpt, or what to do about it.
    pub effect: &'static str,
}

#[derive(Default)]
pub(super) struct Skipped(BTreeMap<String, SkippedFeature>);

impl Skipped {
    pub(super) fn add(&mut self, feature: &str, at: String, effect: &'static str) {
        let entry = self
            .0
            .entry(feature.into())
            .or_insert_with(|| SkippedFeature {
                feature: feature.into(),
                count: 0,
                at: Vec::new(),
                effect,
            });
        entry.count += 1;
        if entry.at.len() < MAX_EXAMPLES && !entry.at.contains(&at) {
            entry.at.push(at);
        }
    }

    pub(super) fn finish(self) -> Vec<SkippedFeature> {
        self.0.into_values().collect()
    }
}

/// Extensions whose data this reader applies.
const APPLIED: [&str; 2] = ["KHR_mesh_quantization", "KHR_texture_transform"];

fn extension_effect(name: &str) -> &'static str {
    match name {
        "KHR_materials_unlit" => {
            "The material is lit like the others. Render with --view color to see it without light."
        }
        "KHR_lights_punctual" => "The lights are not imported. Add lights with edit-lighting.",
        "KHR_materials_variants" => "Only the default material variant is shown.",
        "KHR_draco_mesh_compression" | "EXT_meshopt_compression" => {
            "The uncompressed copy of the geometry is used."
        }
        "KHR_texture_basisu" | "EXT_texture_webp" | "EXT_texture_avif" => {
            "The PNG or JPEG copy of the texture is used."
        }
        "KHR_animation_pointer" => "Only node motion can be animated.",
        name if name.starts_with("KHR_materials_") => {
            "The surface is drawn from base color, roughness and metallic alone."
        }
        _ => "The data of this extension is not used.",
    }
}

fn required_extension_advice(name: &str) -> &'static str {
    match name {
        "KHR_draco_mesh_compression" | "EXT_meshopt_compression" => {
            "Export the model again without mesh compression."
        }
        "KHR_texture_basisu" | "EXT_texture_webp" | "EXT_texture_avif" => {
            "Export the model again with PNG or JPEG textures."
        }
        _ => "Export the model again without this extension.",
    }
}

/// The name of one array entry for a message, such as `nodes[4] "Head"`.
pub(super) fn label(array: &str, index: usize, name: Option<&str>) -> String {
    match name {
        Some(name) => format!("{array}[{index}] {name:?}"),
        None => format!("{array}[{index}]"),
    }
}

fn find_extensions(value: &Value, at: &str, skipped: &mut Skipped) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                match (key.as_str(), value) {
                    ("extras", _) => {}
                    ("extensions", Value::Object(extensions)) => {
                        for name in extensions.keys() {
                            if !APPLIED.contains(&name.as_str()) {
                                skipped.add(name, at.into(), extension_effect(name));
                            }
                        }
                    }
                    _ => find_extensions(value, at, skipped),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                find_extensions(item, at, skipped);
            }
        }
        _ => {}
    }
}

/// Splits a GLB into its JSON metadata and its binary data.
fn chunks(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    if bytes.len() > super::GLB_MAX_BYTES {
        return Err(format!(
            "The GLB is {} bytes and Sculpt opens at most {} (32 MiB). Export it with smaller textures or fewer parts.",
            bytes.len(),
            super::GLB_MAX_BYTES
        ));
    }
    let word = |offset: usize| {
        bytes
            .get(offset..offset + 4)
            .map(|data| u32::from_le_bytes(data.try_into().expect("four bytes")) as usize)
    };
    if bytes.get(..4) != Some(b"glTF") {
        return Err("This is not a binary glTF file: it does not start with \"glTF\". Export the model as .glb, not as .gltf.".into());
    }
    if word(4) != Some(2) {
        return Err(format!(
            "The GLB has version {} and Sculpt reads version 2.",
            word(4).unwrap_or_default()
        ));
    }
    if word(8) != Some(bytes.len()) {
        return Err(format!(
            "The GLB header gives {} bytes but the file has {}. The file is incomplete or damaged.",
            word(8).unwrap_or_default(),
            bytes.len()
        ));
    }
    let (mut json, mut binary) = (None, None);
    let mut offset = 12;
    while offset < bytes.len() {
        let chunk = word(offset)
            .and_then(|length| bytes.get(offset + 8..(offset + 8).checked_add(length)?))
            .ok_or(
                "A chunk of the GLB is longer than the file. The file is incomplete or damaged.",
            )?;
        // A reader must ignore chunk types that it does not know.
        match &bytes[offset + 4..offset + 8] {
            b"JSON" if json.is_none() => json = Some(chunk),
            b"BIN\0" if binary.is_none() => binary = Some(chunk),
            _ => {}
        }
        offset += 8 + chunk.len();
    }
    let json = json.ok_or("The GLB has no JSON chunk")?;
    if json.len() > MAX_JSON {
        return Err(format!(
            "The metadata of the GLB is {} bytes and Sculpt reads at most {MAX_JSON}",
            json.len()
        ));
    }
    Ok((json, binary.unwrap_or_default()))
}

pub(super) fn read(bytes: &[u8]) -> Result<(Root, &[u8], Skipped), String> {
    let (json, binary) = chunks(bytes)?;
    let mut json: Value = serde_json::from_slice(json)
        .map_err(|error| format!("The metadata of the GLB is not valid JSON: {error}"))?;
    let asset: Asset = field(&mut json, "asset")?;
    if asset.min_version.as_deref().unwrap_or(&asset.version) != "2.0"
        && !asset.version.starts_with("2.")
    {
        return Err(format!(
            "The GLB needs glTF {} and Sculpt reads glTF 2.0",
            asset.min_version.unwrap_or(asset.version)
        ));
    }
    let required: Vec<String> = field(&mut json, "extensionsRequired")?;
    if let Some(name) = required
        .iter()
        .find(|name| !APPLIED.contains(&name.as_str()))
    {
        return Err(format!(
            "The model requires the glTF extension {name:?}, which Sculpt cannot read. {}",
            required_extension_advice(name)
        ));
    }

    let mut skipped = Skipped::default();
    let _: Vec<String> = field(&mut json, "extensionsUsed")?;
    let root = Root {
        generator: asset.generator,
        scene: field(&mut json, "scene")?,
        scenes: list(&mut json, "scenes", &mut skipped)?,
        nodes: list(&mut json, "nodes", &mut skipped)?,
        meshes: list(&mut json, "meshes", &mut skipped)?,
        skins: list(&mut json, "skins", &mut skipped)?,
        animations: list(&mut json, "animations", &mut skipped)?,
        accessors: list(&mut json, "accessors", &mut skipped)?,
        buffer_views: list(&mut json, "bufferViews", &mut skipped)?,
        materials: list(&mut json, "materials", &mut skipped)?,
        textures: list(&mut json, "textures", &mut skipped)?,
        images: list(&mut json, "images", &mut skipped)?,
        samplers: list(&mut json, "samplers", &mut skipped)?,
    };
    for index in 0..json["cameras"].as_array().map_or(0, Vec::len) {
        skipped.add(
            "cameras",
            label("cameras", index, json["cameras"][index]["name"].as_str()),
            "The cameras are not imported. Set the view with the render options or add-camera.",
        );
    }
    let buffers: Vec<Buffer> = list(&mut json, "buffers", &mut skipped)?;
    if buffers.len() > 1 || buffers.first().is_some_and(|buffer| buffer.uri.is_some()) {
        return Err("The GLB keeps its geometry in another file. Export it again with all data embedded in one .glb.".into());
    }
    let length = buffers.first().map_or(0, |buffer| buffer.byte_length);
    let binary = binary.get(..length).ok_or_else(|| {
        format!(
            "buffers[0] needs {length} bytes but the GLB holds {}. The file is incomplete or damaged.",
            binary.len()
        )
    })?;
    Ok((root, binary, skipped))
}

fn field<T: DeserializeOwned + Default>(json: &mut Value, name: &str) -> Result<T, String> {
    match json.get_mut(name).map(Value::take) {
        None => Ok(T::default()),
        Some(value) => {
            serde_json::from_value(value).map_err(|error| format!("GLB {name:?}: {error}"))
        }
    }
}

fn list<T: DeserializeOwned>(
    json: &mut Value,
    name: &str,
    skipped: &mut Skipped,
) -> Result<Vec<T>, String> {
    field::<Vec<Value>>(json, name)?
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let at = label(name, index, value["name"].as_str());
            find_extensions(&value, &at, skipped);
            serde_json::from_value(value).map_err(|error| format!("GLB {at}: {error}"))
        })
        .collect()
}

pub(super) struct Root {
    pub(super) generator: Option<String>,
    pub(super) scene: usize,
    pub(super) scenes: Vec<Scene>,
    pub(super) nodes: Vec<Node>,
    pub(super) meshes: Vec<Mesh>,
    pub(super) skins: Vec<Skin>,
    pub(super) animations: Vec<Animation>,
    pub(super) accessors: Vec<Accessor>,
    pub(super) buffer_views: Vec<View>,
    pub(super) materials: Vec<Material>,
    pub(super) textures: Vec<Texture>,
    pub(super) images: Vec<Image>,
    pub(super) samplers: Vec<Sampler>,
}

impl Root {
    pub(super) fn node_label(&self, index: usize) -> String {
        let name = self.nodes.get(index).and_then(|node| node.name.as_deref());
        label("nodes", index, name)
    }

    pub(super) fn skin_label(&self, index: usize) -> String {
        let name = self.skins.get(index).and_then(|skin| skin.name.as_deref());
        label("skins", index, name)
    }

    pub(super) fn mesh_label(&self, index: usize) -> String {
        let name = self.meshes.get(index).and_then(|mesh| mesh.name.as_deref());
        label("meshes", index, name)
    }

    pub(super) fn material_label(&self, index: usize) -> String {
        let material = self.materials.get(index);
        label(
            "materials",
            index,
            material.and_then(|material| material.name.as_deref()),
        )
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Asset {
    version: String,
    min_version: Option<String>,
    generator: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Scene {
    #[serde(default)]
    pub(super) nodes: Vec<usize>,
    pub(super) extras: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Skin {
    pub(super) name: Option<String>,
    pub(super) joints: Vec<usize>,
    pub(super) inverse_bind_matrices: Option<usize>,
}

#[derive(Deserialize)]
pub(super) struct Animation {
    pub(super) name: Option<String>,
    pub(super) channels: Vec<Channel>,
    pub(super) samplers: Vec<AnimationSampler>,
}

#[derive(Deserialize)]
pub(super) struct AnimationSampler {
    pub(super) input: usize,
    pub(super) output: usize,
    pub(super) interpolation: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Channel {
    pub(super) sampler: usize,
    pub(super) target: Target,
}

#[derive(Deserialize)]
pub(super) struct Target {
    pub(super) node: Option<usize>,
    pub(super) path: String,
}

#[derive(Deserialize)]
pub(super) struct Node {
    pub(super) mesh: Option<usize>,
    pub(super) skin: Option<usize>,
    #[serde(default)]
    pub(super) children: Vec<usize>,
    pub(super) translation: Option<[f64; 3]>,
    pub(super) rotation: Option<[f64; 4]>,
    pub(super) scale: Option<[f64; 3]>,
    pub(super) matrix: Option<[f64; 16]>,
    pub(super) weights: Option<Vec<f64>>,
    pub(super) name: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Mesh {
    pub(super) primitives: Vec<Primitive>,
    pub(super) weights: Option<Vec<f64>>,
    pub(super) name: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Primitive {
    pub(super) attributes: BTreeMap<String, usize>,
    pub(super) indices: Option<usize>,
    pub(super) material: Option<usize>,
    pub(super) mode: Option<u32>,
    #[serde(default)]
    pub(super) targets: Vec<BTreeMap<String, usize>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Accessor {
    pub(super) buffer_view: Option<usize>,
    #[serde(default)]
    pub(super) byte_offset: usize,
    pub(super) component_type: u32,
    pub(super) count: usize,
    #[serde(rename = "type")]
    pub(super) kind: String,
    #[serde(default)]
    pub(super) normalized: bool,
    pub(super) sparse: Option<Sparse>,
}

/// Replacement values for some elements of an accessor.
#[derive(Deserialize)]
pub(super) struct Sparse {
    pub(super) count: usize,
    pub(super) indices: SparsePart,
    pub(super) values: SparsePart,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SparsePart {
    pub(super) buffer_view: usize,
    #[serde(default)]
    pub(super) byte_offset: usize,
    #[serde(default)]
    pub(super) component_type: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct View {
    #[serde(default)]
    pub(super) byte_offset: usize,
    byte_length: usize,
    pub(super) byte_stride: Option<usize>,
}

impl View {
    pub(super) fn range<'a>(&self, bin: &'a [u8]) -> Result<&'a [u8], String> {
        self.byte_offset
            .checked_add(self.byte_length)
            .and_then(|end| bin.get(self.byte_offset..end))
            .ok_or_else(|| "its bufferView ends after the binary data".into())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Buffer {
    byte_length: usize,
    uri: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Material {
    pub(super) name: Option<String>,
    pub(super) alpha_mode: Option<String>,
    pub(super) alpha_cutoff: Option<f64>,
    #[serde(default)]
    pub(super) pbr_metallic_roughness: Pbr,
    pub(super) double_sided: Option<bool>,
    pub(super) emissive_factor: Option<[f64; 3]>,
    pub(super) normal_texture: Option<TextureInfo>,
    pub(super) occlusion_texture: Option<TextureInfo>,
    pub(super) emissive_texture: Option<TextureInfo>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct Pbr {
    pub(super) base_color_factor: Option<[f64; 4]>,
    pub(super) base_color_texture: Option<TextureInfo>,
    metallic_factor: Option<f64>,
    roughness_factor: Option<f64>,
    pub(super) metallic_roughness_texture: Option<TextureInfo>,
}

impl Pbr {
    /// Roughness and metallic, clamped to the range that glTF allows.
    pub(super) fn factors(&self) -> [f64; 2] {
        [self.roughness_factor, self.metallic_factor]
            .map(|factor| factor.unwrap_or(1.0).clamp(0.0, 1.0))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextureInfo {
    pub(super) index: usize,
    #[serde(default)]
    pub(super) tex_coord: usize,
    #[serde(default)]
    extensions: TextureExtensions,
}

#[derive(Default, Deserialize)]
struct TextureExtensions {
    #[serde(rename = "KHR_texture_transform")]
    transform: Option<TextureTransform>,
}

/// Moves, turns and scales texture coordinates before the texture is read.
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct TextureTransform {
    offset: [f64; 2],
    rotation: f64,
    scale: [f64; 2],
    tex_coord: Option<usize>,
}

impl Default for TextureTransform {
    fn default() -> Self {
        Self {
            offset: [0.0; 2],
            rotation: 0.0,
            scale: [1.0; 2],
            tex_coord: None,
        }
    }
}

impl TextureInfo {
    pub(super) fn uv_set(&self) -> usize {
        self.transform().tex_coord.unwrap_or(self.tex_coord)
    }

    pub(super) fn transform(&self) -> TextureTransform {
        self.extensions.transform.unwrap_or_default()
    }
}

impl TextureTransform {
    pub(super) fn apply(self, [u, v]: [f64; 2]) -> [f64; 2] {
        let (sine, cosine) = self.rotation.sin_cos();
        let [u, v] = [u * self.scale[0], v * self.scale[1]];
        [
            cosine * u + sine * v + self.offset[0],
            cosine * v - sine * u + self.offset[1],
        ]
    }
}

#[derive(Deserialize)]
pub(super) struct Texture {
    pub(super) source: Option<usize>,
    pub(super) sampler: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Image {
    pub(super) buffer_view: Option<usize>,
    pub(super) name: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Sampler {
    pub(super) wrap_s: Option<u32>,
    pub(super) wrap_t: Option<u32>,
}
