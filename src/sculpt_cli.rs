use std::{
    collections::{BTreeSet, HashSet},
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    Document, OBJ_IMPORT_MAX_BYTES, PNG_IMPORT_MAX_BYTES, ProjectEdit, ProjectFile,
    SCULPT_PNG_MAX_DIMENSION, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_DIMENSION,
    SCULPT_TEXTURE_MAX_PIXELS, SCULPT_TEXTURE_MAX_TILE, SculptExportKind, SculptInk,
    SculptRenderOptions, Snapshot, is_valid_sculpt_material_name,
};
use serde_json::{Value, json};

use crate::Result;

pub(crate) mod animation;
pub(crate) mod character;
pub(crate) mod components;
pub(crate) mod decal;
pub(crate) mod density;
pub(crate) mod geometry;
pub(crate) mod lighting;
pub(crate) mod mask_bitmap;
pub(crate) mod modifiers;
pub(crate) mod motion_review;
pub(crate) mod organic;
pub(crate) mod physics;
pub(crate) mod rigging;
pub(crate) mod texture_mix;
pub(crate) mod texture_picks;
pub(crate) mod texture_ray;
pub(crate) mod texture_stack;

pub(super) const VERBS: &[&str] = &[
    "read-material-comments",
    "add-material-comment",
    "set-material-comment",
    "remove-material-comment",
    "read-sbs",
    "read-detail-source",
    "read-texture-decals",
    "read-texture-layers-at",
    "pick-texture-layer",
    "read-texture-ray",
    "pick-texture-ray",
    "preview-texture-decal",
    "edit-texture-decal",
    "read-components",
    "select-components",
    "preview-component-edit",
    "apply-component-edit",
    "preflight-dense-mesh",
    "import-dense-mesh",
    "add-clips",
    "pose",
    "play",
    "render-frames",
    "attach",
    "read-rig",
    "preview-rig",
    "edit-rig",
    "read-modifiers",
    "read-modifier-edges",
    "preview-modifier-edit",
    "apply-modifier-edit",
    "geometry-template",
    "read-geometry",
    "preview-geometry",
    "edit-geometry",
    "read-sculpt-strokes",
    "capture-sculpt-stroke",
    "preview-sculpt-stroke",
    "apply-sculpt-stroke",
    "set-detail-source",
    "clear-detail-source",
    "import-sbs",
    "read-material-sbs",
    "export-sbs",
    "new-material",
    "init-material",
    "read-material",
    "set-material",
    "edit-material-controls",
    "arrange-material",
    "preview-material-layout",
    "preview-material-duplicate",
    "duplicate-material-nodes",
    "export-material-branch",
    "preview-paste-material-branch",
    "paste-material-branch",
    "layout-material-nodes",
    "add-material-node",
    "set-material-node",
    "set-material-node-bypass",
    "remove-material-node",
    "connect-material",
    "assign-material-output",
    "material-node-png",
    "export-material-map",
    "render-material",
    "apply-material",
    "new-sketch",
    "init-sketch",
    "read-sketch",
    "preview-sketch-corner",
    "preview-sketch-arc",
    "create-sketch-arc",
    "apply-sketch-corner",
    "preview-sketch-offset",
    "preview-sketch-boundary",
    "apply-sketch-boundary",
    "read-sketch-window",
    "preview-sketch-window-move",
    "apply-sketch-window-move",
    "apply-sketch-offset",
    "set-sketch-unit",
    "add-sketch-layer",
    "read-sketch-layer-states",
    "save-sketch-layer-state",
    "rename-sketch-layer-state",
    "delete-sketch-layer-state",
    "preview-restore-sketch-layer-state",
    "restore-sketch-layer-state",
    "set-sketch-layer",
    "add-dimension",
    "set-dimension",
    "add-sketch-entity",
    "set-sketch-entity",
    "set-sketch-parallel",
    "clear-sketch-parallel",
    "remove-sketch-item",
    "snap-sketch",
    "export-sketch",
    "read-dxf",
    "import-dxf",
    "read-sketch-dxf",
    "export-dxf",
    "read-dwg",
    "import-dwg",
    "read-sketch-dwg",
    "export-dwg",
    "set-measurement",
    "set-radial-measurement",
    "set-block",
    "set-sketch-array",
    "set-block-instance",
    "set-hatch",
    "set-sketch-plot",
    "remove-sketch-detail",
    "read-sketch-plot",
    "plot-sketch",
    "import-stencil",
    "trace-stencil",
    "read-stencil",
    "move-stencil-contour",
    "set-stencil-point",
    "remove-stencil-contour",
    "set-stencil-sheet",
    "export-stencil",
    "inspect-stencil-registration",
    "export-stencil-registration",
    "preview-stencil-placement",
    "apply-stencil-placement",
    "read-stencil-print-proof",
    "export-stencil-print-proof",
    "set-stencil-production",
    "set-stencil-mat",
    "remove-stencil-mat",
    "assign-stencil-mat",
    "release-stencil-mat",
    "preview-stencil-mat",
    "read-stencil-production",
    "export-stencil-sheet",
    "dry-run-stencil",
    "read-stencil-sheet-map",
    "export-stencil-sheet-map",
    "new",
    "read-lighting",
    "edit-lighting",
    "set-environment",
    "path-render",
    "path-sequence",
    "inspect-motion-sheet",
    "render-motion-sheet",
    "inspect-path",
    "read-scene",
    "export-scene-glb",
    "export-animated-scene-glb",
    "import-animated-scene-glb",
    "edit-scene",
    "object-mesh",
    "import",
    "place",
    "inspect",
    "mesh",
    "set-mesh",
    "remove-mesh",
    "set-timeline",
    "read-physics",
    "set-physics",
    "clear-physics",
    "bake-physics",
    "sample-physics",
    "read-animation",
    "edit-animation",
    "sample-animation",
    "read-cameras",
    "fit-camera",
    "add-camera",
    "set-camera",
    "copy-camera",
    "rename-camera",
    "remove-camera",
    "export",
    "render",
    "bake",
    "set-mesh-map",
    "remove-mesh-map",
    "export-mesh-map",
    "set-texture",
    "create-texture",
    "paint-texture",
    "add-texture-layer",
    "set-texture-layer",
    "duplicate-texture-layer",
    "read-texture-channel-mix",
    "preview-texture-channel-mix",
    "edit-texture-channel-mix",
    "preview-texture-stack",
    "edit-texture-stack",
    "remove-texture-layer",
    "flatten-texture",
    "add-texture-mask",
    "set-texture-mask",
    "copy-texture-mask",
    "import-texture-mask",
    "paint-texture-mask",
    "invert-texture-mask",
    "invert-texture-mask-values",
    "clear-texture-mask",
    "remove-texture-mask",
    "export-texture-mask",
    "fill-texture-channel",
    "paint-texture-channel",
    "remove-texture-channel",
    "export-texture-channel",
    "remove-texture",
    "export-texture",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const TRANSFORM_OPTIONS: &[(&str, &str)] = &[
    ("x", "x"),
    ("y", "y"),
    ("z", "z"),
    ("scale", "scale"),
    ("rotate-x", "rotate_x"),
    ("rotate-y", "rotate_y"),
    ("rotate-z", "rotate_z"),
];
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"set_mesh","x":3,"scale":2,"rotate_z":90}]"#;
pub(super) const SCOPE: &str = "A project holds one or more mesh objects. OBJ interchange preserves triangulated geometry, UVs, normals, and material names. Use embedded PNG textures for base color. GLB interchange supports evaluated geometry, material groups, and embedded base-color, roughness, and metallic textures. USDZ exports the same mesh and maps in an editable USD scene.";

#[derive(Clone, Copy)]
pub(crate) enum MeshInput {
    Obj,
    Glb,
    AnimatedSceneGlb(Option<f64>),
}

impl MeshInput {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Obj => ".obj",
            Self::Glb | Self::AnimatedSceneGlb(_) => ".glb",
        }
    }

    pub(crate) fn maximum(self) -> usize {
        match self {
            Self::Obj => OBJ_IMPORT_MAX_BYTES,
            Self::Glb | Self::AnimatedSceneGlb(_) => liris::GLB_MAX_BYTES,
        }
    }

    pub(crate) fn open(self, bytes: &[u8]) -> Result<Document> {
        match self {
            Self::Obj => Document::from_obj(bytes),
            Self::Glb => Document::from_glb(bytes),
            Self::AnimatedSceneGlb(fps) => {
                Document::from_animated_scene_glb(bytes, fps).map(|(doc, _)| doc)
            }
        }
    }

    pub(crate) fn place(
        self,
        bytes: &[u8],
        name: Option<&str>,
    ) -> std::result::Result<ProjectEdit, liris::ProjectError> {
        match self {
            Self::Obj => ProjectEdit::place_obj(bytes),
            Self::Glb => ProjectEdit::place_glb(bytes, name),
            Self::AnimatedSceneGlb(_) => Err(liris::ProjectError::InvalidEdit(
                "A scene GLB opens as a new Sculpt project".into(),
            )),
        }
    }
}

