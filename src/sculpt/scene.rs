use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::geometry::{GeometryGraph, GeometryRecipe};
use super::rigging::quoted_list;
use super::{
    Bounds, Document, EvaluatedMesh, MAX_COORD, MeshAsset, Point, Sculpt, bounded, cross, dot,
    normalize, sub,
};

mod primitive;
pub use super::Mesh as EditableMesh;
pub use primitive::{Primitive, SceneUnit};

pub(super) const MAX_OBJECTS: usize = 128;
const LEGACY_ID: &str = "object";

/// A row-major 3×4 affine matrix acting on column vectors in Sculpt units.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SceneTransform(pub [[f64; 4]; 3]);

impl Default for SceneTransform {
    fn default() -> Self {
        Self([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
    }
}

impl SceneTransform {
    pub fn translation([x, y, z]: [f64; 3]) -> Self {
        Self([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
    }

    /// Whether the transform swaps left and right, which turns triangles over.
    pub(super) fn mirrors(self) -> bool {
        let [a, b, c] = [self.linear_row(0), self.linear_row(1), self.linear_row(2)];
        dot(a, cross(b, c)) < 0.0
    }

    /// Whether the transform moves a point of a mesh by more than rounding.
    pub(super) fn moves(self) -> bool {
        self.0
            .iter()
            .flatten()
            .zip(Self::default().0.iter().flatten())
            .any(|(value, still)| (value - still).abs() > 1e-4)
    }

    /// Whether a position, a rotation and a scale can say the same.
    pub(super) fn is_trs(self) -> bool {
        let [Some(x), Some(y), Some(z)] =
            [0, 1, 2].map(|axis| normalize(self.0.map(|row| row[axis])))
        else {
            return false;
        };
        [dot(x, y), dot(y, z), dot(z, x)]
            .into_iter()
            .all(|dot| dot.abs() <= 1e-10)
    }

    fn linear_row(self, row: usize) -> Point {
        let [x, y, z, _] = self.0[row];
        [x, y, z]
    }

    pub(super) fn inverse(self) -> Result<Self, String> {
        if self
            .0
            .iter()
            .flatten()
            .any(|n| !n.is_finite() || n.abs() > MAX_COORD)
        {
            return Err("Sculpt scene transform exceeds the coordinate limit".into());
        }
        let [a, b, c] = [self.linear_row(0), self.linear_row(1), self.linear_row(2)];
        let columns = [cross(b, c), cross(c, a), cross(a, b)];
        let det = dot(a, columns[0]);
        let size = [a, b, c]
            .map(|row| dot(row, row).sqrt())
            .into_iter()
            .product::<f64>();
        if size <= 1e-36 || det.abs() <= 1e-10 * size {
            return Err("Sculpt scene transform must be invertible".into());
        }
        let shifts = self.0.map(|row| row[3]);
        let inverse = Self(std::array::from_fn(|row| {
            let linear = columns.map(|column| column[row] / det);
            [linear[0], linear[1], linear[2], -dot(linear, shifts)]
        }));
        if inverse
            .0
            .iter()
            .flatten()
            .any(|n| !n.is_finite() || n.abs() > MAX_COORD)
        {
            return Err("Sculpt scene inverse exceeds the coordinate limit".into());
        }
        Ok(inverse)
    }

    pub(super) fn compose(self, local: Self) -> Self {
        Self(std::array::from_fn(|row| {
            let left = self.linear_row(row);
            let mut result = std::array::from_fn(|column| dot(left, local.0.map(|r| r[column])));
            result[3] += self.0[row][3];
            result
        }))
    }

    pub fn position(self, point: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|row| dot(self.linear_row(row), point) + self.0[row][3])
    }

    pub(super) fn normal_from_inverse(self, normal: Point) -> Point {
        let normal = std::array::from_fn(|column| dot(self.0.map(|row| row[column]), normal));
        let length = normal[0].hypot(normal[1]).hypot(normal[2]);
        normal.map(|component| component / length)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scene {
    active: String,
    #[serde(deserialize_with = "deserialize_objects")]
    objects: Vec<Object>,
}

fn deserialize_objects<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Object>, D::Error> {
    struct Objects;
    impl<'de> serde::de::Visitor<'de> for Objects {
        type Value = Vec<Object>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "at most {MAX_OBJECTS} Sculpt scene objects")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            let mut objects = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(MAX_OBJECTS));
            while let Some(object) = seq.next_element()? {
                if objects.len() == MAX_OBJECTS {
                    return Err(serde::de::Error::custom("too many Sculpt scene objects"));
                }
                objects.push(object);
            }
            Ok(objects)
        }
    }
    deserializer.deserialize_seq(Objects)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Object {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    collection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    /// The bone of the parent that carries the object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bone: Option<String>,
    local: SceneTransform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parked: Option<Sculpt>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneEdit {
    pub operations: Vec<SceneOperation>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SceneOperation {
    CreatePrimitive {
        id: String,
        name: String,
        primitive: Primitive,
        #[serde(default)]
        unit: SceneUnit,
        #[serde(default)]
        local: SceneTransform,
    },
    CreateGeometry {
        id: String,
        name: String,
        graph: GeometryGraph,
        #[serde(default)]
        local: SceneTransform,
    },
    Duplicate {
        source: String,
        id: String,
        name: String,
    },
    Select {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Collect {
        id: String,
        collection: Option<String>,
    },
    Transform {
        id: String,
        local: SceneTransform,
    },
    Reparent {
        id: String,
        parent: Option<String>,
        /// A bone of the parent, by id or by name. The object follows its pose.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bone: Option<String>,
        #[serde(default)]
        keep_world: bool,
    },
    Remove {
        id: String,
    },
}

#[derive(Debug, Serialize)]
pub struct SceneInspection<'a> {
    pub unit: &'static str,
    pub active: Option<&'a str>,
    pub objects: Vec<ObjectInspection<'a>>,
}

#[derive(Debug, Serialize)]
pub struct ObjectInspection<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub collection: Option<&'a str>,
    pub parent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bone: Option<&'a str>,
    pub local: SceneTransform,
    pub world: SceneTransform,
    pub asset: &'a str,
    pub vertices: usize,
    pub triangles: usize,
    pub has_textures: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rig_bones: Vec<super::rigging::RigBoneTrackInfo<'a>>,
    pub bounds: SceneBounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SceneBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl From<Bounds> for SceneBounds {
    fn from(bounds: Bounds) -> Self {
        Self {
            min: bounds.min,
            max: bounds.max,
        }
    }
}

/// Immutable mesh data in object space before its mesh-placement or scene transforms.
#[derive(Debug, Serialize)]
pub struct ObjectMesh<'a> {
    pub asset: &'a str,
    pub positions: &'a [[f64; 3]],
    pub normals: &'a [[f64; 3]],
    pub uvs: &'a [[f64; 2]],
    pub triangles: &'a [[u32; 3]],
    pub material_indices: &'a [u32],
    pub materials: &'a [String],
}

impl Scene {
    fn empty() -> Self {
        Self {
            objects: Vec::new(),
            active: String::new(),
        }
    }

    fn legacy() -> Self {
        Self {
            active: LEGACY_ID.into(),
            objects: vec![Object {
                id: LEGACY_ID.into(),
                name: "Mesh".into(),
                collection: None,
                parent: None,
                bone: None,
                local: SceneTransform::default(),
                parked: None,
            }],
        }
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        self.objects
            .iter()
            .position(|object| object.id == id)
            .ok_or_else(|| format!("unknown Sculpt object {id:?}"))
    }

    pub(crate) fn parked(&self) -> impl Iterator<Item = &Sculpt> {
        self.objects
            .iter()
            .filter_map(|object| object.parked.as_ref())
    }

    pub(crate) fn parked_mut(&mut self) -> impl Iterator<Item = &mut Sculpt> {
        self.objects
            .iter_mut()
            .filter_map(|object| object.parked.as_mut())
    }

    /// The posed bone under each object that hangs from one, in the space of
    /// its parent. The key is the id of the object.
    fn bone_frames(
        &self,
        active: Option<&Sculpt>,
        assets: &super::MeshPool,
    ) -> Result<BTreeMap<String, SceneTransform>, String> {
        let mut frames = BTreeMap::new();
        let mut posed = BTreeMap::new();
        for object in &self.objects {
            let Some(bone) = &object.bone else { continue };
            let failed = |error: &str| format!("Sculpt object {:?}: {error}", object.id);
            let parent = object
                .parent
                .as_deref()
                .ok_or_else(|| failed("a bone needs a parent object"))?;
            if !posed.contains_key(parent) {
                let state = self.objects[self.index(parent)?].parked.as_ref().or(active);
                let state = state.ok_or("document has no Sculpt mesh")?;
                let rig = state.rig.as_ref().ok_or_else(|| {
                    failed(&format!(
                        "its parent {parent:?} has no skeleton, but the object hangs from the bone {bone:?}"
                    ))
                })?;
                let center = assets.get(&state.asset)?.summary.bounds.center();
                posed.insert(parent, (placement(state, center), rig.posed_bones(assets)?));
            }
            let (placed, bones) = &posed[parent];
            let frame = bones
                .get(bone)
                .ok_or_else(|| failed(&format!("its parent {parent:?} has no bone {bone:?}")))?;
            frames.insert(object.id.clone(), placed.compose(*frame));
        }
        Ok(frames)
    }

    fn worlds(
        &self,
        frames: &BTreeMap<String, SceneTransform>,
    ) -> Result<BTreeMap<&str, SceneTransform>, String> {
        let mut worlds = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        for object in &self.objects {
            self.world_for(&object.id, frames, &mut worlds, &mut visiting)?;
        }
        Ok(worlds)
    }

    fn world_for<'a>(
        &'a self,
        id: &'a str,
        frames: &BTreeMap<String, SceneTransform>,
        worlds: &mut BTreeMap<&'a str, SceneTransform>,
        visiting: &mut BTreeSet<&'a str>,
    ) -> Result<SceneTransform, String> {
        if let Some(&world) = worlds.get(id) {
            return Ok(world);
        }
        if !visiting.insert(id) {
            return Err(format!("Sculpt scene parent cycle at {id:?}"));
        }
        let object = &self.objects[self.index(id)?];
        object.local.inverse()?;
        let world = match object.parent.as_deref() {
            Some(parent) => {
                let mut above = self.world_for(parent, frames, worlds, visiting)?;
                if let Some(frame) = frames.get(id) {
                    above = above.compose(*frame);
                }
                above.compose(object.local)
            }
            None => object.local,
        };
        world.inverse()?;
        visiting.remove(id);
        worlds.insert(id, world);
        Ok(world)
    }

    pub(crate) fn validate(&self, active: Option<&Sculpt>) -> Result<(), String> {
        if self.objects.is_empty() || self.objects.len() > MAX_OBJECTS || active.is_none() {
            return Err("invalid Sculpt scene object count or active mesh".into());
        }
        let active_index = self.index(&self.active)?;
        let mut ids = BTreeSet::new();
        for (index, object) in self.objects.iter().enumerate() {
            if !ids.insert(&object.id)
                || object.id.len() > 64
                || !crate::valid_layer_id(&object.id)
                || object.parked.is_none() != (index == active_index)
            {
                return Err(format!(
                    "invalid Sculpt object id or mesh for {:?}",
                    object.id
                ));
            }
            check_label(&object.name)?;
            if let Some(collection) = &object.collection {
                check_label(collection)?;
            }
        }
        self.worlds(&BTreeMap::new())?;
        Ok(())
    }

    fn switch(&mut self, id: String, active: &mut Option<Sculpt>) -> Result<(), String> {
        let next = self.index(&id)?;
        if id == self.active {
            return Ok(());
        }
        let old = self.index(&self.active)?;
        self.objects[old].parked = active.take();
        *active = self.objects[next].parked.take();
        self.active = id;
        Ok(())
    }

    fn remove(&mut self, id: &str, active: &mut Option<Sculpt>) -> Result<(), String> {
        let index = self.index(id)?;
        if self
            .objects
            .iter()
            .any(|object| object.parent.as_deref() == Some(id))
        {
            return Err("reparent child objects before removing their Sculpt parent".into());
        }
        if self.active == id {
            if self.objects.len() == 1 {
                *active = None;
            } else {
                let next = if index == 0 { 1 } else { 0 };
                self.switch(self.objects[next].id.clone(), active)?;
            }
        }
        self.objects.remove(index);
        Ok(())
    }

    fn apply(
        &mut self,
        op: SceneOperation,
        active: &mut Option<Sculpt>,
        mesh_assets: &mut super::MeshPool,
    ) -> Result<(), String> {
        match op {
            SceneOperation::CreatePrimitive {
                id,
                name,
                primitive,
                unit,
                local,
            } => {
                let (digest, asset) = MeshAsset::new_checked(primitive.mesh(unit)?)?;
                let sculpt = Sculpt::from_asset(digest.clone(), &asset);
                self.push_mesh(id, name, local, sculpt, active);
                mesh_assets.0.insert(digest, asset);
            }
            SceneOperation::CreateGeometry {
                id,
                name,
                graph,
                local,
            } => {
                let (digest, asset) = MeshAsset::new_checked(graph.mesh()?)?;
                let mut sculpt = Sculpt::from_asset(digest.clone(), &asset);
                sculpt.geometry = Some(GeometryRecipe::new(graph, digest.clone()));
                self.push_mesh(id, name, local, sculpt, active);
                mesh_assets.0.insert(digest, asset);
            }
            SceneOperation::Duplicate { source, id, name } => {
                let original = &self.objects[self.index(&source)?];
                let mut object = original.clone();
                object.id = id;
                object.name = name;
                object.parked = original.parked.as_ref().or(active.as_ref()).cloned();
                self.objects.push(object);
            }
            SceneOperation::Select { id } => self.switch(id, active)?,
            SceneOperation::Rename { id, name } => {
                let index = self.index(&id)?;
                self.objects[index].name = name;
            }
            SceneOperation::Collect { id, collection } => {
                let index = self.index(&id)?;
                self.objects[index].collection = collection;
            }
            SceneOperation::Transform { id, local } => {
                let index = self.index(&id)?;
                self.objects[index].local = local;
            }
            SceneOperation::Reparent {
                id,
                parent,
                bone,
                keep_world,
            } => {
                let index = self.index(&id)?;
                let holder = parent.as_deref().map(|id| self.index(id)).transpose()?;
                let bone = match (bone, holder) {
                    (None, _) => None,
                    (Some(_), None) => {
                        return Err("Name the parent object that has the bone".into());
                    }
                    (Some(bone), Some(holder)) => {
                        let state = self.objects[holder].parked.as_ref().or(active.as_ref());
                        let rig = state.and_then(|state| state.rig.as_ref()).ok_or_else(|| {
                            format!(
                                "Sculpt object {:?} has no skeleton",
                                self.objects[holder].id
                            )
                        })?;
                        Some(rig.bone_id(&bone)?.to_owned())
                    }
                };
                let world = if keep_world {
                    let frames = self.bone_frames(active.as_ref(), mesh_assets)?;
                    Some(self.worlds(&frames)?[id.as_str()])
                } else {
                    None
                };
                self.objects[index].parent = parent;
                self.objects[index].bone = bone;
                if let Some(world) = world {
                    self.objects[index].local = SceneTransform::default();
                    let frames = self.bone_frames(active.as_ref(), mesh_assets)?;
                    let above = self.worlds(&frames)?[id.as_str()];
                    self.objects[index].local = above.inverse()?.compose(world);
                }
            }
            SceneOperation::Remove { id } => self.remove(&id, active)?,
        }
        if !self.objects.is_empty() {
            self.validate(active.as_ref())?;
        }
        Ok(())
    }

    fn push_mesh(
        &mut self,
        id: String,
        name: String,
        local: SceneTransform,
        sculpt: Sculpt,
        active: &mut Option<Sculpt>,
    ) {
        let parked = if self.objects.is_empty() {
            self.active.clone_from(&id);
            *active = Some(sculpt);
            None
        } else {
            Some(sculpt)
        };
        self.objects.push(Object {
            id,
            name,
            collection: None,
            parent: None,
            bone: None,
            local,
            parked,
        });
    }
}

/// The matrix from the mesh of an object to the object, without its scene transform.
pub(super) fn placement(sculpt: &Sculpt, center: Point) -> SceneTransform {
    if sculpt.transform == super::MeshTransform::default() {
        return SceneTransform::default();
    }
    let evaluation = sculpt.transform.evaluation(center);
    let translation = evaluation.position([0.0; 3]);
    let basis: [Point; 3] = std::array::from_fn(|axis| {
        let mut vector = [0.0; 3];
        vector[axis] = sculpt.transform.scale;
        evaluation.normal(vector)
    });
    SceneTransform(std::array::from_fn(|row| {
        [
            basis[0][row],
            basis[1][row],
            basis[2][row],
            translation[row],
        ]
    }))
}

fn check_label(label: &str) -> Result<(), String> {
    if label.trim().is_empty() || label.len() > 128 || label.chars().any(char::is_control) {
        return Err(
            "Sculpt object and collection labels must contain 1–128 non-control bytes".into(),
        );
    }
    Ok(())
}

struct ObjectGeometry<'a> {
    sculpt: &'a Sculpt,
    asset: &'a MeshAsset,
    world: SceneTransform,
}

impl<'a> ObjectGeometry<'a> {
    fn world_positions(&self) -> impl Iterator<Item = Point> + '_ {
        let evaluation = self
            .sculpt
            .transform
            .evaluation(self.asset.summary.bounds.center());
        self.asset
            .mesh
            .positions
            .iter()
            .map(move |&p| self.world.position(evaluation.position(p)))
    }

    fn surface(&self) -> Result<(Vec<Point>, Bounds), String> {
        let positions: Vec<_> = self.world_positions().collect();
        if positions.iter().any(|point| !bounded(*point, MAX_COORD)) {
            return Err("transformed Sculpt object exceeds the coordinate limit".into());
        }
        let mesh = &self.asset.mesh;
        for triangle in &mesh.triangles {
            let [a, b, c] = triangle.map(|index| positions[index as usize]);
            if normalize(cross(sub(b, a), sub(c, a))).is_none() {
                return Err("Sculpt scene transform collapses a triangle at mesh precision".into());
            }
        }
        let bounds = Bounds::of(positions.iter().copied())?;
        Ok((positions, bounds))
    }

    fn evaluate(&self) -> Result<EvaluatedMesh<'a>, String> {
        let mesh = &self.asset.mesh;
        let (positions, bounds) = self.surface()?;
        let inverse = self.world.inverse()?;
        let evaluation = self
            .sculpt
            .transform
            .evaluation(self.asset.summary.bounds.center());
        let normals = mesh
            .normals
            .iter()
            .map(|&normal| inverse.normal_from_inverse(evaluation.normal(normal)))
            .collect();
        Ok(EvaluatedMesh {
            positions,
            normals,
            uvs: &mesh.uvs,
            triangles: &mesh.triangles,
            material_indices: &mesh.material_indices,
            material_colors: &self.sculpt.material_colors,
            mirrored: self.world.mirrors(),
            surfaces: &self.sculpt.surfaces,
            materials: &mesh.materials,
            bounds,
        })
    }

