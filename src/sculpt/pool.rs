use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use sha2::{Digest, Sha256};

use super::{
    MAX_COORD, MAX_MATERIALS, MAX_UV, Mesh, MeshTransform, Sculpt, Summary, bounded, cross,
    density::{DENSE_MAX_TRIANGLES, DENSE_MAX_VERTICES},
    normalize,
    obj::material_name_valid,
    rigging::data::RigData,
    sub, vertex_key,
};

const MAGIC: &[u8] = b"LIRISMESH\x01";
const MAX_BYTES: usize =
    MAGIC.len() + 13 + 64 * DENSE_MAX_VERTICES + 16 * DENSE_MAX_TRIANGLES + 132 * MAX_MATERIALS;

#[derive(Clone, Debug)]
pub(super) struct MeshAsset {
    bytes: Arc<[u8]>,
    pub(super) mesh: Arc<Mesh>,
    pub(super) summary: Arc<Summary>,
    pub(super) material_tiles: Arc<Vec<Vec<u32>>>,
}

impl MeshAsset {
    pub(super) fn new(mesh: Mesh) -> Result<(String, Self), String> {
        let bytes = encode(&mesh);
        let digest = digest(&bytes);
        let (summary, material_tiles) = mesh.summarize()?;
        Ok((
            digest,
            Self {
                bytes: bytes.into(),
                mesh: Arc::new(mesh),
                summary: Arc::new(summary),
                material_tiles: Arc::new(material_tiles),
            },
        ))
    }

    pub(super) fn new_checked(mesh: Mesh) -> Result<(String, Self), String> {
        if !(3..=DENSE_MAX_VERTICES).contains(&mesh.positions.len())
            || mesh.positions.len() != mesh.normals.len()
            || mesh.positions.len() != mesh.uvs.len()
            || !(1..=DENSE_MAX_TRIANGLES).contains(&mesh.triangles.len())
            || mesh.triangles.len() != mesh.material_indices.len()
            || !(1..=MAX_MATERIALS).contains(&mesh.materials.len())
            || mesh.materials.iter().any(|name| !material_name_valid(name))
        {
            return Err("invalid Sculpt mesh buffers".into());
        }
        let bytes = encode(&mesh);
        let id = digest(&bytes);
        Ok((id, Self::load(bytes)?))
    }

    fn load(bytes: Vec<u8>) -> Result<Self, String> {
        let mesh = decode(&bytes)?;
        let (summary, material_tiles) = mesh.summarize()?;
        Ok(Self {
            bytes: bytes.into(),
            mesh: Arc::new(mesh),
            summary: Arc::new(summary),
            material_tiles: Arc::new(material_tiles),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MeshRecord {
    asset: String,
    mesh: String,
}

/// Meshes, and the skins and motion clips of their rigs, stored by digest.
#[derive(Clone, Debug, Default)]
pub(crate) struct MeshPool(
    pub(super) BTreeMap<String, MeshAsset>,
    pub(super) BTreeMap<String, RigData>,
);

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct EncodedMesh<'a>(&'a [u8]);

impl Serialize for EncodedMesh<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(self.0, &STANDARD))
    }
}

impl Serialize for MeshPool {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Record<'a> {
            asset: &'a str,
            mesh: EncodedMesh<'a>,
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len() + self.1.len()))?;
        for (asset, bytes) in self.records() {
            seq.serialize_element(&Record {
                asset,
                mesh: EncodedMesh(bytes),
            })?;
        }
        seq.end()
    }
}

impl MeshPool {
    fn records(&self) -> impl Iterator<Item = (&String, &[u8])> {
        let meshes = self.0.iter().map(|(id, data)| (id, &data.bytes[..]));
        meshes.chain(self.1.iter().map(|(id, data)| (id, data.bytes())))
    }

    pub(crate) fn from_records(records: Vec<MeshRecord>) -> Result<Self, String> {
        let mut assets = BTreeMap::new();
        let mut rigs = BTreeMap::new();
        for MeshRecord { asset, mesh } in records {
            if asset.len() != 64
                || !asset
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                || assets.contains_key(&asset)
                || rigs.contains_key(&asset)
            {
                return Err(format!("invalid or duplicate mesh asset {asset:?}"));
            }
            if mesh.len() > base64::encoded_len(MAX_BYTES, true).expect("bounded mesh") {
                return Err("embedded mesh exceeds the asset byte limit".into());
            }
            let bytes = STANDARD
                .decode(mesh)
                .map_err(|error| format!("invalid embedded mesh encoding: {error}"))?;
            if digest(&bytes) != asset {
                return Err(format!("mesh asset {asset:?} does not match its digest"));
            }
            if bytes.starts_with(MAGIC) {
                assets.insert(asset, MeshAsset::load(bytes)?);
            } else {
                let data = RigData::load(bytes)?.ok_or(INVALID)?;
                rigs.insert(asset, data);
            }
        }
        Ok(Self(assets, rigs))
    }