pub(super) fn mesh_import_help() -> Value {
    json!({
        "formats":["obj","glb"],
        "detection":"CLI detects binary glTF by its glTF magic bytes. Other input is parsed as OBJ.",
        "glb_scope":"Binary glTF 2.0 with embedded data, up to 128 meshes. Each mesh becomes one object with an id made from its name, and the parents stay. A single object, and the character of a file, get the id from the file name. Several objects also get the file name as their collection. All meshes on one skeleton become one object. A node without a mesh only moves its children. PNG and JPEG textures, texture repeats, cutouts, factors, single-sided materials, sparse and quantized data are kept. A metallic-roughness texture becomes editable roughness and metallic channels. The answer has a report: objects, sizes, clips, and in skipped each optional part that Liris does not show. An error names the part of the file and what to do.",
        "glb_refused":"External files, mesh compression, other extensions that the file marks as required, and bones with a skew or a negative scale.",
        "glb_characters":"Meshes on one skeleton become one object with bones, skin weights and the clips of the file. Show a moment of a clip with pose, and add clips from other files with add-clips. A mesh below a bone, such as a sword in a hand, becomes its own object that follows the bone.",
        "glb_place_behavior":"place adds the objects of the model to the scene. An id that is already in use gets a number. The answer lists the added objects.",
        "maximum_obj_bytes":OBJ_IMPORT_MAX_BYTES,"maximum_glb_bytes":liris::GLB_MAX_BYTES,
        "texture_pixel_budget":liris::SCULPT_TEXTURE_MAX_PIXELS,
        "glb_media_type":GLB_MEDIA_TYPE,
        "glb_import":"POST /import-glb",
        "glb_place":"POST [PROJECT_PREFIX]/place-glb?revision=N"
    })
}

/// Opens a new project. A GLB also gives a report of what the file holds.
pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<(Document, Option<Value>)> {
    let [source] = args else {
        return Err("Expected liris sculpt import PROJECT SOURCE.obj|SOURCE.glb|-".into());
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let (format, bytes) = read_mesh(source)?;
    if matches!(format, MeshInput::Glb) {
        let (document, report) = Document::from_glb_with_report(&bytes, model_name(source))?;
        return Ok((document, Some(json!(report))));
    }
    Ok((format.open(&bytes)?, None))
}

pub(crate) fn animated_glb_import_rate(text: &str) -> Result<f64> {
    let text = text.trim();
    let rate = match text.split_once('/') {
        Some((numerator, denominator)) => numerator
            .parse::<u32>()
            .ok()
            .zip(denominator.parse::<u32>().ok())
            .map(|(numerator, denominator)| f64::from(numerator) / f64::from(denominator)),
        None => text.parse::<f64>().ok(),
    };
    rate.filter(|rate| (1.0..=240.0).contains(rate))
        .ok_or_else(|| "Enter a sampling rate from 1 to 240 as a decimal or fraction".into())
}

pub(super) fn import_animated_scene_glb(
    project: &ProjectFile,
    args: &[String],
) -> Result<(Document, Value)> {
    let (source, fps) = match args {
        [source] => (source, None),
        [source, flag, rate] if flag == "--fps" => (source, Some(animated_glb_import_rate(rate)?)),
        _ => {
            return Err(
                "Expected liris sculpt import-animated-scene-glb PROJECT SOURCE.glb|- [--fps RATE]"
                    .into(),
            );
        }
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let (format, bytes) = read_mesh(source)?;
    if !matches!(format, MeshInput::Glb) {
        return Err("Expected a binary glTF 2.0 animated scene file".into());
    }
    let (doc, summary) = Document::from_animated_scene_glb(&bytes, fps)?;
    Ok((doc, json!(summary)))
}

pub(super) fn animated_glb_import_help() -> Value {
    json!({
        "route":"POST /import-animated-scene-glb[?fps=RATE]",
        "creates_project":true,
        "timing":"Use the checked embedded Liris frame clock and rebase the exported half-open range to zero. Other GLBs need --fps RATE. The last source time must fall on the selected frame clock and becomes a visible final frame. Source duration and the saved timeline duration are both reported.",
        "scope":"Samples one LINEAR or STEP local TRS clip to editable keys at integer frames. Keeps mesh-node hierarchy and static local transforms in Y-up meters. Clip targets need positive axis scales. Evaluation between sampled frames can differ from the source. Refuses transform-only parents, multiple clips, skeletons (use import and pose for them), morphs, cubic channels, external resources and unsupported materials.",
        "limits":{"maximum_bytes":liris::GLB_MAX_BYTES,"nodes":128,"frames":4096,"keys":4096}
    })
}

/// Object ids before an edit, to find the ones that it adds.
pub(super) fn object_ids(project: &ProjectFile) -> Result<BTreeSet<String>> {
    let document = project.read().map_err(|error| error.to_string())?.document;
    let scene = document.inspect_sculpt_scene()?;
    Ok(scene
        .objects
        .iter()
        .map(|object| object.id.to_owned())
        .collect())
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [source] = args else {
        return Err(
            "Expected liris sculpt place PROJECT SOURCE.obj|SOURCE.glb|- [--if-revision N]".into(),
        );
    };
    let (format, bytes) = read_mesh(source)?;
    format
        .place(&bytes, model_name(source))
        .map_err(|error| error.to_string())
}

/// The name of a model file without its ending, or nothing for standard input.
fn model_name(source: &str) -> Option<&str> {
    if source == "-" {
        return None;
    }
    std::path::Path::new(source).file_stem()?.to_str()
}

fn read_mesh(source: &str) -> Result<(MeshInput, Vec<u8>)> {
    fn read(mut source: impl Read) -> Result<(MeshInput, Vec<u8>)> {
        let mut bytes = Vec::new();
        source
            .by_ref()
            .take(4)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        let format = if bytes.starts_with(b"glTF") {
            MeshInput::Glb
        } else {
            MeshInput::Obj
        };
        let maximum = format.maximum();
        source
            .take((maximum + 1 - bytes.len()) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > maximum {
            return Err(match format {
                MeshInput::Obj => "OBJ input exceeds 8 MiB".into(),
                MeshInput::Glb | MeshInput::AnimatedSceneGlb(_) => {
                    format!("GLB input exceeds {maximum} bytes")
                }
            });
        }
        Ok((format, bytes))
    }
    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)
    }
}

pub(super) fn set_mesh(args: &[String]) -> Result<Value> {
    if args.is_empty() || !args.len().is_multiple_of(2) {
        return Err("Expected at least one mesh transform option and value".into());
    }
    let mut change = json!({});
    for pair in args.chunks_exact(2) {
        let name = pair[0].strip_prefix("--").unwrap_or_default();
        let (_, key) = TRANSFORM_OPTIONS
            .iter()
            .find(|(flag, _)| *flag == name)
            .ok_or_else(|| format!("Unknown mesh option {}", pair[0]))?;
        if change.get(key).is_some() {
            return Err(format!("Repeated mesh option {}", pair[0]));
        }
        let value = pair[1]
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("Expected a finite number for {}", pair[0]))?;
        if *key == "scale" && value <= 0.0 {
            return Err("Mesh scale must be positive".into());
        }
        change[key] = json!(value);
    }
    Ok(change)
}

pub(super) const GLB_MEDIA_TYPE: &str = "model/gltf-binary";
pub(super) const USDZ_MEDIA_TYPE: &str = "model/vnd.usdz+zip";
pub(super) const USD_ZIP_MEDIA_TYPE: &str = "application/zip";
const EXPORT_FORMATS: &[&str] = &["obj", "glb", "usdz", "usd", "usda"];
pub(super) const EXPORT_SYNTAX: &str = "OUTPUT.obj|OUTPUT.glb|OUTPUT.usd|OUTPUT.usda|OUTPUT.usdz|- [--format obj|glb|usd|usda|usdz] [--if-revision N]";

const ATLAS_PICTURES: &str = "A texture that fills its material goes out as its original picture and does not count. Materials with the same pictures share one copy. The limits are for the other pictures: more than one tile in a material, a transparent texture on a surface without a cutout, roughness and metallic, normal and occlusion.";

pub(super) fn glb_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/export.glb?revision=N",
        "media_type":GLB_MEDIA_TYPE,
        "maximum_output_bytes":liris::GLB_MAX_BYTES,
        "atlas_limits":{"pictures":ATLAS_PICTURES,"maximum_side_pixels":8192,"maximum_total_pixels":33_554_432,"includes_all_maps":true},
        "file_response":["revision","output","bytes","format","characters","left_out"],
        "left_out":LEFT_OUT,
        "characters":CHARACTERS,
        "scope":"Exports transformed mesh geometry with material groups and embedded PNG atlases. Base-color alpha is baked over the fallback material color for opaque output. Roughness and metallic are exported as linear data in the green and blue channels of a packed PNG when a scalar channel is present.",
        "formats":"A .glb filename selects binary glTF. Raw stdout defaults to OBJ. Use --format glb with - for binary glTF on stdout. Existing destinations are protected."
    })
}

pub(super) fn scene_glb_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/export-scene.glb?revision=N[&frame=N]",
        "import":"Use liris sculpt import. It opens a scene with one or more objects.",
        "media_type":GLB_MEDIA_TYPE,
        "maximum_output_bytes":liris::GLB_MAX_BYTES,
        "maximum_metadata_bytes":2 * 1024 * 1024,
        "atlas_limits":{"pictures":ATLAS_PICTURES,"maximum_side_pixels":8192,"maximum_total_pixels":33_554_432},
        "file_response":["revision","output","bytes","format","scene","characters","left_out"],
        "left_out":LEFT_OUT,
        "characters":CHARACTERS,
        "scope":"Exports visible objects and their hierarchy in Y-up meters. Characters keep their skeletons and clips, and an object on a bone hangs from that bone. Object modifiers are baked. Use --frame to bake one exact animation frame, without skeletons. Hidden evaluator operands are excluded from geometry. Embedded textures include composited base color and packed roughness and metallic. The scene summary counts omitted tangent normal and ambient occlusion maps. Cameras, lighting, animation tracks and editable texture layers stay in the native project."
    })
}