    fn inspect(
        &self,
        id: &'a str,
        name: &'a str,
        object: Option<&'a Object>,
        asset: &'a str,
    ) -> Result<ObjectInspection<'a>, String> {
        Ok(ObjectInspection {
            id,
            name,
            collection: object.and_then(|o| o.collection.as_deref()),
            parent: object.and_then(|o| o.parent.as_deref()),
            bone: object.and_then(|o| o.bone.as_deref()),
            local: object.map_or_else(SceneTransform::default, |o| o.local),
            world: self.world,
            asset,
            vertices: self.asset.summary.vertices,
            triangles: self.asset.summary.triangles,
            has_textures: !self.sculpt.textures.is_empty(),
            rig_bones: self
                .sculpt
                .rig
                .as_ref()
                .map_or_else(Vec::new, |rig| rig.track_bones()),
            bounds: if self.world == SceneTransform::default() {
                self.sculpt.summary.bounds
            } else {
                self.surface()?.1
            }
            .into(),
        })
    }
}

pub(super) struct ImportedSceneMesh {
    pub(super) id: String,
    pub(super) name: String,
    /// The name of the model that the object is a part of.
    pub(super) collection: Option<String>,
    pub(super) parent: Option<String>,
    pub(super) bone: Option<String>,
    pub(super) local: SceneTransform,
    pub(super) sculpt: Sculpt,
}