    pub(super) fn rig_data(&self, id: &str) -> Result<&RigData, String> {
        self.1
            .get(id)
            .ok_or_else(|| format!("missing rig asset {id:?}"))
    }

    pub(super) fn get(&self, id: &str) -> Result<&MeshAsset, String> {
        self.0
            .get(id)
            .ok_or_else(|| format!("missing mesh asset {id:?}"))
    }

    pub(crate) fn referenced_by<'a>(
        &self,
        sculpt: impl IntoIterator<Item = &'a Sculpt>,
    ) -> Result<Self, String> {
        let mut references = BTreeMap::new();
        let mut rigs = BTreeMap::new();
        for sculpt in sculpt {
            for id in sculpt.rig.iter().flat_map(|rig| rig.assets()) {
                rigs.insert(id.to_owned(), self.rig_data(id)?.clone());
            }
            references.insert(sculpt.asset.clone(), self.get(&sculpt.asset)?.clone());
            if let Some(source) = &sculpt.bake_source {
                references.insert(source.asset().into(), self.get(source.asset())?.clone());
            }
            if let Some(recipe) = &sculpt.geometry {
                references.insert(recipe.asset().into(), self.get(recipe.asset())?.clone());
            }
        }
        Ok(Self(references, rigs))
    }

    pub(crate) fn validate_loaded_state(&self, sculpt: &mut Sculpt) -> Result<(), String> {
        let asset = self.get(&sculpt.asset)?;
        sculpt.transform.validate()?;
        if let Some(source) = &sculpt.bake_source {
            source.validate(self)?;
        }
        if let Some(recipe) = &sculpt.geometry {
            recipe.validate()?;
            self.get(recipe.asset())?;
        }
        if let Some(rig) = &sculpt.rig {
            if rig.bound() && sculpt.organic_enabled() {
                return Err("A bound skin cannot carry unbaked brush strokes".into());
            }
            rig.validate(&sculpt.asset, &asset.mesh, self)?;
        }
        let mut summary = (*asset.summary).clone();
        if sculpt.transform != MeshTransform::default() {
            summary.bounds = asset
                .mesh
                .evaluated_bounds(&sculpt.transform.evaluation(summary.bounds.center()))?;
        }
        let close =
            |a: f64, b: f64| (a - b).abs() <= 64.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0);
        let bounds_match = [summary.bounds.min, summary.bounds.max]
            .into_iter()
            .flatten()
            .zip(
                [sculpt.summary.bounds.min, sculpt.summary.bounds.max]
                    .into_iter()
                    .flatten(),
            )
            .all(|(a, b)| close(a, b));
        let overlap_matches = match (summary.overlap_ratio, sculpt.summary.overlap_ratio) {
            (Some(a), Some(b)) => (0.0..=1.0).contains(&b) && close(a, b),
            (None, None) => true,
            _ => false,
        };
        let mut stored = sculpt.summary.clone();
        stored.bounds = summary.bounds;
        stored.overlap_ratio = summary.overlap_ratio;
        if !bounds_match || !overlap_matches || stored != summary {
            return Err("Sculpt summary does not match its mesh and transform".into());
        }
        if sculpt
            .material_tiles
            .as_deref()
            .is_some_and(|tiles| tiles != asset.material_tiles.as_ref())
        {
            return Err("Sculpt material tiles do not match the mesh UVs".into());
        }
        sculpt.material_tiles = Some(Arc::clone(&asset.material_tiles));
        sculpt.validate_textures()?;
        sculpt.validate_material_colors()?;
        sculpt.validate_surfaces()?;
        sculpt.summary = summary;
        Ok(())
    }

    pub(crate) fn merge(&mut self, other: &Self) {
        for (id, data) in &other.0 {
            self.0.entry(id.clone()).or_insert_with(|| data.clone());
        }
        for (id, data) in &other.1 {
            self.1.entry(id.clone()).or_insert_with(|| data.clone());
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty() && self.1.is_empty()
    }

    pub(crate) fn field_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        b",\"mesh_assets\":[]".len() + self.0.len() + self.1.len() - 1
            + self
                .records()
                .map(|(id, bytes)| {
                    b"{\"asset\":\"\",\"mesh\":\"\"}".len()
                        + id.len()
                        + base64::encoded_len(bytes.len(), true).expect("bounded mesh")
                })
                .sum::<usize>()
    }
}