pub(super) fn export_scene_glb(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let (target, frame) = match args {
        [target] => (target, None),
        [target, flag, frame] if flag == "--frame" => {
            (target, Some(frame.parse::<u32>().map_err(|_| "Invalid Sculpt scene frame")?))
        }
        _ => return Err("Expected liris sculpt export-scene-glb PROJECT OUTPUT.glb|- [--frame N] [--if-revision N]".into()),
    };
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.export_scene_glb(frame)?.bytes);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("glb"))
    {
        return Err("Sculpt scene GLB export requires a .glb filename".into());
    }
    let (bytes, summary) = snapshot
        .write_scene_glb(path, frame)
        .map_err(|error| error.to_string())?;
    let kind = if frame.is_some() {
        SculptExportKind::SceneGlbFrame
    } else {
        SculptExportKind::SceneGlb
    };
    let result = json!({
        "revision":snapshot.revision,"output":target,"bytes":bytes,"format":"glb","scene":summary
    });
    with_left_out(result, snapshot, kind).map(Some)
}

pub(super) fn animated_glb_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/export-animated-scene.glb?revision=N&start=N&end=N",
        "scope":"Exports one glTF 2.0 animation with visible Sculpt meshes and parent nodes in Y-up meters. Animation includes local object translation, quaternion rotation and positive scale. Cameras, lighting, normal and occlusion maps are omitted. Rig/bone deformation, physics, enabled cross-object Booleans and local shear are refused.",
        "range":"Use zero-based start inclusive and end exclusive. Times begin at zero in the file and follow the saved rational frame rate. The final sampled pose holds through the exclusive end time. Local transforms match sampled frames at float32 precision. Hold cuts use an adjacent float32 time before the next key.",
        "limits":{"minimum_frames":2,"maximum_frames":4096,"maximum_node_samples":65536,"maximum_triangle_samples":4000000,"maximum_bytes":liris::GLB_MAX_BYTES},
        "file_response":["revision","output","bytes","format","animation"]
    })
}

pub(super) fn export_animated_scene_glb(
    snapshot: &Snapshot,
    args: &[String],
) -> Result<Option<Value>> {
    let [target, first, left, second, right] = args else {
        return Err("Expected OUTPUT.glb|- --start N --end N --if-revision N".into());
    };
    let (start, end) = match (first.as_str(), second.as_str()) {
        ("--start", "--end") => (left, right),
        ("--end", "--start") => (right, left),
        _ => return Err("Provide one --start and one --end".into()),
    };
    let range = liris::AnimatedGlbRange {
        start: start
            .parse()
            .map_err(|_| "Invalid Sculpt animation start frame")?,
        end: end
            .parse()
            .map_err(|_| "Invalid Sculpt animation end frame")?,
    };
    if target == "-" {
        return crate::write_binary_stdout(
            &snapshot.document.export_animated_scene_glb(range)?.bytes,
        );
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("glb"))
    {
        return Err("Animated Sculpt scene export requires a .glb filename".into());
    }
    let (bytes, summary) = snapshot
        .write_animated_scene_glb(path, range)
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({
        "revision":snapshot.revision,"output":target,"bytes":bytes,"format":"glb","animation":summary
    })))
}

pub(super) fn usd_help() -> Value {
    json!({
        "studio_route":"GET [PROJECT_PREFIX]/export.usd.zip?revision=N",
        "studio_media_type":USD_ZIP_MEDIA_TYPE,
        "encodings":{"usd":"usda","usda":"usda"},
        "maximum_output_bytes":liris::USD_MAX_BYTES,
        "atlas_limits":{"pictures":ATLAS_PICTURES,"maximum_side_pixels":8192,"maximum_total_pixels":33_554_432,"includes_all_maps":true},
        "file_response":["revision","output","bytes","format","assets","left_out"],
        "left_out":LEFT_OUT,
        "scope":"Writes an editable standalone USDA scene with evaluated Y-up mesh geometry, normals, UVs, material bindings, opaque base color, roughness, metallic and assigned tangent normals and occlusion. PNG textures are saved in a relative companion directory when present. The normal and occlusion atlases retain 16-bit linear samples.",
        "formats":"Use a .usd or .usda destination. Use --format usd with - for a mesh that has no texture assets. Studio downloads a ZIP of model.usd and any companion textures. Extract it before opening the layer. Existing destinations are protected."
    })
}

pub(super) fn usdz_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/export.usdz?revision=N",
        "media_type":USDZ_MEDIA_TYPE,
        "maximum_output_bytes":liris::USDZ_MAX_BYTES,
        "atlas_limits":{"pictures":ATLAS_PICTURES,"maximum_side_pixels":8192,"maximum_total_pixels":33_554_432,"includes_all_maps":true},
        "file_response":["revision","output","bytes","format","left_out"],
        "left_out":LEFT_OUT,
        "scope":"Exports a portable USDZ with a USDA root layer, evaluated Y-up mesh geometry, indexed triangles, normals, UVs, material bindings, and embedded PNG atlas textures. Base color is opaque. Optional roughness and metallic are sampled from green and blue channels of a linear PNG. Assigned normal and occlusion maps are omitted.",
        "formats":"A .usdz filename selects USDZ. Use --format usdz with - for USDZ on stdout. Existing destinations are protected."
    })
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let (target, explicit) = match args {
        [target] => (target, None),
        [target, flag, format]
            if flag == "--format" && EXPORT_FORMATS.contains(&format.as_str()) =>
        {
            (target, Some(format.as_str()))
        }
        _ => {
            return Err(format!(
                "Expected liris sculpt export PROJECT {EXPORT_SYNTAX}"
            ));
        }
    };
    let path = Path::new(target);
    let known_extension = path.extension().and_then(|ext| {
        EXPORT_FORMATS
            .iter()
            .copied()
            .find(|format| ext.eq_ignore_ascii_case(format))
    });
    if explicit.is_none() && known_extension.is_none() && target != "-" {
        return Err(format!(
            "The name {target} does not say the format. End it with .obj, .glb, .usd, .usda or .usdz, or add --format {}",
            EXPORT_FORMATS.join("|")
        ));
    }
    let canonical = |format| if format == "usda" { "usd" } else { format };
    if explicit
        .map(canonical)
        .zip(known_extension.map(canonical))
        .is_some_and(|(requested, inferred)| requested != inferred)
    {
        return Err("--format conflicts with the output extension".into());
    }
    let format = canonical(explicit.or(known_extension).unwrap_or("obj"));
    if target == "-" {
        return match format {
            "glb" => crate::write_binary_stdout(&snapshot.document.export_glb()?),
            "usdz" => crate::write_binary_stdout(&snapshot.document.export_usdz()?),
            "usd" => crate::write_binary_stdout(&snapshot.document.export_usd()?),
            _ => crate::write_binary_stdout(snapshot.document.export_obj()?.as_bytes()),
        };
    }
    if format == "usd" {
        if known_extension.is_none() {
            return Err("Standalone USD requires a .usd or .usda filename".into());
        }
        let (bytes, assets) = snapshot
            .write_usd(path)
            .map_err(|error| error.to_string())?;
        let result = json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"format":format,"assets":assets});
        return with_left_out(result, snapshot, SculptExportKind::Usd).map(Some);
    }
    let (written, kind) = match format {
        "glb" => (snapshot.write_glb(path), SculptExportKind::Glb),
        "usdz" => (snapshot.write_usdz(path), SculptExportKind::Usdz),
        _ => (snapshot.write_obj(path), SculptExportKind::Obj),
    };
    let bytes = written.map_err(|error| error.to_string())?;
    let mut result = json!({"revision":snapshot.revision,"output":target,"bytes":bytes});
    if format != "obj" {
        result["format"] = json!(format);
    }
    with_left_out(result, snapshot, kind).map(Some)
}

const LEFT_OUT: &str = "The answer has left_out if the file does not have a part of the model, for example its bones, clips or other objects. These parts stay in the project.";
const CHARACTERS: &str = "A character keeps its skeleton, weights and clips. The file has the rest pose, and the names of the object, the bones, the clips and the materials. A clip keeps its own keys. A bone that IK or a rotation limit moves gets keys at the frame rate of the project, or 30 in each second without a timeline. A pose that you made by hand becomes one more clip. The answer lists each character with the number of its bones and clips, and pose_clip is the name of that clip. An enabled modifier, a mirrored or skewed transform, or a mesh that is not bound keeps the skeleton out of the file. Then the file has the posed mesh, and left_out gives the reason.";

fn with_left_out(mut result: Value, snapshot: &Snapshot, kind: SculptExportKind) -> Result<Value> {
    let (characters, left_out) = snapshot.document.sculpt_left_out(kind)?;
    if !characters.is_empty() {
        result["characters"] = json!(characters);
    }
    if !left_out.is_empty() {
        result["left_out"] = json!(left_out);
    }
    Ok(result)
}