impl Document {
    pub(super) fn install_imported_sculpt_scene(
        &mut self,
        objects: Vec<ImportedSceneMesh>,
    ) -> Result<(), String> {
        let mut scene = Scene::empty();
        for object in objects {
            scene.push_mesh(
                object.id,
                object.name,
                object.local,
                object.sculpt,
                &mut self.sculpt,
            );
            let added = scene.objects.last_mut().expect("just pushed");
            added.collection = object.collection;
            added.parent = object.parent;
            added.bone = object.bone;
        }
        self.sculpt_scene = Some(Arc::new(scene));
        self.validate_sculpt_scene()
    }

    /// Adds the objects of another scene under new ids where an id is taken.
    pub(super) fn append_sculpt_scene(&mut self, mut other: Self) -> Result<(), String> {
        let added = other
            .sculpt_scene
            .take()
            .ok_or("the added model has no Sculpt scene")?;
        let mut scene = match &self.sculpt_scene {
            Some(scene) => (**scene).clone(),
            None if self.sculpt.is_some() => Scene::legacy(),
            None => Scene::empty(),
        };
        let mut used: BTreeSet<_> = scene.objects.iter().map(|item| item.id.clone()).collect();
        let ids: BTreeMap<_, _> = added
            .objects
            .iter()
            .map(|item| (item.id.clone(), super::glb::object_id(&item.id, &mut used)))
            .collect();
        let mut models: BTreeSet<_> = scene
            .objects
            .iter()
            .filter_map(|item| item.collection.clone())
            .collect();
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        for mut object in Arc::unwrap_or_clone(added).objects {
            // A second model with the same name stays a model of its own.
            object.collection = object.collection.map(|name| {
                let unique = names.entry(name).or_insert_with_key(|name| {
                    let mut unique = name.clone();
                    let mut number = 2;
                    while !models.insert(unique.clone()) {
                        unique = format!("{}-{number}", super::glb::clip(name, 120));
                        number += 1;
                    }
                    unique
                });
                unique.clone()
            });
            let sculpt = object
                .parked
                .take()
                .or_else(|| other.sculpt.take())
                .ok_or("the added model has no active mesh")?;
            object.id = ids[&object.id].clone();
            object.parent = object.parent.map(|parent| ids[&parent].clone());
            if scene.objects.is_empty() {
                scene.active.clone_from(&object.id);
                self.sculpt = Some(sculpt);
            } else {
                object.parked = Some(sculpt);
            }
            scene.objects.push(object);
        }
        self.assets.merge(&other.assets);
        self.mesh_assets.merge(&other.mesh_assets);
        self.sculpt_scene = Some(Arc::new(scene));
        self.validate_sculpt_scene()?;
        self.refresh_texture_assets()
    }

