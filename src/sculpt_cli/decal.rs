use std::{fs::File, io::Read, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    DECAL_SOURCE_MAX_BYTES, EditBatch, ProjectEdit, ProjectError, ProjectFile, SculptRenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-texture-decals",
    "preview-texture-decal",
    "edit-texture-decal",
];

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum View {
    #[default]
    Uv,
    Model,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StudioPreview {
    pub(crate) edit: Value,
    #[serde(default)]
    pub(crate) view: View,
}

const SPEC: &str = r#"{"action":"add","material":"Enamel","tile":1001,"layer":"mark","projector":{"center":[0,0,0],"normal":[0,0,1],"up":[0,1,0],"size":[0.8,0.5],"roll":0,"depth":0.15}}"#;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut options = vec![option(
        "if-revision",
        "nonnegative-integer",
        verb != "read-texture-decals",
    )];
    if verb == "edit-texture-decal" {
        options.push(option(
            "expect-source-sha256",
            "reviewed-source-sha256",
            false,
        ));
    }
    let (flags, examples) = match verb {
        "read-texture-decals" => (
            "[--if-revision N]",
            vec!["liris sculpt read-texture-decals panel.json --if-revision 2".into()],
        ),
        "preview-texture-decal" => {
            options.extend([option("spec", "decal-edit-json", true), option("source", "local-png-file", false),
                option("output", "new-png-file-or-stdout", true), json!({"name":"--view","type":"enum","values":["uv","model"],"default":"uv","required":false})]);
            (
                "--spec JSON [--source PNG] --output PNG|- [--view uv|model] --if-revision N",
                vec![
                    format!(
                        "liris sculpt preview-texture-decal panel.json --spec '{SPEC}' --source mark.png --output review.png --if-revision 1"
                    ),
                    format!(
                        "liris sculpt preview-texture-decal panel.json --spec '{SPEC}' --source mark.png --view model --output - --if-revision 1 > model.png"
                    ),
                ],
            )
        }
        "edit-texture-decal" => {
            options.extend([
                option("spec", "decal-edit-json", true),
                option("source", "local-png-file", false),
            ]);
            ("--spec JSON [--source PNG] [--expect-source-sha256 HASH] --if-revision N", vec![
                format!("liris sculpt edit-texture-decal panel.json --spec '{SPEC}' --source mark.png --if-revision 1"),
                r#"liris sculpt edit-texture-decal panel.json --spec '{"action":"remove","material":"Enamel","tile":1001,"layer":"mark"}' --if-revision 2"#.into(),
            ])
        }
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT {flags}"),"examples":examples,
        "example_context":"Use a static base mesh with an Enamel texture on tile 1001; mark.png is your local PNG. Apply the same reviewed edit and revision to commit.",
        "arguments":[argument("project","project-file",true)],"options":options,
        "operations":["add","set","remove"],
        "scope":"An editable planar PNG projector on one existing base-color UV slot of the active base mesh. Center, normal, up, size, roll (degrees) and the full thickness of the centered depth slab use base-mesh coordinates. Front-facing sample centers in the slab can receive the image. There is no occlusion test, so restrict depth to the intended surface. Overlapping affected UVs are rejected. Mesh and UV replacements, modifiers and rigging require removing or flattening the decal first.",
        "output":"UV preview is the full composited tile with alpha. Model preview uses native Color rendering. The existing GLB exporter bakes the composite through its material atlas and fallback color; it does not transfer the projector or retain transparent texels as a new glTF material mode. Raw PNG stdout uses --output -. A file preview reports source_sha256 for a supplied PNG. To require the same input bytes at apply time, use --expect-source-sha256 with that value. Neither preview saves the draft."
    }))
}