pub(super) const CAMERA_POSE_SYNTAX: &str = "NAME [--projection ortho|perspective] [--yaw DEGREES] [--pitch DEGREES] [--zoom FACTOR] [--target X,Y,Z] [--distance RADII] | [--from X,Y,Z] [--look-at X,Y,Z] [--fov DEGREES]";
pub(super) const SET_CAMERA_SYNTAX: &str = "NAME [--frame N] [--projection ortho|perspective] [--yaw DEGREES] [--pitch DEGREES] [--zoom FACTOR] [--target X,Y,Z] [--distance RADII] | [--from X,Y,Z] [--look-at X,Y,Z] [--fov DEGREES]";
pub(super) const RENDER_SYNTAX: &str = "OUTPUT.png|- [--view shaded|color|wire|uv|material|ink|roughness|metallic] [--camera NAME | --projection ortho|perspective --yaw DEGREES --pitch DEGREES --zoom FACTOR --target X,Y,Z --distance RADII | --from X,Y,Z --look-at X,Y,Z --fov DEGREES] [--width N] [--height N] [--background #RRGGBB|transparent] [--lighting SETUP] [--line-width PX] [--line-color #RRGGBB] [--shade-color #RRGGBB] [--bands N] [--crease DEGREES] [--light-yaw DEGREES] [--light-pitch DEGREES] [--frame N]";

pub(super) fn camera_pose_options() -> Vec<Value> {
    let defaults = SculptRenderOptions::default();
    vec![
        json!({"name":"--projection","type":"enum","required":false,"values":["ortho","perspective"],"default":defaults.projection}),
        json!({"name":"--yaw","type":"number","unit":"degrees","required":false,"minimum":-36000,"maximum":36000,"default":defaults.yaw}),
        json!({"name":"--pitch","type":"number","unit":"degrees","required":false,"minimum":-90,"maximum":90,"default":defaults.pitch}),
        json!({"name":"--zoom","type":"number","required":false,"minimum":0.25,"maximum":12,"default":defaults.zoom}),
        json!({"name":"--target","type":"x,y,z","unit":"mesh-radii","required":false,"maximum_length":1,"default":"0,0,0"}),
        json!({"name":"--distance","type":"number","unit":"mesh-radii","required":false,"minimum":2.1,"maximum":32,"default":defaults.distance}),
        json!({"name":"--from","type":"x,y,z","unit":"scene-units","required":false,"requires":"--look-at","description":"The place of a perspective camera in the scene. A GLB model counts in metres. The camera can stand between the objects."}),
        json!({"name":"--look-at","type":"x,y,z","unit":"scene-units","required":false,"requires":"--from","description":"The place in the middle of the picture."}),
        json!({"name":"--fov","type":"number","unit":"degrees","required":false,"minimum":1,"maximum":150,"default":40,"requires":"--from and --look-at","description":"The angle that the height of the picture covers."}),
    ]
}

pub(super) fn camera_help() -> Value {
    json!({
        "commands":["read-cameras","fit-camera","add-camera","set-camera","copy-camera","rename-camera","remove-camera"],
        "render":"Choose a saved pose with render --camera NAME. Use one 3D view and leave individual camera options unset.",
        "coordinates":"Target is an offset from the mesh bounds center. Target and distance use the radius of the mesh bounds. Zoom controls framing in either projection. From, look-at and fov are the other way: they count in units of the scene, so the view stays when the scene grows, and another project can have the same view. A camera uses one of the two ways.",
        "keys":"set-camera NAME --frame N makes a key on the timeline. The camera moves in a line from key to key. Render the frames with --camera NAME.",
        "batch":{"op":"sculpt_camera","edit":{"action":"add","name":"Side","fields":{"projection":"ortho","yaw":90,"pitch":0}}}
    })
}

fn finite_number(name: &str, value: &str) -> Result<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("Expected a finite number for {name}"))
}

/// A camera counts in radii of the mesh or in units of the scene, never in both.
fn check_camera_kind(has: &dyn Fn(&str) -> bool, in_scene: bool) -> Result<()> {
    let radii = ["yaw", "pitch", "zoom", "target", "distance"];
    match radii.into_iter().find(|name| in_scene && has(name)) {
        Some(name) => Err(format!(
            "Use --{name} without --from, --look-at and --fov. They are two ways to place a camera."
        )),
        None => Ok(()),
    }
}

fn camera_point(name: &str, value: &str) -> Result<[f64; 3]> {
    let mut coordinates = value.split(',');
    let [Some(x), Some(y), Some(z), None] = std::array::from_fn(|_| coordinates.next()) else {
        return Err(format!("Sculpt camera {name} requires x,y,z"));
    };
    Ok([
        finite_number(&format!("{name} x"), x)?,
        finite_number(&format!("{name} y"), y)?,
        finite_number(&format!("{name} z"), z)?,
    ])
}

pub(super) fn edit_camera(verb: &str, args: &[String]) -> Result<Value> {
    let edit = match (verb, args) {
        ("remove-camera", [name]) => json!({"action":"remove","name":name}),
        ("rename-camera", [name, to]) => json!({"action":"rename","name":name,"to":to}),
        ("add-camera" | "set-camera", [name, args @ ..]) if args.len().is_multiple_of(2) => {
            let mut fields = json!({});
            let mut frame = Value::Null;
            for flag in args.chunks_exact(2) {
                let key = flag[0].strip_prefix("--").unwrap_or_default();
                if fields.get(key).is_some() {
                    return Err(format!("Repeated Sculpt camera option {}", flag[0]));
                }
                if let "from" | "look-at" | "fov" = key {
                    let key = key.replace('-', "_");
                    if fields["eye"].get(&key).is_some() {
                        return Err(format!("Repeated Sculpt camera option {}", flag[0]));
                    }
                    fields["eye"][&key] = match key.as_str() {
                        "fov" => json!(finite_number(&key, &flag[1])?),
                        _ => json!(camera_point(&key, &flag[1])?),
                    };
                    continue;
                }
                if key == "frame" && verb == "set-camera" && frame.is_null() {
                    let number: u32 = flag[1]
                        .parse()
                        .map_err(|_| "Expected a zero-based Sculpt timeline frame")?;
                    frame = json!(number);
                    continue;
                }
                fields[key] = match key {
                    "yaw" | "pitch" | "zoom" | "distance" => json!(finite_number(key, &flag[1])?),
                    "target" => json!(camera_point("target", &flag[1])?),
                    "projection" if matches!(flag[1].as_str(), "ortho" | "perspective") => {
                        json!(flag[1])
                    }
                    "projection" => {
                        return Err("Sculpt camera projection must be ortho or perspective".into());
                    }
                    _ => return Err(format!("Unknown Sculpt camera option {}", flag[0])),
                };
            }
            check_camera_kind(
                &|key| fields.get(key).is_some(),
                fields.get("eye").is_some(),
            )?;
            let action = if verb == "add-camera" { "add" } else { "set" };
            let mut edit = json!({"action":action,"name":name,"fields":fields});
            if !frame.is_null() {
                edit["frame"] = frame;
            }
            edit
        }
        _ => {
            return Err(format!(
                "Invalid Sculpt camera arguments. Run liris sculpt {verb} --help"
            ));
        }
    };
    Ok(json!({"op":"sculpt_camera","edit":edit}))
}

pub(super) fn material_preview_help() -> Value {
    json!({
        "material":"Deterministic studio lighting with physically based shading, using the saved base color, roughness and metallic maps.",
        "ink":"Flat bands of light with ink lines, like a comic. A line runs around each object, at each step in depth and at each sharp corner. The model needs no extra data. Set the look with --line-width, --line-color, --shade-color, --bands, --crease, --light-yaw and --light-pitch.",
        "roughness":"Unlit grayscale. Unpainted roughness defaults to 0.5.",
        "metallic":"Unlit grayscale. Unpainted metallic defaults to 0.",
        "scope":"Camera, projection and shared texture layer settings apply to these views."
    })
}

fn ink_option_help() -> [Value; 7] {
    let ink = SculptInk::default();
    [
        json!({"name":"--line-width","type":"number","unit":"pixels","required":false,"minimum":0,"maximum":64,"default":"shorter side / 400","requires":"--view ink"}),
        json!({"name":"--line-color","type":"hex-rgb","required":false,"default":ink.line_color,"requires":"--view ink"}),
        json!({"name":"--shade-color","type":"hex-rgb","required":false,"default":ink.shade_color,"requires":"--view ink","description":"Multiplies the color where the light does not reach."}),
        json!({"name":"--bands","type":"integer","required":false,"minimum":1,"maximum":8,"default":ink.bands,"requires":"--view ink","description":"Steps from light to dark. 1 is flat color."}),
        json!({"name":"--crease","type":"number","unit":"degrees","required":false,"minimum":0,"maximum":180,"default":ink.crease,"requires":"--view ink","description":"The angle from which a corner gets a line. 180 draws no corner."}),
        json!({"name":"--light-yaw","type":"number","unit":"degrees","required":false,"minimum":-36000,"maximum":36000,"default":ink.light_yaw,"requires":"--view ink","description":"The side that the light comes from, as the yaw of a camera there."}),
        json!({"name":"--light-pitch","type":"number","unit":"degrees","required":false,"minimum":-90,"maximum":90,"default":ink.light_pitch,"requires":"--view ink"}),
    ]
}