    /// The objects that move together when somebody moves `name`: all parts of
    /// a model or collection, without those that hang from another part, or
    /// the one object with that id.
    pub fn sculpt_model_parts(&self, name: &str) -> Result<Vec<String>, String> {
        let scene = self.inspect_sculpt_scene()?;
        let inside: BTreeSet<_> = scene
            .objects
            .iter()
            .filter(|object| object.collection == Some(name))
            .map(|object| object.id)
            .collect();
        let hangs_inside = |parent: Option<&str>| parent.is_some_and(|id| inside.contains(id));
        let parts: Vec<_> = scene
            .objects
            .iter()
            .filter(|object| inside.contains(object.id) && !hangs_inside(object.parent))
            .map(|object| object.id.to_owned())
            .collect();
        if !parts.is_empty() {
            return Ok(parts);
        }
        if scene.objects.iter().any(|object| object.id == name) {
            return Ok(vec![name.to_owned()]);
        }
        let models: BTreeSet<_> = scene
            .objects
            .iter()
            .filter_map(|object| object.collection)
            .collect();
        let mut message = format!(
            "The scene has no object {name:?}. It has {}",
            quoted_list(scene.objects.iter().map(|object| object.id))
        );
        if !models.is_empty() {
            message += &format!(", and the models {}", quoted_list(models.into_iter()));
        }
        Err(message)
    }