pub(crate) fn preview(
    file: &ProjectFile,
    expected: u64,
    spec: Value,
    view: View,
) -> std::result::Result<(Vec<u8>, Value), ProjectError> {
    let snapshot = file.read()?;
    if expected != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    let (draft, material, tile, report) = snapshot
        .document
        .preview_sculpt_texture_decal(spec)
        .map_err(ProjectError::InvalidEdit)?;
    let png = match view {
        View::Uv => draft.texture_png(&material, tile).map(<[u8]>::to_vec),
        View::Model => draft.render_mesh_png(&SculptRenderOptions {
            width: 512,
            height: 384,
            view: "color".into(),
            ..Default::default()
        }),
    }
    .map_err(ProjectError::InvalidEdit)?;
    let current = file.read()?.revision;
    if current != expected {
        return Err(ProjectError::Conflict {
            current_revision: current,
        });
    }
    let info = json!({"revision":expected,"material":material,"tile":tile,"view":view,
                      "coverage":report,"format":"png","bytes":png.len()});
    Ok((png, info))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid decal arguments. Run liris sculpt describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut seen = std::collections::BTreeSet::new();
    let (mut expected, mut spec, mut output, mut source) = (None, None, None, None);
    let mut view = View::Uv;
    let mut expect_source = None;
    for pair in flags.chunks_exact(2) {
        let (flag, value) = (pair[0].as_str(), pair[1].as_str());
        if !seen.insert(flag) {
            return Err(format!("Repeated decal option {flag}"));
        }
        match flag {
            "--if-revision" => {
                expected = Some(value.parse().map_err(|_| "Invalid decal revision")?)
            }
            "--spec" if verb != "read-texture-decals" => {
                spec = Some(
                    serde_json::from_str::<Value>(value).map_err(|_| "Invalid decal JSON spec")?,
                )
            }
            "--source" if verb != "read-texture-decals" => source = Some(value),
            "--expect-source-sha256" if verb == "edit-texture-decal" => expect_source = Some(value),
            "--output" if verb == "preview-texture-decal" => output = Some(value),
            "--view" if verb == "preview-texture-decal" => {
                view = match value {
                    "uv" => View::Uv,
                    "model" => View::Model,
                    _ => return Err("--view requires uv or model".into()),
                }
            }
            _ => return Err(invalid()),
        }
    }
    let file = ProjectFile::new(path);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if let Some(revision) = expected
        && revision != snapshot.revision
    {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "read-texture-decals" {
        let mut state = snapshot.document.sculpt_texture_decals()?;
        state["revision"] = json!(snapshot.revision);
        return Ok(Some(state));
    }
    let revision = expected.ok_or("Decal edits and previews require --if-revision")?;
    let mut spec = spec.ok_or_else(invalid)?;
    let fields = spec
        .as_object_mut()
        .ok_or("Decal spec must be a JSON object")?;
    if fields.contains_key("source_png") {
        return Err("Supply a local decal PNG with --source".into());
    }
    if expect_source.is_some() && source.is_none() {
        return Err("--expect-source-sha256 requires --source".into());
    }
    let mut source_sha256 = None;
    if let Some(path) = source {
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|error| error.to_string())?
            .take(DECAL_SOURCE_MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > DECAL_SOURCE_MAX_BYTES {
            return Err("Decal PNG exceeds 8 MiB".into());
        }
        let fingerprint = format!("{:x}", Sha256::digest(&bytes));
        if expect_source.is_some_and(|expected| expected != fingerprint) {
            return Err("The selected decal PNG changed since preview".into());
        }
        source_sha256 = Some(fingerprint);
        fields.insert("source_png".into(), json!(STANDARD.encode(bytes)));
    }
    if verb == "preview-texture-decal" {
        let output = output.ok_or_else(invalid)?;
        let (png, mut info) =
            preview(&file, revision, spec, view).map_err(|err| err.to_string())?;
        if output == "-" {
            return crate::write_binary_stdout(&png);
        }
        crate::jpeg_cli::check_extension(output, false)?;
        snapshot
            .write_sculpt_decal_preview(Path::new(output), &png)
            .map_err(|error| error.to_string())?;
        info["output"] = json!(output);
        if let Some(hash) = source_sha256 {
            info["source_sha256"] = json!(hash);
        }
        return Ok(Some(info));
    }
    let change = json!({"op":"edit_texture_decal","edit":spec});
    let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
    let snapshot = file
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let mut state = snapshot.document.sculpt_texture_decals()?;
    state["revision"] = json!(snapshot.revision);
    Ok(Some(state))
}