pub(super) fn render_option_help() -> Vec<Value> {
    let mut options = view_option_help();
    options.extend(ink_option_help());
    options
}

fn view_option_help() -> Vec<Value> {
    let defaults = SculptRenderOptions::default();
    let mut options = vec![
        json!({"name":"--view","type":"enum","required":false,"values":["shaded","color","wire","uv","material","ink","roughness","metallic"],"default":defaults.view}),
        json!({"name":"--camera","type":"exact-camera-name","required":false}),
        json!({"name":"--lighting","type":"sculpt-lighting-setup-id","required":false}),
        json!({"name":"--frame","type":"zero-based-timeline-frame","required":false}),
        json!({"name":"--width","type":"integer","required":false,"minimum":1,"maximum":SCULPT_PNG_MAX_DIMENSION,"default":defaults.width}),
        json!({"name":"--height","type":"integer","required":false,"minimum":1,"maximum":SCULPT_PNG_MAX_DIMENSION,"default":defaults.height}),
        json!({"name":"--background","type":"hex-rgb-or-transparent","required":false,"default":defaults.background}),
    ];
    options.extend(camera_pose_options());
    options
}

fn ink(options: &mut SculptRenderOptions) -> &mut SculptInk {
    options.ink.get_or_insert_default()
}

pub(super) fn render_options<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<SculptRenderOptions> {
    let mut options = SculptRenderOptions::default();
    let (mut from, mut look_at, mut fov) = (None, None, None);
    let mut seen = HashSet::new();
    for (key, value) in pairs {
        if !seen.insert(key) {
            return Err(format!("Repeated Sculpt render option {key}"));
        }
        match key {
            "width" | "height" => {
                let dimension = value
                    .parse::<u32>()
                    .ok()
                    .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                    .ok_or_else(|| format!("Expected an integer for {key}"))?;
                if key == "width" {
                    options.width = dimension;
                } else {
                    options.height = dimension;
                }
            }
            "yaw" => options.yaw = finite_number(key, value)?,
            "pitch" => options.pitch = finite_number(key, value)?,
            "zoom" => options.zoom = finite_number(key, value)?,
            "distance" => options.distance = finite_number(key, value)?,
            "target" => options.target = camera_point(key, value)?,
            "from" => from = Some(camera_point(key, value)?),
            "look-at" => look_at = Some(camera_point(key, value)?),
            "fov" => fov = Some(finite_number(key, value)?),
            "camera" => options.camera = Some(value.into()),
            "lighting" => options.lighting = Some(value.into()),
            "frame" => {
                options.frame = Some(
                    value
                        .parse()
                        .map_err(|_| "Expected a zero-based Sculpt timeline frame")?,
                )
            }
            "view" => options.view = value.into(),
            "line-width" => ink(&mut options).line_width = Some(finite_number(key, value)?),
            "line-color" => ink(&mut options).line_color = value.into(),
            "shade-color" => ink(&mut options).shade_color = value.into(),
            "bands" => {
                ink(&mut options).bands = value
                    .parse()
                    .map_err(|_| "Expected a whole number from 1 to 8 for bands")?;
            }
            "crease" => ink(&mut options).crease = finite_number(key, value)?,
            "light-yaw" => ink(&mut options).light_yaw = finite_number(key, value)?,
            "light-pitch" => ink(&mut options).light_pitch = finite_number(key, value)?,
            "projection" => options.projection = value.into(),
            "background" => options.background = value.into(),
            _ => return Err(format!("Unknown Sculpt render option {key}")),
        }
    }
    if from.is_some() || look_at.is_some() || fov.is_some() {
        check_camera_kind(&|key| seen.contains(key), true)?;
        let (Some(from), Some(look_at)) = (from, look_at) else {
            return Err("A camera in the scene needs both --from and --look-at".into());
        };
        let eye = json!({"from":from,"look_at":look_at});
        let mut eye: liris::SculptEye =
            serde_json::from_value(eye).map_err(|error| error.to_string())?;
        eye.fov = fov.unwrap_or(eye.fov);
        options.eye = Some(eye);
        if !seen.contains("projection") {
            options.projection = "perspective".into();
        }
    }
    if options.camera.is_some()
        && [
            "projection",
            "yaw",
            "pitch",
            "zoom",
            "target",
            "distance",
            "from",
            "look-at",
            "fov",
        ]
        .into_iter()
        .any(|flag| seen.contains(flag))
    {
        return Err("Choose a saved Sculpt camera or individual camera options".into());
    }
    options.validate()?;
    Ok(options)
}

pub(super) const FIT_SYNTAX: &str = "--if-revision N [--width N] [--height N] [--margin PX] [--object ID] [--frame N] [--camera NAME | --projection ortho|perspective --yaw DEGREES --pitch DEGREES --target X,Y,Z --distance RADII]";

pub(super) fn fit_option_help() -> Vec<Value> {
    let mut options = view_option_help();
    options.retain(|option| {
        !matches!(
            option["name"].as_str(),
            Some(
                "--view"
                    | "--lighting"
                    | "--background"
                    | "--zoom"
                    | "--from"
                    | "--look-at"
                    | "--fov"
            )
        )
    });
    options.extend([
        json!({"name":"--margin","type":"nonnegative-integer","unit":"pixels","required":false,"default":12}),
        json!({"name":"--object","type":"sculpt-object-id","required":false}),
    ]);
    options
}

pub(super) fn fit_camera_options<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(SculptRenderOptions, u32, Option<&'a str>)> {
    let mut render = Vec::new();
    let mut margin = None;
    let mut object = None;
    for (key, value) in pairs {
        match key {
            "margin" if margin.is_none() => {
                margin = Some(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                        .ok_or(
                            "Sculpt camera fit margin must be a nonnegative integer in pixels",
                        )?,
                );
            }
            "object" if object.is_none() && !value.is_empty() => object = Some(value),
            "width" | "height" | "projection" | "yaw" | "pitch" | "target" | "distance"
            | "frame" | "camera" => render.push((key, value)),
            _ => {
                return Err(format!(
                    "Invalid or repeated Sculpt camera fit option {key}"
                ));
            }
        }
    }
    Ok((render_options(render)?, margin.unwrap_or(12), object))
}

pub(super) fn fit_camera(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    if !args.len().is_multiple_of(2) {
        return Err("Expected a value for each Sculpt camera fit option".into());
    }
    let (options, margin, object) = fit_camera_options(args.chunks_exact(2).map(|pair| {
        (
            pair[0].strip_prefix("--").unwrap_or_default(),
            pair[1].as_str(),
        )
    }))?;
    let report = snapshot
        .document
        .fit_sculpt_camera(&options, margin, object)?;
    Ok(Some(json!({"revision":snapshot.revision,"fit":report})))
}

pub(super) fn render(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!(
            "Expected liris sculpt render PROJECT {RENDER_SYNTAX}"
        ));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each Sculpt render option".into());
    }
    let options = render_options(flags.chunks_exact(2).map(|pair| {
        (
            pair[0].strip_prefix("--").unwrap_or_default(),
            pair[1].as_str(),
        )
    }))?;
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.render_mesh_png(&options)?);
    }
    let (bytes, projection) = snapshot
        .write_mesh_png_with_projection(Path::new(target), &options)
        .map_err(|error| error.to_string())?;
    let mut report = json!({
        "revision":snapshot.revision,
        "output":target,
        "bytes":bytes,
        "width":options.width,
        "height":options.height,
        "view":options.view,
        "projection":projection
    });
    if let Some(frame) = options.frame {
        report["frame"] = json!(frame);
    }
    if let Some(lighting) = options.lighting {
        report["lighting"] = json!(lighting);
    }
    Ok(Some(report))
}

pub(super) const TEXTURE_SLOT: &str = "--material NAME --tile UDIM";

pub(super) fn texture_limits() -> Value {
    json!({
        "maximum_input_bytes": PNG_IMPORT_MAX_BYTES,
        "maximum_textures": SCULPT_TEXTURE_MAX_COUNT,
        "maximum_side": SCULPT_TEXTURE_MAX_DIMENSION,
        "maximum_total_decoded_pixels": SCULPT_TEXTURE_MAX_PIXELS,
        "minimum_tile": 1001,
        "maximum_tile": SCULPT_TEXTURE_MAX_TILE,
    })
}

pub(super) fn texture_tile(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|tile| {
            (1001..=SCULPT_TEXTURE_MAX_TILE).contains(tile)
                && value.bytes().all(|byte| byte.is_ascii_digit())
        })
        .ok_or_else(|| {
            format!("Expected an integer UDIM tile number from 1001 to {SCULPT_TEXTURE_MAX_TILE}")
        })
}

fn texture_slot(flags: &[String]) -> Result<(&str, u32)> {
    let [first, first_value, second, second_value] = flags else {
        return Err(format!("Expected {TEXTURE_SLOT}"));
    };
    let (material, tile) = match (first.as_str(), second.as_str()) {
        ("--material", "--tile") => (first_value, second_value),
        ("--tile", "--material") => (second_value, first_value),
        _ => return Err(format!("Expected {TEXTURE_SLOT}")),
    };
    validated_texture_slot(material, tile)
}

fn validated_texture_slot<'a>(material: &'a str, tile: &str) -> Result<(&'a str, u32)> {
    if !is_valid_sculpt_material_name(material) {
        return Err("Invalid Sculpt material name".into());
    }
    Ok((material, texture_tile(tile)?))
}