    pub(super) fn sculpt_scene_bounds(&self) -> Result<SceneBounds, String> {
        let scene = self.inspect_sculpt_scene()?;
        Bounds::of(
            scene
                .objects
                .iter()
                .flat_map(|object| [object.bounds.min, object.bounds.max]),
        )
        .map(SceneBounds::from)
    }

    pub(crate) fn sculpt_states(&self) -> impl Iterator<Item = &Sculpt> {
        self.sculpt
            .iter()
            .chain(self.sculpt_scene.iter().flat_map(|scene| scene.parked()))
    }

    pub(crate) fn validate_sculpt_scene(&self) -> Result<(), String> {
        if let Some(scene) = &self.sculpt_scene {
            scene.validate(self.sculpt.as_ref())?;
            let mut vertices = 0;
            let mut triangles = 0;
            let mut textures = Vec::new();
            let mut map_pixels = 0;
            let mut maps = 0;
            for sculpt in self.sculpt_states() {
                vertices += sculpt.summary.vertices;
                triangles += sculpt.summary.triangles;
                textures.extend(&sculpt.textures);
                map_pixels += sculpt.mesh_map_pixels();
                maps += sculpt.mesh_maps.len();
            }
            let [vertex_limit, triangle_limit] = [
                super::density::DENSE_MAX_VERTICES,
                super::density::DENSE_MAX_TRIANGLES,
            ];
            if vertices > vertex_limit || triangles > triangle_limit {
                return Err(format!(
                    "The Sculpt scene has {vertices} vertices and {triangles} triangles. It can hold {vertex_limit} and {triangle_limit}."
                ));
            }
            let texture_count = textures.len();
            let texture_pixels = map_pixels + super::texture::texture_pixels(textures);
            if texture_count > super::SCULPT_TEXTURE_MAX_COUNT
                || texture_pixels > super::SCULPT_TEXTURE_MAX_PIXELS
                || maps > super::SCULPT_MESH_MAP_MAX_COUNT
            {
                return Err("Sculpt scene exceeds the texture or mesh map budget".into());
            }
            self.inspect_sculpt_scene()?;
        }
        Ok(())
    }

