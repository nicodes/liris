//! Opens a glTF scene as editable Sculpt objects, with a report of what it holds.
use std::collections::BTreeSet;

use serde::Serialize;

use super::{
    import::{MeshBuilder, ModelFile, clip},
    read::{self, Root, Skipped, SkippedFeature},
    scene::read_local_transform,
};
use crate::sculpt::{
    Document, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_PIXELS,
    density::{DENSE_MAX_TRIANGLES, DENSE_MAX_VERTICES},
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
    pub triangles: usize,
    pub materials: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelClip {
    pub name: Option<String>,
    pub channels: usize,
}

/// What a model file became in Sculpt.
#[derive(Clone, Debug, Serialize)]
pub struct ModelReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    pub object_count: usize,
    /// The first objects. `read-scene` lists all of them.
    pub objects: Vec<ModelObject>,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: usize,
    pub textures: usize,
    pub bounds: SceneBounds,
    /// Motion in the file, which a static import does not keep.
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

/// One node with a mesh, placed relative to the nearest ancestor with a mesh.
struct Part {
    node: usize,
    parent: Option<usize>,
    local: SceneTransform,
}

/// Finds the parts of the default scene. A node without a mesh only moves its
/// children, so its transform becomes a part of theirs.
fn parts(root: &Root, skipped: &mut Skipped) -> Result<Vec<Part>, String> {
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
    let mut parts: Vec<Part> = Vec::new();
    let mut seen = vec![false; root.nodes.len()];
    let mut stack: Vec<_> = scene
        .nodes
        .iter()
        .rev()
        .map(|&node| (node, None, SceneTransform::default()))
        .collect();
    while let Some((index, parent, above)) = stack.pop() {
        let label = root.node_label(index);
        let node = root
            .nodes
            .get(index)
            .ok_or_else(|| format!("{label} does not exist"))?;
        if std::mem::replace(&mut seen[index], true) {
            return Err(format!("{label} has two parents, or is its own ancestor"));
        }
        let local =
            above.compose(read_local_transform(node).map_err(|error| format!("{label}: {error}"))?);
        let (parent, above) = if node.mesh.is_some() {
            if let Some(skin) = node.skin {
                let skin = root.skins.get(skin);
                return Err(format!(
                    "{label} is a part of a character with a skeleton (skin {:?} with {} joints). Sculpt opens models without a skeleton. In the modelling program, apply the armature to the meshes and export again.",
                    skin.and_then(|skin| skin.name.as_deref())
                        .unwrap_or_default(),
                    skin.map_or(0, |skin| skin.joints.len())
                ));
            }
            if parts.len() == MAX_OBJECTS {
                return Err(format!(
                    "The model has more than {MAX_OBJECTS} separate meshes. Join meshes in the modelling program and export again."
                ));
            }
            parts.push(Part {
                node: index,
                parent,
                local,
            });
            (Some(index), SceneTransform::default())
        } else {
            (parent, local)
        };
        stack.extend(
            node.children
                .iter()
                .rev()
                .map(|&child| (child, parent, above)),
        );
    }
    if parts.is_empty() {
        return Err(match root.animations.len() {
            0 => "The GLB has no mesh to show".into(),
            count => format!(
                "The GLB has no mesh to show. It holds {count} animation clip{} for another model.",
                if count == 1 { "" } else { "s" }
            ),
        });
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
    let name: String = name
        .unwrap_or_default()
        .chars()
        .filter(|letter| !letter.is_control())
        .collect();
    let name = clip(name.trim(), 128).trim_end();
    if name.is_empty() && number == 1 {
        "Object".into()
    } else if name.is_empty() {
        format!("Object {number}")
    } else {
        name.into()
    }
}

/// The opened scene and the object id of each node that has one.
pub(super) struct Opened {
    pub(super) document: Document,
    pub(super) ids: Vec<Option<String>>,
    pub(super) report: ModelReport,
}

pub(super) fn open(root: &Root, binary: &[u8], skipped: Skipped) -> Result<Opened, String> {
    let mut file = ModelFile::new(root, binary, skipped);
    let mut document = Document::new(1920, 1080)?;
    let mut assets = std::mem::take(&mut document.assets);
    let mut used = BTreeSet::new();
    let mut ids = vec![None; root.nodes.len()];
    let mut empty = vec![None; root.nodes.len()];
    let mut objects = Vec::new();
    let (mut vertices, mut triangles) = (0, 0);
    for part in parts(root, &mut file.skipped)? {
        let node = &root.nodes[part.node];
        // Children of a part that shows nothing hang from its own parent.
        let (parent, local) = match part.parent.and_then(|parent| empty[parent]) {
            Some((parent, above)) => (parent, SceneTransform::compose(above, part.local)),
            None => (part.parent, part.local),
        };
        let mut builder = MeshBuilder::new();
        builder.add(
            &mut file,
            node.mesh.expect("part with a mesh"),
            node.weights.as_deref(),
        )?;
        if builder.is_empty() {
            empty[part.node] = Some((parent, local));
            continue;
        }
        builder
            .place(&mut document)
            .map_err(|error| format!("{}: {error}", root.node_label(part.node)))?;
        let sculpt = document.sculpt.take().expect("placed mesh");
        vertices += sculpt.summary.vertices;
        triangles += sculpt.summary.triangles;
        if vertices > DENSE_MAX_VERTICES || triangles > DENSE_MAX_TRIANGLES {
            return Err(format!(
                "The model has more than {DENSE_MAX_VERTICES} vertices or {DENSE_MAX_TRIANGLES} triangles. Reduce it in the modelling program and export again."
            ));
        }
        // Placing textures keeps only the pictures of the current mesh.
        assets.merge(&std::mem::take(&mut document.assets));
        let mesh_name = node.mesh.and_then(|mesh| root.meshes[mesh].name.as_deref());
        let name = object_name(node.name.as_deref().or(mesh_name), objects.len() + 1);
        let id = object_id(&name, &mut used);
        ids[part.node] = Some(id.clone());
        objects.push(ImportedSceneMesh {
            id,
            name,
            parent: parent.and_then(|parent: usize| ids[parent].clone()),
            local,
            sculpt,
        });
    }
    if objects.is_empty() {
        return Err("The GLB has no triangles to show".into());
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
            triangles: object.sculpt.summary.triangles,
            materials: object.sculpt.summary.materials.len(),
        })
        .collect();
    let object_count = objects.len();
    document.assets = assets;
    document.install_imported_sculpt_scene(objects)?;
    document.refresh_texture_assets()?;
    let report = ModelReport {
        generator: root.generator.clone(),
        object_count,
        objects: listed,
        vertices,
        triangles,
        materials,
        textures: texture_count,
        bounds: document.sculpt_scene_bounds()?,
        clips: root
            .animations
            .iter()
            .map(|clip| ModelClip {
                name: clip.name.clone(),
                channels: clip.channels.len(),
            })
            .collect(),
        skipped: file.skipped.finish(),
    };
    Ok(Opened {
        document,
        ids,
        report,
    })
}

impl GlbPlacement {
    pub(crate) fn new(bytes: &[u8]) -> Result<Self, String> {
        let (root, binary, skipped) = read::read(bytes)?;
        let Opened {
            document, report, ..
        } = open(&root, binary, skipped)?;
        Ok(Self { document, report })
    }

    pub fn report(&self) -> &ModelReport {
        &self.report
    }
}

impl Document {
    /// Opens a self-contained binary glTF model as a new Sculpt project.
    pub fn from_glb(bytes: &[u8]) -> Result<Self, String> {
        Self::from_glb_with_report(bytes).map(|(document, _)| document)
    }

    /// Opens a model and reports its objects and what Sculpt does not show.
    pub fn from_glb_with_report(bytes: &[u8]) -> Result<(Self, ModelReport), String> {
        GlbPlacement::new(bytes).map(|model| (model.document, model.report))
    }

    /// Adds a model to the scene, beside the objects that are already there.
    pub(crate) fn apply_glb(&mut self, placement: GlbPlacement) -> Result<(), String> {
        self.append_sculpt_scene(placement.document)
    }
}