pub(super) fn texture_edit_help() -> Value {
    json!({
        "create_texture":{"op":"create_texture","material":"Stone","tile":1001,"width":64,"height":64,"background":"transparent"},
        "paint_texture":{"op":"paint_texture","material":"Stone","tile":1001,"points":[[12.5,20.5],[16.5,20.5,0.6]],"size":8,"color":"#cb8255","pressure":"both"},
        "coordinates":"Use source texture pixels with the origin at the top-left. Pixel centers are at half coordinates. Size is brush diameter in pixels, spacing is a fraction of diameter, and point pressure defaults to 1.",
        "behavior":"Create an unoccupied texture on an eligible UDIM tile. The default background is transparent. Paint or erase on the embedded base-color texture with linear-light sRGB blending and smooth brush edges. Other slots retain their textures."
    })
}

pub(super) fn edit_texture(verb: &str, args: &[String]) -> Result<Value> {
    if !args.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    let mut material = None;
    let mut tile = None;
    let mut fields = Vec::new();
    for pair in args.chunks_exact(2) {
        let (flag, value) = (pair[0].as_str(), pair[1].as_str());
        match flag {
            "--material" if material.is_none() => material = Some(value),
            "--tile" if tile.is_none() => tile = Some(value),
            "--material" | "--tile" => return Err(format!("Repeated {verb} option {flag}")),
            _ => fields.push((flag, value)),
        }
    }
    let (material, tile) = validated_texture_slot(
        material.ok_or("Expected --material NAME")?,
        tile.ok_or("Expected --tile UDIM")?,
    )?;
    let mut change = match verb {
        "paint-texture" | "paint-texture-mask" | "paint-texture-channel" => {
            texture_stroke(verb, fields)?
        }
        "create-texture" => create_texture_fields(fields)?,
        _ => texture_layer_fields(verb, fields)?,
    };
    change["material"] = json!(material);
    change["tile"] = json!(tile);
    Ok(change)
}

fn texture_stroke(verb: &str, fields: Vec<(&str, &str)>) -> Result<Value> {
    let mut brush = Vec::new();
    let mut options = json!({});
    for (flag, value) in fields {
        let (key, parsed) = match flag {
            "--layer" => ("layer", json!(value)),
            "--channel" if verb == "paint-texture-channel" => {
                ("channel", json!(texture_channel(value)?))
            }
            "--value" if verb != "paint-texture" => (
                "value",
                json!(
                    value
                        .parse::<f64>()
                        .ok()
                        .filter(|n| (0.0..=1.0).contains(n))
                        .ok_or("--value requires a number from 0 through 1")?
                ),
            ),
            _ => {
                brush.push((flag, value));
                continue;
            }
        };
        if options.get(key).is_some() {
            return Err(format!("Repeated {verb} option {flag}"));
        }
        options[key] = parsed;
    }
    if verb != "paint-texture" && options.get("layer").is_none() {
        return Err("Provide --layer ID".into());
    }
    let mut change = crate::photo::stamp_fields(verb, brush)?;
    if verb == "paint-texture-channel" {
        if options.get("channel").is_none() {
            return Err("Provide --channel roughness or metallic".into());
        }
        if options.get("value").is_none() && change["mode"] != "erase" {
            return Err("Provide --value for channel paint".into());
        }
    }
    change
        .as_object_mut()
        .unwrap()
        .append(options.as_object_mut().unwrap());
    Ok(change)
}

fn texture_layer_fields(verb: &str, fields: Vec<(&str, &str)>) -> Result<Value> {
    let mut change = json!({});
    for (flag, value) in fields {
        let parsed = match (verb, flag) {
            (_, "--layer") if verb != "flatten-texture" => json!(value),
            (
                "fill-texture-channel" | "remove-texture-channel" | "export-texture-channel",
                "--channel",
            ) => json!(texture_channel(value)?),
            ("fill-texture-channel", "--value") => json!(
                value
                    .parse::<f64>()
                    .ok()
                    .filter(|n| (0.0..=1.0).contains(n))
                    .ok_or("--value requires a number from 0 through 1")?
            ),
            ("add-texture-layer" | "set-texture-layer" | "duplicate-texture-layer", "--name")
            | ("add-texture-layer", "--background")
            | ("duplicate-texture-layer", "--new-layer") => json!(value),
            ("add-texture-mask" | "set-texture-mask", "--background")
                if matches!(value, "black" | "white") =>
            {
                json!(value)
            }
            ("copy-texture-mask", "--source-layer") => json!(value),
            ("copy-texture-mask" | "import-texture-mask", "--replace") => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--replace requires true or false")?
            ),
            ("set-texture-mask", "--enabled") => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--enabled requires true or false")?
            ),
            ("set-texture-layer", "--visible") => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--visible requires true or false")?
            ),
            ("set-texture-layer", "--opacity") => json!(
                value
                    .parse::<f64>()
                    .ok()
                    .filter(|n| (0.0..=1.0).contains(n))
                    .ok_or("--opacity requires a number from 0 through 1")?
            ),
            ("set-texture-layer", "--blend")
                if matches!(value, "normal" | "multiply" | "screen" | "add") =>
            {
                json!(value)
            }
            ("set-texture-layer", "--index") => json!(
                value
                    .parse::<u32>()
                    .map_err(|_| "Expected a zero-based layer index")?
            ),
            _ => return Err(format!("Unknown option or value {flag} for {verb}")),
        };
        let key = flag[2..].replace('-', "_");
        if change.get(&key).is_some() {
            return Err(format!("Repeated {verb} option {flag}"));
        }
        change[key] = parsed;
    }
    if verb.ends_with("-texture-channel") && change.get("channel").is_none() {
        return Err("Provide --channel roughness or metallic".into());
    }
    if verb == "fill-texture-channel" && change.get("value").is_none() {
        return Err("Provide --value for channel fill".into());
    }
    if !matches!(verb, "flatten-texture" | "export-texture-channel")
        && change.get("layer").is_none()
    {
        return Err("Provide --layer ID".into());
    }
    if verb == "duplicate-texture-layer" && change.get("new_layer").is_none() {
        return Err("Provide --new-layer NEW_ID".into());
    }
    if verb == "copy-texture-mask" && change.get("source_layer").is_none() {
        return Err("Provide --source-layer ID".into());
    }
    if verb == "add-texture-mask" && change.get("background").is_none() {
        return Err("Provide --background black or white".into());
    }
    if verb == "set-texture-mask"
        && change.get("enabled").is_none()
        && change.get("background").is_none()
    {
        return Err("Provide --enabled or --background".into());
    }
    if verb == "set-texture-layer" && change.as_object().is_some_and(|fields| fields.len() == 1) {
        return Err("Provide at least one texture layer setting".into());
    }
    Ok(change)
}

pub(super) fn texture_layer_help() -> Value {
    json!({
        "state":"sculpt.textures[].layers in bottom-to-top order",
        "limits":{"layers_per_tile":liris::SCULPT_TEXTURE_MAX_LAYERS,"id_ascii_bytes":64,"name_characters":128},
        "defaults":{"blend":"normal","visible":true,"opacity":1},
        "blends":["normal","multiply","screen","add"],
        "behavior":"Plain textures have an implicit base layer named Base. Use --layer for painting a layered texture. Hidden layers cannot be painted. Flatten saves the composite as a plain texture.",
        "add_texture_layer":{"op":"add_texture_layer","material":"Stone","tile":1001,"layer":"ink"},
        "set_texture_layer":{"op":"set_texture_layer","material":"Stone","tile":1001,"layer":"ink","opacity":0.5},
        "duplicate_texture_layer":{"op":"duplicate_texture_layer","material":"Stone","tile":1001,"layer":"ink","new_layer":"copy"},
        "remove_texture_layer":{"op":"remove_texture_layer","material":"Stone","tile":1001,"layer":"ink"},
        "flatten_texture":{"op":"flatten_texture","material":"Stone","tile":1001}
    })
}

fn create_texture_fields(fields: Vec<(&str, &str)>) -> Result<Value> {
    let mut change = json!({});
    for (flag, value) in fields {
        let parsed = match flag {
            "--width" | "--height" => {
                let side = value
                    .parse::<u32>()
                    .ok()
                    .filter(|side| {
                        value.bytes().all(|byte| byte.is_ascii_digit())
                            && (1..=SCULPT_TEXTURE_MAX_DIMENSION).contains(side)
                    })
                    .ok_or_else(|| {
                        format!("Expected {flag} from 1 to {SCULPT_TEXTURE_MAX_DIMENSION}")
                    })?;
                json!(side)
            }
            "--background" => json!(value),
            _ => return Err(format!("Unknown create-texture option {flag}")),
        };
        let key = &flag[2..];
        if change.get(key).is_some() {
            return Err(format!("Repeated create-texture option {flag}"));
        }
        change[key] = parsed;
    }
    if change.get("width").is_none() || change.get("height").is_none() {
        return Err("Create texture requires --width and --height".into());
    }
    Ok(change)
}

