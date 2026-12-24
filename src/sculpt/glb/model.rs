//! Opens a glTF scene as editable Sculpt objects, with a report of what it holds.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::Serialize;

use super::{
    character::{Character, characters, clean_name, clips, skin_data},
    import::{MeshBuilder, ModelFile, clip},
    read::{self, Root, Skipped, SkippedFeature},
    scene::read_local_transform,
};
use crate::raster::Assets;
use crate::sculpt::{
    Document, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_PIXELS,
    density::{DENSE_MAX_TRIANGLES, DENSE_MAX_VERTICES},
    rigging::Rig,
    scene::{ImportedSceneMesh, MAX_OBJECTS, SceneBounds, SceneTransform},
    texture::texture_pixels,
};

/// Objects that a report lists one by one.
const LISTED_OBJECTS: usize = 24;

#[derive(Clone, Debug, Serialize)]
pub struct ModelObject {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The bone of the parent that carries the object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bone: Option<String>,
    /// The size of the skeleton, for an object that can be posed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bones: Option<usize>,
    pub triangles: usize,
    pub materials: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelClip {
    pub name: String,
    pub seconds: f64,
    pub channels: usize,
    /// The objects that can show the clip with `pose`.
    pub objects: Vec<String>,
}

/// What a model file became in Sculpt.
#[derive(Clone, Debug, Serialize)]
pub struct ModelReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    /// The name for all objects together, if there are several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub object_count: usize,
    /// The first objects. `read-scene` lists all of them.
    pub objects: Vec<ModelObject>,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub textures: usize,
    pub bounds: SceneBounds,
    /// Motion in the file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ModelClip>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedFeature>,
}

/// A validated model, ready to become a project or to join one.
pub struct GlbPlacement {
    pub(super) document: Document,
    pub(super) report: ModelReport,
}

/// The nodes of the default scene. Parents come before their children.
pub(super) struct Hierarchy<'a> {
    pub(super) order: Vec<usize>,
    pub(super) parents: Vec<Option<usize>>,
    pub(super) seen: Vec<bool>,
    pub(super) binary: &'a [u8],
}

fn hierarchy<'a>(
    root: &Root,
    binary: &'a [u8],
    skipped: &mut Skipped,
) -> Result<Hierarchy<'a>, String> {
    let scene = root
        .scenes
        .get(root.scene)
        .ok_or("The GLB has no scene. Export the objects, not only their data.")?;
    if root.scenes.len() > 1 {
        skipped.add(
            "other scenes",
            format!("{} scenes", root.scenes.len()),
            "Only the default scene is opened.",
        );
    }
    let mut tree = Hierarchy {
        order: Vec::new(),
        parents: vec![None; root.nodes.len()],
        seen: vec![false; root.nodes.len()],
        binary,
    };
    let mut stack: Vec<_> = scene.nodes.iter().rev().map(|&node| (node, None)).collect();
    while let Some((index, parent)) = stack.pop() {
        let label = root.node_label(index);
        let node = root
            .nodes
            .get(index)
            .ok_or_else(|| format!("{label} does not exist"))?;
        if std::mem::replace(&mut tree.seen[index], true) {
            return Err(format!("{label} has two parents, or is its own ancestor"));
        }
        tree.order.push(index);
        tree.parents[index] = parent;
        stack.extend(
            node.children
                .iter()
                .rev()
                .map(|&child| (child, Some(index))),
        );
    }
    Ok(tree)
}

/// What a part hangs from.
#[derive(Clone, Copy, PartialEq)]
enum Holder {
    Scene,
    Part(usize),
    /// A node that is a bone of a character.
    Bone(usize),
}

/// One node with a mesh, placed relative to what it hangs from.
struct Part {
    node: usize,
    holder: Holder,
    local: SceneTransform,
}