    pub fn inspect_sculpt_scene(&self) -> Result<SceneInspection<'_>, String> {
        let Some(active) = &self.sculpt else {
            return Ok(SceneInspection {
                unit: "m",
                active: None,
                objects: Vec::new(),
            });
        };
        if let Some(scene) = &self.sculpt_scene {
            let worlds = scene.worlds(&self.sculpt_bone_frames()?)?;
            let mut objects = Vec::with_capacity(scene.objects.len());
            for object in &scene.objects {
                let sculpt = object.parked.as_ref().unwrap_or(active);
                let geometry = self.object_geometry(sculpt, worlds[object.id.as_str()])?;
                objects.push(geometry.inspect(
                    &object.id,
                    &object.name,
                    Some(object),
                    &sculpt.asset,
                )?);
            }
            Ok(SceneInspection {
                unit: "m",
                active: Some(&scene.active),
                objects,
            })
        } else {
            let geometry = self.object_geometry(active, SceneTransform::default())?;
            let object = geometry.inspect(LEGACY_ID, "Mesh", None, &active.asset)?;
            Ok(SceneInspection {
                unit: "m",
                active: Some(LEGACY_ID),
                objects: vec![object],
            })
        }
    }

    pub(super) fn evaluated_sculpt_scene(
        &self,
    ) -> Result<Vec<(&Sculpt, EvaluatedMesh<'_>)>, String> {
        let active = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let Some(scene) = &self.sculpt_scene else {
            return Ok(vec![(active, self.evaluated_mesh()?)]);
        };
        let worlds = scene.worlds(&self.sculpt_bone_frames()?)?;
        scene
            .objects
            .iter()
            .filter_map(|object| {
                let sculpt = object.parked.as_ref().unwrap_or(active);
                (!sculpt.hidden_in_evaluation).then_some((object, sculpt))
            })
            .map(|(object, sculpt)| {
                let geometry = self.object_geometry(sculpt, worlds[object.id.as_str()])?;
                Ok((sculpt, geometry.evaluate()?))
            })
            .collect()
    }

    pub(super) fn evaluate_sculpt_object<'a>(
        &'a self,
        sculpt: &'a Sculpt,
        transform: SceneTransform,
    ) -> Result<EvaluatedMesh<'a>, String> {
        self.object_geometry(sculpt, transform)?.evaluate()
    }

    pub(super) fn validate_sculpt_object_surface(
        &self,
        state: &Sculpt,
        world: SceneTransform,
    ) -> Result<(), String> {
        self.object_geometry(state, world)?.surface()?;
        Ok(())
    }

    fn object_geometry<'a>(
        &'a self,
        sculpt: &'a Sculpt,
        world: SceneTransform,
    ) -> Result<ObjectGeometry<'a>, String> {
        Ok(ObjectGeometry {
            sculpt,
            asset: self.mesh_assets.get(&sculpt.asset)?,
            world,
        })
    }

    pub fn active_sculpt_object(&self) -> Option<&str> {
        self.sculpt.as_ref()?;
        Some(
            self.sculpt_scene
                .as_ref()
                .map_or(LEGACY_ID, |scene| &scene.active),
        )
    }

    pub(super) fn sculpt_object_state(&self, id: &str) -> Result<&Sculpt, String> {
        let active = self.sculpt.as_ref().ok_or("document has no Sculpt mesh")?;
        let sculpt = if let Some(scene) = &self.sculpt_scene {
            scene.objects[scene.index(id)?]
                .parked
                .as_ref()
                .unwrap_or(active)
        } else if id == LEGACY_ID {
            active
        } else {
            return Err(format!("unknown Sculpt object {id:?}"));
        };
        Ok(sculpt)
    }

    pub(super) fn sculpt_modifier_state_mut(&mut self, id: &str) -> Result<&mut Sculpt, String> {
        if self.active_sculpt_object() == Some(id) {
            return self
                .sculpt
                .as_mut()
                .ok_or_else(|| "document has no Sculpt mesh".into());
        }
        let scene = Arc::make_mut(
            self.sculpt_scene
                .as_mut()
                .ok_or("document has no Sculpt scene")?,
        );
        let index = scene.index(id)?;
        scene.objects[index]
            .parked
            .as_mut()
            .ok_or_else(|| "document has no Sculpt mesh".into())
    }

    pub(super) fn sculpt_object_space(&self, id: &str) -> Result<SceneTransform, String> {
        let sculpt = self.sculpt_object_state(id)?;
        let center = self.mesh_assets.get(&sculpt.asset)?.summary.bounds.center();
        let world = match &self.sculpt_scene {
            Some(scene) => scene.worlds(&self.sculpt_bone_frames()?)?[id],
            None => SceneTransform::default(),
        };
        Ok(world.compose(placement(sculpt, center)))
    }

    fn sculpt_bone_frames(&self) -> Result<BTreeMap<String, SceneTransform>, String> {
        match &self.sculpt_scene {
            Some(scene) => scene.bone_frames(self.sculpt.as_ref(), &self.mesh_assets),
            None => Ok(BTreeMap::new()),
        }
    }

    /// Checks that each object on a bone still has it.
    pub(super) fn validate_sculpt_attachments(&self) -> Result<(), String> {
        self.sculpt_bone_frames().map(drop)
    }

    /// Turns the current bone positions into plain transforms of the objects on them.
    pub(super) fn fix_sculpt_attachments(&mut self) -> Result<(), String> {
        let frames = self.sculpt_bone_frames()?;
        if frames.is_empty() {
            return Ok(());
        }
        let scene = Arc::make_mut(self.sculpt_scene.as_mut().expect("scene with attachments"));
        for (id, frame) in frames {
            let index = scene.index(&id)?;
            let object = &mut scene.objects[index];
            object.local = frame.compose(object.local);
            object.bone = None;
        }
        Ok(())
    }

    pub fn sculpt_object_mesh(&self, id: &str) -> Result<ObjectMesh<'_>, String> {
        let sculpt = self.sculpt_object_state(id)?;
        let mesh = &self.mesh_assets.get(&sculpt.asset)?.mesh;
        Ok(ObjectMesh {
            asset: &sculpt.asset,
            positions: &mesh.positions,
            normals: &mesh.normals,
            uvs: &mesh.uvs,
            triangles: &mesh.triangles,
            material_indices: &mesh.material_indices,
            materials: &mesh.materials,
        })
    }

    pub(super) fn sculpt_object_state_mut(&mut self, id: &str) -> Result<&mut Sculpt, String> {
        if self.active_sculpt_object() == Some(id) {
            return self
                .sculpt
                .as_mut()
                .ok_or_else(|| "Document has no Sculpt mesh".into());
        }
        let scene = Arc::make_mut(
            self.sculpt_scene
                .as_mut()
                .ok_or("Document has no Sculpt scene")?,
        );
        let index = scene.index(id)?;
        scene.objects[index]
            .parked
            .as_mut()
            .ok_or_else(|| format!("Sculpt object {id:?} has no saved mesh"))
    }

    /// Replace one object's immutable base mesh if its digest still matches the edit.
    pub fn replace_sculpt_object_mesh(
        &mut self,
        id: &str,
        expected_asset: &str,
        mesh: super::Mesh,
    ) -> Result<String, String> {
        let mut updated = self.sculpt_object_state(id)?.clone();
        if updated.asset != expected_asset {
            return Err(format!(
                "Sculpt object {id:?} mesh changed; inspect it again"
            ));
        }
        let (digest, asset) = MeshAsset::new_checked(mesh)?;
        if digest == expected_asset {
            return Ok(digest);
        }
        if updated.has_texture_decals() {
            return Err(
                "remove or flatten editable decals before replacing the mesh or its UVs".into(),
            );
        }
        if updated.rig.as_ref().is_some_and(|rig| rig.bound()) {
            return Err("Unbind the skin before replacing its base mesh".into());
        }
        if updated.organic_enabled() {
            return Err(
                "Bake or clear the saved brush strokes before replacing their base mesh".into(),
            );
        }
        let before = self.mesh_assets.get(&updated.asset)?;
        let center = asset.summary.bounds.center();
        let old_origin = updated
            .transform
            .evaluation(before.summary.bounds.center())
            .position([0.0; 3]);
        let new_origin = updated.transform.evaluation(center).position([0.0; 3]);
        updated.transform.x += old_origin[0] - new_origin[0];
        updated.transform.y += old_origin[1] - new_origin[1];
        updated.transform.z += old_origin[2] - new_origin[2];
        updated.transform.validate()?;
        let mut summary = (*asset.summary).clone();
        if updated.transform != super::MeshTransform::default() {
            summary.bounds = asset
                .mesh
                .evaluated_bounds(&updated.transform.evaluation(center))?;
        }
        updated.textures.retain(|texture| {
            summary
                .materials
                .iter()
                .position(|name| name == &texture.material)
                .is_some_and(|index| asset.material_tiles[index].contains(&texture.tile))
        });
        if !updated.material_colors.is_empty() {
            updated.material_colors = summary
                .materials
                .iter()
                .map(|name| {
                    updated
                        .summary
                        .materials
                        .iter()
                        .position(|old| old == name)
                        .and_then(|index| updated.material_colors[index])
                })
                .collect();
        }
        updated.summary = summary;
        updated.material_tiles = Some(Arc::clone(&asset.material_tiles));
        updated
            .surfaces
            .retain(|name, _| updated.summary.materials.contains(name));
        updated.mesh_maps.clear();
        updated.asset.clone_from(&digest);
        let mut candidate = self.clone();
        candidate.mesh_assets.0.insert(digest.clone(), asset);
        if candidate.active_sculpt_object() == Some(id) {
            candidate.sculpt = Some(updated);
        } else {
            let scene = Arc::make_mut(
                candidate
                    .sculpt_scene
                    .as_mut()
                    .ok_or("document has no Sculpt scene")?,
            );
            let index = scene.index(id)?;
            scene.objects[index].parked = Some(updated);
        }
        candidate.validate_sculpt_scene()?;
        candidate.mesh_assets = candidate
            .mesh_assets
            .referenced_by(candidate.sculpt_states())?;
        candidate.refresh_texture_assets()?;
        *self = candidate;
        Ok(digest)
    }

    pub(crate) fn add_sculpt_dense_object(
        &mut self,
        prepared: super::density::PreparedDenseMesh,
    ) -> Result<(), String> {
        let id = prepared.object_id;
        let name = prepared.name;
        let mut scene = match &self.sculpt_scene {
            Some(scene) => (**scene).clone(),
            None if self.sculpt.is_some() => Scene::legacy(),
            None => Scene::empty(),
        };
        if scene.objects.iter().any(|object| object.id == id) {
            return Err(format!("Sculpt already has an object named {id:?}"));
        }
        let super::ObjPlacement { asset, digest } = prepared.placement;
        let sculpt = Sculpt::from_asset(digest.clone(), &asset);
        let first = scene.objects.is_empty();
        if !first {
            let index = scene.index(&scene.active)?;
            scene.objects[index].parked = self.sculpt.take();
        }
        scene.active = id.clone();
        scene.objects.push(Object {
            id,
            name,
            collection: None,
            parent: None,
            bone: None,
            local: SceneTransform::default(),
            parked: None,
        });
        self.sculpt = Some(sculpt);
        self.sculpt_scene = Some(Arc::new(scene));
        self.mesh_assets.0.insert(digest, asset);
        self.validate_sculpt_scene()
    }

    pub(super) fn sculpt_physics_target(
        &self,
        id: &str,
    ) -> Result<super::physics::Target<'_>, String> {
        let state = self.sculpt_object_state(id)?;
        let (world, ancestors) = if let Some(scene) = &self.sculpt_scene {
            let worlds = scene.worlds(&self.sculpt_bone_frames()?)?;
            let object = &scene.objects[scene.index(id)?];
            let mut parent = object.parent.as_deref();
            let mut ancestors = vec![object.id.as_str()];
            while let Some(next) = parent {
                let object = &scene.objects[scene.index(next)?];
                ancestors.push(object.id.as_str());
                parent = object.parent.as_deref();
            }
            (worlds[id], ancestors)
        } else {
            (SceneTransform::default(), vec![LEGACY_ID])
        };
        let asset = self.mesh_assets.get(&state.asset)?;
        let local = state.transform.evaluation(asset.summary.bounds.center());
        let basis =
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| local.normal(axis));
        let origin = local.position([0.0; 3]);
        let placed = SceneTransform(std::array::from_fn(|row| {
            [
                basis[0][row] * state.transform.scale,
                basis[1][row] * state.transform.scale,
                basis[2][row] * state.transform.scale,
                origin[row],
            ]
        }));
        Ok(super::physics::Target {
            asset: &state.asset,
            world,
            mesh_to_world: world.compose(placed),
            ancestors,
            modifiers: &state.modifiers,
        })
    }

    pub(super) fn apply_sculpt_physics_translation(
        &mut self,
        id: &str,
        delta: Point,
    ) -> Result<(), String> {
        if delta == [0.0; 3] {
            return Ok(());
        }
        let (local, parent_inverse) = if let Some(scene) = &self.sculpt_scene {
            let object = &scene.objects[scene.index(id)?];
            let frames = self.sculpt_bone_frames()?;
            let world = scene.worlds(&frames)?;
            let inverse = object
                .parent
                .as_deref()
                .map(|parent| match frames.get(id) {
                    Some(frame) => world[parent].compose(*frame).inverse(),
                    None => world[parent].inverse(),
                })
                .transpose()?
                .unwrap_or_default();
            (object.local, inverse)
        } else {
            (SceneTransform::default(), SceneTransform::default())
        };
        let offset =
            std::array::from_fn::<_, 3, _>(|axis| dot(parent_inverse.linear_row(axis), delta));
        let mut transform = local;
        for (row, movement) in transform.0.iter_mut().zip(offset) {
            row[3] += movement;
        }
        self.apply_sculpt_sampled_transforms(&[(id, transform)])
    }

    pub(super) fn apply_sculpt_cloth_positions(
        &mut self,
        id: &str,
        deltas: &[[f32; 3]],
    ) -> Result<(), String> {
        if deltas.iter().flatten().all(|&value| value == 0.0) {
            return Ok(());
        }
        let state = self.sculpt_object_state(id)?;
        let asset = self.mesh_assets.get(&state.asset)?;
        let source = &asset.mesh;
        if source.positions.len() != deltas.len() {
            return Err("Sculpt cloth bake vertex count changed".into());
        }
        let positions = source
            .positions
            .iter()
            .zip(deltas)
            .map(|(base, delta)| std::array::from_fn(|axis| base[axis] + f64::from(delta[axis])))
            .collect::<Vec<Point>>();
        let normals = super::physics::cloth_normals(
            &source.positions,
            &positions,
            &source.normals,
            &source.triangles,
        );
        let mesh = super::Mesh {
            positions,
            normals,
            uvs: source.uvs.clone(),
            triangles: source.triangles.clone(),
            material_indices: source.material_indices.clone(),
            materials: source.materials.clone(),
            uv_generated: source.uv_generated,
        };
        let digest = state.asset.clone();
        self.replace_sculpt_object_mesh(id, &digest, mesh)?;
        Ok(())
    }

    pub(super) fn apply_sculpt_sampled_transforms(
        &mut self,
        transforms: &[(&str, SceneTransform)],
    ) -> Result<(), String> {
        if transforms.is_empty() {
            return Ok(());
        }
        if self.sculpt_scene.is_none() && self.sculpt.is_some() {
            self.sculpt_scene = Some(Arc::new(Scene::legacy()));
        }
        let scene = Arc::make_mut(
            self.sculpt_scene
                .as_mut()
                .ok_or("document has no Sculpt mesh")?,
        );
        for (id, local) in transforms {
            let index = scene.index(id)?;
            scene.objects[index].local = *local;
        }
        Ok(())
    }

    pub(crate) fn edit_sculpt_scene(&mut self, edit: SceneEdit) -> Result<(), String> {
        if edit.operations.is_empty() || edit.operations.len() > MAX_OBJECTS {
            return Err("Sculpt scene batch must contain between 1 and 128 operations".into());
        }
        let mut scene = match &self.sculpt_scene {
            Some(scene) => (**scene).clone(),
            None if self.sculpt.is_some() => Scene::legacy(),
            None => Scene::empty(),
        };
        let mut candidate = self.clone();
        for operation in edit.operations {
            scene.apply(operation, &mut candidate.sculpt, &mut candidate.mesh_assets)?;
        }
        candidate.sculpt_scene = (!scene.objects.is_empty()).then(|| Arc::new(scene));
        candidate.validate_sculpt_scene()?;
        *self = candidate;
        Ok(())
    }
}