pub(super) fn set_texture(args: &[String]) -> Result<ProjectEdit> {
    let [source, flags @ ..] = args else {
        return Err(format!(
            "Expected liris sculpt set-texture PROJECT PNG|- {TEXTURE_SLOT}"
        ));
    };
    let (material, tile) = texture_slot(flags)?;
    let bytes = crate::photo::read_png(source)?;
    ProjectEdit::set_texture(&bytes, material, tile).map_err(|error| error.to_string())
}

pub(super) fn remove_texture(args: &[String]) -> Result<Value> {
    let (material, tile) = texture_slot(args)?;
    Ok(json!({"material":material,"tile":tile}))
}

pub(super) fn export_texture(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!(
            "Expected liris sculpt export-texture PROJECT PNG|- {TEXTURE_SLOT}"
        ));
    };
    let (material, tile) = texture_slot(flags)?;
    if target == "-" {
        return crate::write_binary_stdout(snapshot.document.texture_png(material, tile)?);
    }
    let bytes = snapshot
        .write_texture_png(Path::new(target), material, tile)
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({
        "revision":snapshot.revision,"output":target,"bytes":bytes,"material":material,"tile":tile
    })))
}

pub(super) fn texture_mask_help() -> Value {
    json!({
        "state":"sculpt.textures[].layers[].mask",
        "limits":{"layers_per_tile":liris::SCULPT_TEXTURE_MAX_LAYERS,"mask_pixels_count_against_texture_budget":true,"texture_pixel_budget":liris::SCULPT_TEXTURE_MAX_PIXELS},
        "behavior":"A texture layer has at most one editable mask. Painting adds a scalar amount of white. Erase removes coverage and exposes the background. Disabled masks and hidden layers cannot be painted.",
        "copy":"Copy from another layer of the same material and tile. The source and destination keep independent edits. Packed 16-bit values, coverage, background and enabled state are preserved. An existing destination mask requires --replace true and every copy requires --if-revision.",
        "bitmap_import":"Import a grayscale PNG matching the tile dimensions, up to 16 MiB. Alpha, transparency, animation and embedded color profiles are unsupported. Row order and 16-bit codes are preserved, and 8-bit codes are multiplied by 257. A replacement keeps the destination mask background and enabled state. Requires --if-revision and --replace true if occupied.",
        "inversion":"invert-texture-mask inverts painted values and the saved background in one edit. Clear removes coverage while keeping the saved background.",
        "invert_values":"invert-texture-mask-values requires --if-revision. Inverts the evaluated whole tile into fully covered 16-bit samples and retains the saved background and enabled state. Erase and Clear reveal the retained background. Changing the background will affect future erasing and clearing without recoloring the fully covered samples.",
        "export":"Exports the evaluated whole tile as 16-bit grayscale PNG, including outside UV coverage. Disabled masks cannot be exported.",
        "route":"GET [PROJECT_PREFIX]/texture-mask.png?revision=N&material=NAME&tile=UDIM&layer=ID",
        "paint_example":{"op":"paint_texture_mask","material":"Stone","tile":1001,"layer":"base","points":[[4.5,4.5]],"value":0.5}
    })
}

pub(super) fn export_texture_scalar(
    snapshot: &Snapshot,
    verb: &str,
    args: &[String],
) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected OUTPUT.png or - with material, tile and layer options".into());
    };
    let fields = edit_texture(verb, flags)?;
    let material = fields["material"].as_str().unwrap();
    let tile = fields["tile"].as_u64().unwrap() as u32;
    let layer = fields["layer"].as_str();
    let channel = fields["channel"].as_str();
    if target == "-" {
        let bytes = if let Some(channel) = channel {
            snapshot
                .document
                .texture_channel_png(material, tile, channel, layer)?
        } else {
            snapshot
                .document
                .texture_mask_png(material, tile, layer.unwrap())?
        };
        return crate::write_binary_stdout(&bytes);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("Expected a .png output path or - for stdout".into());
    }
    let bytes = if let Some(channel) = channel {
        snapshot.write_texture_channel_png(path, material, tile, channel, layer)
    } else {
        snapshot.write_texture_mask_png(path, material, tile, layer.unwrap())
    }
    .map_err(|error| error.to_string())?;
    let mut result = json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"material":material,"tile":tile});
    if let Some(layer) = layer {
        result["layer"] = json!(layer);
    }
    if let Some(channel) = channel {
        result["channel"] = json!(channel);
    }
    Ok(Some(result))
}

pub(crate) fn texture_channel(raw: &str) -> Result<&str> {
    match raw {
        "roughness" | "metallic" => Ok(raw),
        _ => Err("Expected channel roughness or metallic".into()),
    }
}

pub(super) fn texture_channel_help() -> Value {
    json!({
        "state":"sculpt.textures[].layers[].roughness and metallic",
        "behavior":"Paint independent linear scalar channels. Roughness defaults to 0.5 and metallic to 0. Fill replaces the channel with a value at full coverage. Erase requires an existing channel. Channels inherit layer opacity and blend unless overridden with edit-texture-channel-mix. Layer visibility, order and mask are shared. Flatten retains scalar composites. GLB interchange bakes scalar composites and restores them as editable base-layer channels. The material preview uses both channels, and the roughness and metallic views show each channel as unlit grayscale.",
        "route":"GET [PROJECT_PREFIX]/texture-channel.png?material=NAME&tile=UDIM&channel=NAME&revision=N[&layer=ID]",
        "export":"Exports a 16-bit grayscale composite. Specify a layer to export its scalar paint over the default, without layer properties.",
        "fill_texture_channel":{"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"roughness","value":0.3},
        "paint_texture_channel":{"op":"paint_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"metallic","points":[[4.5,4.5]],"value":0.75},
        "remove_texture_channel":{"op":"remove_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"roughness"}
    })
}

pub(super) fn texture_mask_example(verb: &str) -> Value {
    let mut example =
        json!({"op":verb.replace('-',"_"),"material":"Stone","tile":1001,"layer":"base"});
    match verb {
        "add-texture-mask" => example["background"] = json!("white"),
        "set-texture-mask" => example["enabled"] = json!(false),
        "copy-texture-mask" => example["source_layer"] = json!("ink"),
        "import-texture-mask" => example["image_data"] = json!("STANDARD_PADDED_BASE64_PNG"),
        "paint-texture-mask" => return texture_mask_help()["paint_example"].clone(),
        _ => {}
    }
    example
}

pub(super) const BAKE_SYNTAX: &str = "OUTPUT.png|- --material NAME --tile UDIM --map normal|detail-normal|world-normal|ambient-occlusion [--size N] [--rays N] [--distance N] [--frontal N] [--rear N]";

pub(super) fn bake_help() -> Value {
    json!({
        "route":"GET [PROJECT_PREFIX]/sculpt-bake.png?revision=N&material=NAME&tile=UDIM&map=normal|detail-normal|world-normal|ambient-occlusion[&size=N][&rays=N][&distance=N][&frontal=N][&rear=N]",
        "maps":{
            "detail-normal":"Project from the embedded high-detail OBJ and encode interpolated source normals in the evaluated target tangent frame.",
            "normal":"Geometric normals expressed in the interpolated tangent basis, with faceted detail on smooth meshes.",
            "world-normal":"Interpolated evaluated vertex normals in world coordinates.",
            "ambient-occlusion":"Cosine-weighted hemisphere rays against the full mesh. White is open, black is occluded."
        },
        "size":{"minimum":liris::SCULPT_BAKE_MIN_SIZE,"maximum":liris::SCULPT_BAKE_MAX_SIZE,"default":liris::SCULPT_BAKE_DEFAULT_SIZE},
        "ambient_occlusion":{"rays":{"minimum":1,"maximum":liris::SCULPT_BAKE_MAX_RAYS,"default":liris::SCULPT_BAKE_DEFAULT_RAYS},"distance":{"minimum_exclusive":0,"maximum":liris::SCULPT_BAKE_MAX_DISTANCE,"default":1,"unit":"longest evaluated mesh bounding-box side"},"maximum_covered_rays":liris::SCULPT_BAKE_RAY_BUDGET},
        "output":"Linear 16-bit PNG, RGB for normal maps and grayscale for ambient occlusion. Baking leaves the project unchanged. File output refuses existing destinations. No texture is needed.",
        "file_fields":["revision","output","bytes","width","height","material","tile","map"],
        "ao_file_fields":["rays","distance"],
        "detail_source_routes":{"set":"POST [PROJECT_PREFIX]/set-detail-source?revision=N&name=NAME with text/plain OBJ bytes","clear":"POST [PROJECT_PREFIX]/clear-detail-source?revision=N with an empty JSON object"},
        "detail_projection":{"distance_unit":"longest evaluated target bounding-box side","minimum":0,"maximum":4,"default":liris::SCULPT_BAKE_DETAIL_DEFAULT_DISTANCE,"frame":"Source vertices are in project space. Translate, rotate and scale the target before projecting if needed. Zero disables that side. An inward ray starts at the frontal bound and takes the first front-facing source hit up to the rear bound. Both bounds are inclusive. Equal-depth hits follow source triangle order. Misses write neutral tangent normals.","file_fields":["frontal","rear","coverage"],"source_verbs":DETAIL_VERBS}
    })
}

pub(crate) fn bake_options<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<liris::SculptBakeOptions> {
    let mut options = liris::SculptBakeOptions::default();
    let mut seen = HashSet::new();
    let integer = |key: &str, raw: &str| {
        raw.parse::<u32>()
            .ok()
            .filter(|_| raw.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| format!("Expected an integer for {key}"))
    };
    for (key, raw) in pairs {
        if !seen.insert(key) {
            return Err(format!("Repeated bake option {key}"));
        }
        match key {
            "material" => options.material = raw.into(),
            "tile" => options.tile = texture_tile(raw)?,
            "map" => options.map = liris::SculptBakeMap::parse(raw)?,
            "size" => options.size = integer(key, raw)?,
            "rays" => options.rays = integer(key, raw)?,
            "frontal" => {
                options.projection.frontal = raw
                    .parse()
                    .map_err(|_| "Expected a numeric frontal distance")?
            }
            "rear" => {
                options.projection.rear = raw
                    .parse()
                    .map_err(|_| "Expected a numeric rear distance")?
            }
            "distance" => {
                options.distance = raw
                    .parse::<f64>()
                    .map_err(|_| "Expected a numeric bake distance")?
            }
            _ => return Err(format!("Unknown bake option {key}")),
        }
    }
    if !["material", "tile", "map"]
        .iter()
        .all(|key| seen.contains(key))
    {
        return Err("Bake requires material, tile and map".into());
    }
    if !matches!(options.map, liris::SculptBakeMap::AmbientOcclusion)
        && (seen.contains("rays") || seen.contains("distance"))
    {
        return Err("Ray count and distance require ambient occlusion".into());
    }
    if options.map != liris::SculptBakeMap::DetailNormal
        && (seen.contains("frontal") || seen.contains("rear"))
    {
        return Err("Frontal and rear distances require detail-normal".into());
    }
    options.validate()?;
    Ok(options)
}

pub(super) fn bake(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!("Expected liris sculpt bake PROJECT {BAKE_SYNTAX}"));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each bake option".into());
    }
    let options = bake_options(flags.chunks_exact(2).map(|pair| {
        (
            pair[0].strip_prefix("--").unwrap_or_default(),
            pair[1].as_str(),
        )
    }))?;
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.bake_mesh_png(&options)?);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("Expected a .png output path or - for stdout".into());
    }
    let (bytes, coverage) = snapshot
        .write_mesh_bake_with_coverage(path, &options)
        .map_err(|error| error.to_string())?;
    let mut receipt = json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"width":options.size,"height":options.size,
        "material":options.material,"tile":options.tile,"map":options.map.as_str()});
    if matches!(options.map, liris::SculptBakeMap::AmbientOcclusion) {
        receipt["rays"] = json!(options.rays);
        receipt["distance"] = json!(options.distance);
    }
    if let Some(coverage) = coverage {
        receipt["frontal"] = json!(options.projection.frontal);
        receipt["rear"] = json!(options.projection.rear);
        receipt["coverage"] = json!(coverage);
    }
    Ok(Some(receipt))
}