/// Finds the parts without a skeleton. A node without a mesh only moves its
/// children, so its transform becomes a part of theirs.
fn parts(
    root: &Root,
    tree: &Hierarchy<'_>,
    carriers: &BTreeMap<usize, (String, String)>,
    skinned: &BTreeSet<usize>,
) -> Result<Vec<Part>, String> {
    let mut parts: Vec<Part> = Vec::new();
    let mut places = vec![(Holder::Scene, SceneTransform::default()); root.nodes.len()];
    let mut worlds = vec![SceneTransform::default(); root.nodes.len()];
    for &index in &tree.order {
        let node = &root.nodes[index];
        let (mut holder, above) = tree.parents[index]
            .map_or((Holder::Scene, SceneTransform::default()), |parent| {
                places[parent]
            });
        let own = read_local_transform(node)
            .map_err(|error| format!("{}: {error}", root.node_label(index)))?;
        let mut local = above.compose(own);
        worlds[index] = tree.parents[index].map_or(own, |parent| worlds[parent].compose(own));
        if carriers.contains_key(&index) {
            holder = Holder::Bone(index);
            local = SceneTransform::default();
        }
        // A character is at the origin, so its children keep their place in the scene.
        if skinned.contains(&index) && !matches!(holder, Holder::Bone(_)) {
            holder = Holder::Part(index);
            local = worlds[index];
        }
        if node.mesh.is_some() && node.skin.is_none() {
            if parts.len() == MAX_OBJECTS {
                return Err(format!(
                    "The model has more than {MAX_OBJECTS} separate meshes. Join meshes in the modelling program and export again."
                ));
            }
            parts.push(Part {
                node: index,
                holder,
                local,
            });
            holder = Holder::Part(index);
            local = SceneTransform::default();
        }
        places[index] = (holder, local);
    }
    Ok(parts)
}

/// An object id from a name, unique in `used`.
pub(in crate::sculpt) fn object_id(name: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = String::new();
    for letter in name.chars() {
        if letter.is_ascii_alphanumeric() {
            base.push(letter.to_ascii_lowercase());
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
    }
    let base = clip(&base, 56).trim_end_matches('-');
    let base = match base.bytes().next() {
        None => "object".into(),
        Some(first) if first.is_ascii_digit() => format!("object-{base}"),
        Some(_) => base.to_owned(),
    };
    let mut id = base.clone();
    let mut number = 2;
    while !used.insert(id.clone()) {
        id = format!("{base}-{number}");
        number += 1;
    }
    id
}

fn object_name(name: Option<&str>, number: usize) -> String {
    clean_name(name).unwrap_or_else(|| match number {
        1 => "Object".into(),
        _ => format!("Object {number}"),
    })
}

/// The opened scene and the object id of each node that has one.
pub(super) struct Opened {
    pub(super) document: Document,
    pub(super) ids: Vec<Option<String>>,
    pub(super) report: ModelReport,
}

/// Collects the objects of a file, with all their pictures and sizes.
struct Objects<'a> {
    document: Document,
    assets: Assets,
    used: BTreeSet<String>,
    /// The id for the only object of a file, or for its only character.
    file_id: Option<&'a str>,
    list: Vec<ImportedSceneMesh>,
    vertices: usize,
    triangles: usize,
}

impl Objects<'_> {
    fn add(
        &mut self,
        builder: MeshBuilder,
        id: Option<&str>,
        name: Option<&str>,
        at: &str,
    ) -> Result<&mut ImportedSceneMesh, String> {
        builder
            .place(&mut self.document)
            .map_err(|error| format!("{at}: {error}"))?;
        let sculpt = self.document.sculpt.take().expect("placed mesh");
        self.vertices += sculpt.summary.vertices;
        self.triangles += sculpt.summary.triangles;
        if self.vertices > DENSE_MAX_VERTICES || self.triangles > DENSE_MAX_TRIANGLES {
            return Err(format!(
                "The model has more than {DENSE_MAX_VERTICES} vertices or {DENSE_MAX_TRIANGLES} triangles. Reduce it in the modelling program and export again."
            ));
        }
        // Placing textures keeps only the pictures of the current mesh.
        self.assets
            .merge(&std::mem::take(&mut self.document.assets));
        let name = object_name(name, self.list.len() + 1);
        self.list.push(ImportedSceneMesh {
            id: object_id(id.unwrap_or(&name), &mut self.used),
            name,
            collection: None,
            parent: None,
            bone: None,
            local: SceneTransform::default(),
            sculpt,
        });
        Ok(self.list.last_mut().expect("just pushed"))
    }
}

