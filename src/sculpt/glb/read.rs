use serde::Deserialize;
use serde_json::Value;

pub(super) const MAX_JSON: usize = 2 * 1024 * 1024;

pub(super) fn read(bytes: &[u8]) -> Result<(Root, &[u8]), String> {
    if bytes.len() > super::GLB_MAX_BYTES {
        return Err("GLB exceeds the 32 MiB input limit".into());
    }
    let word = |offset: usize| {
        bytes
            .get(offset..offset + 4)
            .map(|data| u32::from_le_bytes(data.try_into().expect("four bytes")) as usize)
    };
    if bytes.get(..4) != Some(b"glTF") || word(4) != Some(2) || word(8) != Some(bytes.len()) {
        return Err("invalid binary glTF 2.0 header".into());
    }
    let json_len = word(12).ok_or("GLB lacks JSON metadata")?;
    if json_len > MAX_JSON || !json_len.is_multiple_of(4) || bytes.get(16..20) != Some(b"JSON") {
        return Err("invalid or oversized GLB JSON chunk".into());
    }
    let end = 20 + json_len;
    let metadata = bytes.get(20..end).ok_or("truncated GLB JSON")?;
    let bin_len = word(end).ok_or("GLB lacks a binary chunk")?;
    if !bin_len.is_multiple_of(4)
        || bytes.get(end + 4..end + 8) != Some(b"BIN\0")
        || (end + 8).checked_add(bin_len) != Some(bytes.len())
    {
        return Err("invalid GLB binary chunk length or type".into());
    }
    let root: Root = serde_json::from_slice(metadata)
        .map_err(|error| format!("invalid or unsupported GLB metadata: {error}"))?;
    let binary = &bytes[end + 8..];
    if root.asset.version != "2.0"
        || root
            .asset
            .min_version
            .as_deref()
            .is_some_and(|s| s != "2.0")
        || root.buffers.len() != 1
        || root.buffers[0].byte_length > bin_len
        || bin_len - root.buffers[0].byte_length > 3
    {
        return Err("GLB requires glTF 2.0 and exactly one self-contained binary buffer".into());
    }
    let (binary, padding) = binary.split_at(root.buffers[0].byte_length);
    if padding.iter().any(|&byte| byte != 0) {
        return Err("invalid GLB binary padding".into());
    }
    for view in &root.buffer_views {
        view.range(binary)?;
    }
    for image in &root.images {
        let view = root
            .buffer_views
            .get(image.buffer_view)
            .ok_or("invalid GLB image bufferView")?;
        if view.byte_stride.is_some() {
            return Err("GLB image bufferView cannot be strided".into());
        }
    }
    for texture in &root.textures {
        if texture.source >= root.images.len()
            || texture
                .sampler
                .is_some_and(|index| index >= root.samplers.len())
        {
            return Err("invalid GLB texture source or sampler".into());
        }
    }
    for material in &root.materials {
        let pbr = &material.pbr_metallic_roughness;
        pbr.factors()?;
        let slots = [&material.normal, &material.occlusion, &material.emissive];
        if slots
            .into_iter()
            .flatten()
            .any(|slot| slot.index >= root.textures.len())
            || [&pbr.base_color_texture, &pbr.metallic_roughness_texture]
                .into_iter()
                .flatten()
                .any(|slot| slot.index >= root.textures.len())
        {
            return Err("invalid GLB material texture reference".into());
        }
    }
    Ok((root, binary))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Root {
    asset: Asset,
    #[serde(default)]
    pub(super) scene: usize,
    pub(super) scenes: Vec<Scene>,
    pub(super) nodes: Vec<Node>,
    pub(super) meshes: Vec<Mesh>,
    #[serde(default)]
    pub(super) animations: Vec<Animation>,
    pub(super) accessors: Vec<Accessor>,
    pub(super) buffer_views: Vec<View>,
    buffers: Vec<Buffer>,
    #[serde(default)]
    pub(super) materials: Vec<Material>,
    #[serde(default)]
    pub(super) textures: Vec<Texture>,
    #[serde(default)]
    pub(super) images: Vec<Image>,
    #[serde(default)]
    pub(super) samplers: Vec<Sampler>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Asset {
    version: String,
    min_version: Option<String>,
    #[serde(rename = "generator")]
    _generator: Option<String>,
    #[serde(rename = "copyright")]
    _copyright: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Extras {
    #[serde(rename = "extras")]
    _extras: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scene {
    pub(super) nodes: Vec<usize>,
    #[serde(rename = "name")]
    _name: Option<String>,
    pub(super) extras: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Animation {
    pub(super) name: Option<String>,
    pub(super) channels: Vec<Channel>,
    pub(super) samplers: Vec<AnimationSampler>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnimationSampler {
    pub(super) input: usize,
    pub(super) output: usize,
    pub(super) interpolation: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Channel {
    pub(super) sampler: usize,
    pub(super) target: Target,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub(super) node: usize,
    pub(super) path: String,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Node {
    pub(super) mesh: Option<usize>,
    #[serde(default)]
    pub(super) children: Vec<usize>,
    pub(super) translation: Option<[f64; 3]>,
    pub(super) rotation: Option<[f64; 4]>,
    pub(super) scale: Option<[f64; 3]>,
    pub(super) matrix: Option<[f64; 16]>,
    pub(super) name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mesh {
    pub(super) primitives: Vec<Primitive>,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Primitive {
    pub(super) attributes: Attributes,
    pub(super) indices: Option<usize>,
    pub(super) material: Option<usize>,
    pub(super) mode: Option<u32>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Attributes {
    #[serde(rename = "POSITION")]
    pub(super) position: usize,
    #[serde(rename = "NORMAL")]
    pub(super) normal: usize,
    #[serde(rename = "TEXCOORD_0")]
    pub(super) uv: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Accessor {
    pub(super) buffer_view: usize,
    #[serde(default)]
    pub(super) byte_offset: usize,
    pub(super) component_type: u32,
    pub(super) count: usize,
    #[serde(rename = "type")]
    pub(super) kind: String,
    #[serde(default)]
    pub(super) normalized: bool,
    #[serde(rename = "min")]
    _min: Option<Vec<f64>>,
    #[serde(rename = "max")]
    _max: Option<Vec<f64>>,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct View {
    buffer: usize,
    #[serde(default)]
    pub(super) byte_offset: usize,
    byte_length: usize,
    pub(super) byte_stride: Option<usize>,
    #[serde(rename = "target")]
    _target: Option<u32>,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

impl View {
    pub(super) fn range<'a>(&self, bin: &'a [u8]) -> Result<&'a [u8], String> {
        if self.buffer != 0
            || !self.byte_offset.is_multiple_of(4)
            || self.byte_length == 0
            || self
                .byte_stride
                .is_some_and(|stride| !(4..=252).contains(&stride) || !stride.is_multiple_of(4))
        {
            return Err("invalid GLB bufferView".into());
        }
        let end = self
            .byte_offset
            .checked_add(self.byte_length)
            .ok_or("invalid GLB bufferView length")?;
        bin.get(self.byte_offset..end)
            .ok_or_else(|| "GLB bufferView exceeds its binary buffer".into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Buffer {
    byte_length: usize,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Material {
    pub(super) name: Option<String>,
    pub(super) alpha_mode: Option<String>,
    #[serde(default)]
    pub(super) pbr_metallic_roughness: Pbr,
    #[serde(rename = "alphaCutoff")]
    _alpha_cutoff: Option<f64>,
    #[serde(rename = "doubleSided")]
    pub(super) double_sided: Option<bool>,
    emissive_factor: Option<[f64; 3]>,
    #[serde(rename = "normalTexture")]
    normal: Option<IgnoredTexture>,
    #[serde(rename = "occlusionTexture")]
    occlusion: Option<IgnoredTexture>,
    #[serde(rename = "emissiveTexture")]
    emissive: Option<IgnoredTexture>,
    #[serde(flatten)]
    _extras: Option<Extras>,
}

impl Material {
    pub(super) fn validate_scene_maps(&self) -> Result<(), String> {
        if self.normal.is_some()
            || self.occlusion.is_some()
            || self.emissive.is_some()
            || self
                .emissive_factor
                .is_some_and(|factor| factor != [0.0; 3])
        {
            return Err(
                "Sculpt scene GLB import cannot preserve normal, occlusion or emissive maps".into(),
            );
        }
        let pbr = &self.pbr_metallic_roughness;
        if pbr.metallic_roughness_texture.is_none() && pbr.factors()? != [1.0, 0.0] {
            return Err(
                "Sculpt scene GLB import requires default Sculpt scalar factors or a packed map"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Pbr {
    pub(super) base_color_factor: Option<[f64; 4]>,
    pub(super) base_color_texture: Option<TextureInfo>,
    metallic_factor: Option<f64>,
    roughness_factor: Option<f64>,
    pub(super) metallic_roughness_texture: Option<TextureInfo>,
}

impl Pbr {
    pub(super) fn factors(&self) -> Result<[f64; 2], String> {
        let factors = [
            self.roughness_factor.unwrap_or(1.0),
            self.metallic_factor.unwrap_or(1.0),
        ];
        if !factors.iter().all(|value| (0.0..=1.0).contains(value)) {
            return Err("GLB metallic and roughness factors must be in 0..=1".into());
        }
        Ok(factors)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct IgnoredTexture {
    index: usize,
    #[serde(rename = "texCoord")]
    _tex_coord: Option<usize>,
    #[serde(rename = "scale")]
    _scale: Option<f64>,
    #[serde(rename = "strength")]
    _strength: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct TextureInfo {
    pub(super) index: usize,
    #[serde(default)]
    pub(super) tex_coord: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Texture {
    pub(super) source: usize,
    pub(super) sampler: Option<usize>,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Image {
    pub(super) buffer_view: usize,
    pub(super) mime_type: String,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Sampler {
    pub(super) wrap_s: Option<u32>,
    pub(super) wrap_t: Option<u32>,
    #[serde(rename = "magFilter")]
    pub(super) mag_filter: Option<u32>,
    #[serde(rename = "minFilter")]
    pub(super) min_filter: Option<u32>,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(flatten)]
    _extras: Extras,
}