pub(crate) struct MeshMapSlot<'a> {
    pub(crate) material: &'a str,
    pub(crate) tile: u32,
    pub(crate) map: liris::SculptMeshMap,
}

impl<'a> MeshMapSlot<'a> {
    pub(crate) fn parse(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Self> {
        let mut material = None;
        let mut tile = None;
        let mut map = None;
        for (key, value) in pairs {
            match key {
                "material" if material.is_none() => material = Some(value),
                "tile" if tile.is_none() => tile = Some(value),
                "map" if map.is_none() => map = Some(liris::SculptMeshMap::parse(value)?),
                _ => return Err(format!("Unknown or repeated mesh map option {key}")),
            }
        }
        let (material, tile) = validated_texture_slot(
            material.ok_or("Provide material NAME")?,
            tile.ok_or("Provide tile UDIM")?,
        )?;
        Ok(Self {
            material,
            tile,
            map: map.ok_or("Provide map normal or ambient-occlusion")?,
        })
    }

    fn flags(flags: &'a [String]) -> Result<Self> {
        if !flags.len().is_multiple_of(2) {
            return Err("Provide a value for each mesh map option".into());
        }
        Self::parse(flags.chunks_exact(2).map(|pair| {
            (
                pair[0].strip_prefix("--").unwrap_or_default(),
                pair[1].as_str(),
            )
        }))
    }
}

pub(super) fn mesh_map_help() -> Value {
    json!({
        "state":"sculpt.mesh_maps",
        "maps":["normal","ambient-occlusion"],
        "limits":{"maximum_side_pixels":liris::SCULPT_MESH_MAP_MAX_DIMENSION,"maximum_upload_bytes":liris::SCULPT_MESH_MAP_MAX_BYTES,"maximum_map_count":liris::SCULPT_MESH_MAP_MAX_COUNT,"texture_pixel_budget":liris::SCULPT_TEXTURE_MAX_PIXELS},
        "input":"Noninterlaced linear PNG without sRGB or color profiles. Tangent-space normals use RGB, ambient occlusion uses grayscale. Accepts 8- or 16-bit samples. World-normal bakes are standalone exports.",
        "behavior":"Assignment replaces the map of the same kind for this material and tile. Maps are independent of color texture layers and affect the Material view. GLB and OBJ exports omit these maps.",
        "output":"Exports stored samples as linear 16-bit PNG. File output refuses existing destinations.",
        "upload":"POST [PROJECT_PREFIX]/set-mesh-map?revision=N&material=NAME&tile=UDIM&map=MAP",
        "download":"GET [PROJECT_PREFIX]/mesh-map.png?revision=N&material=NAME&tile=UDIM&map=MAP",
        "batch_example":[{"op":"remove_mesh_map","material":"Stone","tile":1001,"map":"normal"}]
    })
}

pub(super) fn set_mesh_map(args: &[String]) -> Result<ProjectEdit> {
    let [source, flags @ ..] = args else {
        return Err("Provide a mesh map PNG input or - for stdin".into());
    };
    let slot = MeshMapSlot::flags(flags)?;
    let bytes = crate::read_source(source, liris::SCULPT_MESH_MAP_MAX_BYTES, "mesh map PNG")?;
    ProjectEdit::set_mesh_map(&bytes, slot.material, slot.tile, slot.map)
        .map_err(|error| error.to_string())
}

pub(super) fn remove_mesh_map(args: &[String]) -> Result<Value> {
    let slot = MeshMapSlot::flags(args)?;
    Ok(json!({"material":slot.material,"tile":slot.tile,"map":slot.map.as_str()}))
}

pub(super) fn export_mesh_map(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Provide a mesh map PNG output or - for stdout".into());
    };
    let slot = MeshMapSlot::flags(flags)?;
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.mesh_map_png(
            slot.material,
            slot.tile,
            slot.map,
        )?);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("Expected a .png output path or - for stdout".into());
    }
    let bytes = snapshot
        .write_mesh_map_png(path, slot.material, slot.tile, slot.map)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"material":slot.material,"tile":slot.tile,"map":slot.map.as_str()}),
    ))
}

pub(super) const DETAIL_VERBS: &[&str] = &[
    "read-detail-source",
    "set-detail-source",
    "clear-detail-source",
];

pub(super) fn describe_detail(verb: &str) -> Option<Value> {
    use crate::{argument, option};
    let mut args = vec![argument("file", "project-file", true)];
    let mut options = vec![option(
        "if-revision",
        "nonnegative-integer",
        verb != "read-detail-source",
    )];
    let (usage, example) = match verb {
        "read-detail-source" => ("FILE [--if-revision N]", "field.json"),
        "set-detail-source" => {
            args.push(argument("input", "obj-file-or-stdin", true));
            options.push(option("name", "display-name", true));
            (
                "FILE SOURCE.obj|- --name TEXT --if-revision N",
                "field.json detail.obj --name Detail --if-revision 2",
            )
        }
        "clear-detail-source" => ("FILE --if-revision N", "field.json --if-revision 3"),
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} {usage}"),
        "arguments":args,"options":options,"examples":[format!("liris sculpt {verb} {example}")],
        "source":"The embedded OBJ supplies detail geometry in project coordinates. Its display name cannot be a path. Undo restores a replaced or removed source. Applied maps and the target mesh stay independent.",
    }))
}

pub(super) fn run_detail(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let setting = verb == "set-detail-source";
    let count = if setting { 2 } else { 1 };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Run liris sculpt describe {verb} for expected arguments."
        ));
    }
    let (mut name, mut revision) = (None, None);
    for pairs in args[count..].chunks_exact(2) {
        let [key, value] = [&pairs[0], &pairs[1]];
        match key.as_str() {
            "--name" if setting && name.is_none() => name = Some(value.as_str()),
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            _ => return Err(format!("Unexpected or repeated option {key}")),
        }
    }
    let project = ProjectFile::new(&args[0]);
    let snapshot = if verb == "read-detail-source" {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(liris::ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        snapshot
    } else {
        let revision = revision.ok_or("Detail source edits require --if-revision N")?;
        let edit = if setting {
            let name = name.ok_or("Give the local detail source a display name with --name")?;
            let bytes = crate::read_source(&args[1], OBJ_IMPORT_MAX_BYTES, "detail OBJ")?;
            ProjectEdit::sculpt_detail_source(&bytes, name).map_err(|error| error.to_string())?
        } else {
            ProjectEdit::SculptDetailSource(None)
        };
        project
            .update(Some(revision), edit)
            .map_err(|error| error.to_string())?
    };
    Ok(Some(
        json!({"revision":snapshot.revision,"source":snapshot.document.sculpt_detail_source()}),
    ))
}