/// Adds a character as one object. Returns its id.
fn add_character(
    file: &mut ModelFile<'_>,
    objects: &mut Objects<'_>,
    mut character: Character,
) -> Result<Option<String>, String> {
    let root = file.root;
    let mut builder = MeshBuilder::new();
    for &index in &character.meshes {
        let node = &root.nodes[index];
        let (mesh, skin) = node.mesh.zip(node.skin).expect("node with a skinned mesh");
        let slots = &character.skins[&skin];
        builder.add(file, mesh, node.weights.as_deref(), Some(slots))?;
    }
    if builder.is_empty() {
        return Ok(None);
    }
    let weights = builder.take_weights();
    let first = character.meshes[0];
    let file_id = objects.file_id;
    let name = match character.meshes.as_slice() {
        _ if file_id.is_some() => file_id,
        [only] => {
            let node = &root.nodes[*only];
            let mesh = node.mesh.and_then(|mesh| root.meshes[mesh].name.as_deref());
            node.name.as_deref().or(mesh)
        }
        _ => character.name.as_deref(),
    };
    let added = objects.add(
        builder,
        file_id,
        Some(name.unwrap_or("Character")),
        &root.node_label(first),
    )?;
    let id = added.id.clone();
    let (skin, data) = skin_data(&mut character, weights)?;
    added.sculpt.rig = Some(Arc::new(Rig::imported(
        character.bones,
        added.sculpt.asset.clone(),
        skin.clone(),
        character.bind_differs,
    )));
    objects.document.mesh_assets.1.insert(skin, data);
    Ok(Some(id))
}