fn encode(mesh: &Mesh) -> Vec<u8> {
    let mut output = Vec::with_capacity(
        MAGIC.len() + 13 + 64 * mesh.positions.len() + 16 * mesh.triangles.len(),
    );
    output.extend_from_slice(MAGIC);
    output.push(u8::from(mesh.uv_generated));
    for count in [
        mesh.positions.len(),
        mesh.triangles.len(),
        mesh.materials.len(),
    ] {
        output.extend_from_slice(&(count as u32).to_le_bytes());
    }
    for ((position, uv), normal) in mesh.positions.iter().zip(&mesh.uvs).zip(&mesh.normals) {
        for value in position.iter().chain(uv).chain(normal) {
            output.extend_from_slice(&value.to_le_bytes());
        }
    }
    for (triangle, material) in mesh.triangles.iter().zip(&mesh.material_indices) {
        for value in triangle.iter().chain([material]) {
            output.extend_from_slice(&value.to_le_bytes());
        }
    }
    for material in &mesh.materials {
        output.extend_from_slice(&(material.len() as u32).to_le_bytes());
        output.extend_from_slice(material.as_bytes());
    }
    output
}

const INVALID: &str = "invalid embedded mesh geometry";
pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (value, remaining) = self.0.split_at_checked(count).ok_or(INVALID)?;
        self.0 = remaining;
        Ok(value)
    }

    pub(super) fn f32(&mut self) -> Result<f32, String> {
        self.u32().map(f32::from_bits)
    }

    pub(super) fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    pub(super) fn vector<const N: usize>(&mut self) -> Result<[f64; N], String> {
        let mut result = [0.0; N];
        for value in &mut result {
            *value = f64::from_le_bytes(self.take(8)?.try_into().expect("eight bytes"));
        }
        Ok(result)
    }
}

fn decode(bytes: &[u8]) -> Result<Mesh, String> {
    let mut reader = Reader(bytes.strip_prefix(MAGIC).ok_or(INVALID)?);
    let uv_generated = match reader.take(1)?[0] {
        0 => false,
        1 => true,
        _ => return Err(INVALID.into()),
    };
    let vertices = reader.u32()? as usize;
    let triangles = reader.u32()? as usize;
    let materials = reader.u32()? as usize;
    if !(3..=DENSE_MAX_VERTICES).contains(&vertices)
        || !(1..=DENSE_MAX_TRIANGLES).contains(&triangles)
        || !(1..=MAX_MATERIALS).contains(&materials)
        || reader.0.len() < vertices * 64 + triangles * 16 + materials * 5
    {
        return Err(INVALID.into());
    }
    let mut mesh = Mesh {
        positions: Vec::with_capacity(vertices),
        normals: Vec::with_capacity(vertices),
        uvs: Vec::with_capacity(vertices),
        triangles: Vec::with_capacity(triangles),
        material_indices: Vec::with_capacity(triangles),
        materials: Vec::with_capacity(materials),
        uv_generated,
    };
    for _ in 0..vertices {
        let position = reader.vector()?;
        let uv = reader.vector()?;
        let normal = reader.vector()?;
        if !bounded(position, MAX_COORD)
            || !bounded(uv, MAX_UV)
            || !bounded(normal, MAX_COORD)
            || normalize(normal).is_none()
        {
            return Err(INVALID.into());
        }
        mesh.positions.push(position);
        mesh.uvs.push(uv);
        mesh.normals.push(normal);
    }
    let mut vertex_materials = vec![None; vertices];
    let mut material_used = vec![false; materials];
    for _ in 0..triangles {
        let indices = [reader.u32()?, reader.u32()?, reader.u32()?];
        let material = reader.u32()?;
        if material as usize >= materials || indices.iter().any(|&index| index as usize >= vertices)
        {
            return Err(INVALID.into());
        }
        let [a, b, c] = indices.map(|index| mesh.positions[index as usize]);
        if normalize(cross(sub(b, a), sub(c, a))).is_none() {
            return Err(INVALID.into());
        }
        for index in indices {
            if *vertex_materials[index as usize].get_or_insert(material) != material {
                return Err(INVALID.into());
            }
        }
        material_used[material as usize] = true;
        mesh.triangles.push(indices);
        mesh.material_indices.push(material);
    }
    let mut unique = HashSet::with_capacity(vertices);
    for (index, material) in vertex_materials.into_iter().enumerate() {
        let material = material.ok_or(INVALID)?;
        let key = vertex_key(mesh.positions[index], mesh.uvs[index], mesh.normals[index]);
        if !unique.insert((key, material)) {
            return Err(INVALID.into());
        }
    }
    for _ in 0..materials {
        let length = reader.u32()? as usize;
        let material = std::str::from_utf8(reader.take(length)?).map_err(|_| INVALID)?;
        if !material_name_valid(material) || mesh.materials.iter().any(|name| name == material) {
            return Err(INVALID.into());
        }
        mesh.materials.push(material.to_owned());
    }
    if !reader.0.is_empty() || material_used.contains(&false) {
        return Err(INVALID.into());
    }
    Ok(mesh)
}