/// Opens the default scene. `file` is the name of the file without its ending.
pub(super) fn open(
    root: &Root,
    binary: &[u8],
    skipped: Skipped,
    file_name: Option<&str>,
) -> Result<Opened, String> {
    let file_name = clean_name(file_name);
    let mut file = ModelFile::new(root, binary, skipped);
    let mut document = Document::new(1920, 1080)?;
    let assets = std::mem::take(&mut document.assets);
    let mut objects = Objects {
        document,
        assets,
        used: BTreeSet::new(),
        file_id: None,
        list: Vec::new(),
        vertices: 0,
        triangles: 0,
    };
    let tree = hierarchy(root, binary, &mut file.skipped)?;
    let mut rigged = Vec::new();
    let mut ids = vec![None; root.nodes.len()];
    let mut skinned = BTreeSet::new();
    let mut carriers = BTreeMap::new();
    let characters = characters(root, &tree)?;
    if characters.len() == 1 {
        objects.file_id = file_name.as_deref();
    }
    for character in characters {
        let bones = character.carriers.clone();
        let nodes = character.meshes.clone();
        if let Some(id) = add_character(&mut file, &mut objects, character)? {
            carriers.extend(
                bones
                    .into_iter()
                    .map(|(node, bone)| (node, (id.clone(), bone))),
            );
            for node in nodes {
                ids[node] = Some(id.clone());
                skinned.insert(node);
            }
            rigged.push(id);
        }
    }
    let parts = parts(root, &tree, &carriers, &skinned)?;
    if parts.is_empty() && rigged.is_empty() {
        return Err(match root.animations.len() {
            0 => "The GLB has no mesh to show".into(),
            count => format!(
                "The GLB has no mesh to show. It holds {count} animation clip{} for another model. Open that model, then run liris sculpt add-clips PROJECT with this file.",
                if count == 1 { "" } else { "s" }
            ),
        });
    }
    objects.file_id = file_name
        .as_deref()
        .filter(|_| parts.len() == 1 && rigged.is_empty());
    let mut empty = vec![None; root.nodes.len()];
    for part in parts {
        let node = &root.nodes[part.node];
        // Children of a part that shows nothing hang from its own holder.
        let (holder, local) = match part.holder {
            Holder::Part(parent) => empty[parent].map_or(
                (part.holder, part.local),
                |(holder, above): (Holder, SceneTransform)| (holder, above.compose(part.local)),
            ),
            _ => (part.holder, part.local),
        };
        let mut builder = MeshBuilder::new();
        let mesh = node.mesh.expect("part with a mesh");
        builder.add(&mut file, mesh, node.weights.as_deref(), None)?;
        if builder.is_empty() {
            empty[part.node] = Some((holder, local));
            continue;
        }
        let name = node.name.as_deref().or(root.meshes[mesh].name.as_deref());
        let id = objects.file_id;
        let added = objects.add(builder, id, name, &root.node_label(part.node))?;
        added.local = local;
        match holder {
            Holder::Scene => {}
            Holder::Part(parent) => added.parent.clone_from(&ids[parent]),
            Holder::Bone(bone) => {
                let (parent, bone) = carriers[&bone].clone();
                added.parent = Some(parent);
                added.bone = Some(bone);
            }
        }
        ids[part.node] = Some(added.id.clone());
    }
    let Objects {
        mut document,
        assets,
        list: mut objects,
        vertices,
        triangles,
        ..
    } = objects;
    if objects.is_empty() {
        return Err("The GLB has no triangles to show".into());
    }
    let model = file_name.filter(|_| objects.len() > 1);
    for object in &mut objects {
        object.collection.clone_from(&model);
    }
    let textures: Vec<_> = objects
        .iter()
        .flat_map(|object| object.sculpt.texture_references())
        .collect();
    let pixels = texture_pixels(textures.iter().copied());
    if textures.len() > SCULPT_TEXTURE_MAX_COUNT || pixels > SCULPT_TEXTURE_MAX_PIXELS {
        return Err(format!(
            "The model has {} textures with {pixels} pixels and Sculpt holds at most {SCULPT_TEXTURE_MAX_COUNT} textures with {SCULPT_TEXTURE_MAX_PIXELS} pixels. Export it with fewer or smaller textures.",
            textures.len()
        ));
    }
    let texture_count = textures
        .iter()
        .map(|texture| &texture.asset)
        .collect::<BTreeSet<_>>()
        .len();
    let materials = objects
        .iter()
        .flat_map(|object| &object.sculpt.summary.materials)
        .collect::<BTreeSet<_>>()
        .len();
    let listed = objects
        .iter()
        .take(LISTED_OBJECTS)
        .map(|object| ModelObject {
            id: object.id.clone(),
            name: object.name.clone(),
            parent: object.parent.clone(),
            bone: object.bone.clone(),
            bones: object.sculpt.rig.as_ref().map(|rig| rig.bones().len()),
            triangles: object.sculpt.summary.triangles,
            materials: object.sculpt.summary.materials.len(),
        })
        .collect();
    let object_count = objects.len();
    document.assets = assets;
    document.install_imported_sculpt_scene(objects)?;
    let motions = clips(root, binary, &mut file.skipped)?;
    let mut listed_clips: Vec<_> = motions
        .iter()
        .map(|motion| ModelClip {
            name: motion.name.clone(),
            seconds: motion.clip.seconds,
            channels: motion.channels,
            objects: Vec::new(),
        })
        .collect();
    for id in &rigged {
        let added = document.attach_clips(id, &motions)?;
        document.validate_sculpt_rig(id)?;
        for clip in &mut listed_clips {
            if added.clips.iter().any(|added| added.name == clip.name) {
                clip.objects.push(id.clone());
            }
        }
    }
    for clip in &listed_clips {
        if clip.objects.is_empty() {
            file.skipped.add(
                "motion of objects",
                format!("{:?}", clip.name),
                "The objects stay at their rest position. Use import-animated-scene-glb to open one such clip as keys.",
            );
        }
    }
    document.refresh_texture_assets()?;
    let report = ModelReport {
        generator: root.generator.clone(),
        model,
        object_count,
        objects: listed,
        vertices,
        triangles,
        materials,
        textures: texture_count,
        bounds: document.with_sculpt_evaluation(Document::sculpt_scene_bounds)?,
        clips: listed_clips,
        skipped: file.skipped.finish(),
    };
    Ok(Opened {
        document,
        ids,
        report,
    })
}

impl GlbPlacement {
    /// `name` is the name of the file without its ending, if there is a file.
    pub(crate) fn new(bytes: &[u8], name: Option<&str>) -> Result<Self, String> {
        let (root, binary, skipped) = read::read(bytes)?;
        let Opened {
            document, report, ..
        } = open(&root, binary, skipped, name)?;
        Ok(Self { document, report })
    }

    pub fn report(&self) -> &ModelReport {
        &self.report
    }
}

impl Document {
    /// Opens a self-contained binary glTF model as a new Sculpt project.
    pub fn from_glb(bytes: &[u8]) -> Result<Self, String> {
        Self::from_glb_with_report(bytes, None).map(|(document, _)| document)
    }

    /// Opens a model and reports its objects and what Sculpt does not show.
    /// `name` is the name of the file without its ending.
    pub fn from_glb_with_report(
        bytes: &[u8],
        name: Option<&str>,
    ) -> Result<(Self, ModelReport), String> {
        GlbPlacement::new(bytes, name).map(|model| (model.document, model.report))
    }

    /// Adds a model to the scene, beside the objects that are already there.
    pub(crate) fn apply_glb(&mut self, placement: GlbPlacement) -> Result<(), String> {
        self.append_sculpt_scene(placement.document)
    }
}
