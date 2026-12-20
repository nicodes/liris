use std::io::{self, Read};

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

const READ: &str = "read-texture-channel-mix";
const PREVIEW: &str = "preview-texture-channel-mix";
const EDIT: &str = "edit-texture-channel-mix";
pub(crate) const VERBS: &[&str] = &[READ, PREVIEW, EDIT];
pub(crate) const MAX_BYTES: usize = 8192;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    pub(crate) material: String,
    pub(crate) tile: u32,
    pub(crate) layer: String,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let options = if verb == READ {
        r#"{"material":"Stone","tile":1001,"layer":"ink"}"#
    } else {
        r#"{"material":"Stone","tile":1001,"layer":"ink","channels":{"base-color":{"kind":"set","opacity":0.25,"blend":"multiply"}}}"#
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT --spec JSON|- --if-revision N"),
        "arguments":[argument("file","project-file",true)],
        "options":[option("spec","texture-channel-mix-json-or-stdin",true), option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris sculpt {verb} mesh.json --spec '{options}' --if-revision 3")],
        "scope":{
            "channels":["base-color","roughness","metallic"],"blends":["normal","multiply","screen","add"],
            "changes":[{"kind":"set","opacity":0.25,"blend":"multiply"},{"kind":"clear"},{"kind":"inherit_opacity"},{"kind":"inherit_blend"}],
            "behavior":"Opacity is 0–1. Omitted fields in set retain their prior overrides. Inherited settings use the layer defaults. Scalar overrides require that plane. Hidden layers, source alpha and the shared mask still gate each channel. Raw layer exports retain original data."
        }
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, spec_flag, spec, revision_flag, revision] = args else {
        return Err(format!(
            "Expected liris sculpt {verb} PROJECT --spec JSON|- --if-revision N"
        ));
    };
    if spec_flag != "--spec" || revision_flag != "--if-revision" {
        return Err(format!(
            "Expected --spec and --if-revision. Run liris sculpt describe {verb}"
        ));
    }
    let revision: u64 = revision
        .parse()
        .map_err(|_| "Invalid texture channel mix revision")?;
    let mut stdin = Vec::new();
    let bytes = if spec == "-" {
        io::stdin()
            .lock()
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut stdin)
            .map_err(|error| format!("Cannot read texture channel mix request: {error}"))?;
        stdin.as_slice()
    } else {
        spec.as_bytes()
    };
    if bytes.len() > MAX_BYTES {
        return Err("Texture channel mix request exceeds 8 KiB".into());
    }
    let spec: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid texture channel mix request: {error}"))?;
    let path = ProjectFile::new(path);
    if verb == EDIT {
        let material = spec["material"].as_str().ok_or("Expected a material")?;
        let tile = spec["tile"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or("Expected a UDIM tile")?;
        let layer = spec["layer"]
            .as_str()
            .ok_or("Expected a texture layer ID")?;
        let batch = EditBatch::try_from(vec![json!({"op":"edit_texture_channel_mix","edit":spec})])
            .map_err(|error| error.to_string())?;
        let saved = path
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        let mut report = saved.document.texture_channel_mix(material, tile, layer)?;
        report["revision"] = json!(saved.revision);
        return Ok(Some(report));
    }
    let snapshot = path.read().map_err(|error| error.to_string())?;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = if verb == READ {
        let target: Target = serde_json::from_value(spec).map_err(|error| error.to_string())?;
        snapshot
            .document
            .texture_channel_mix(&target.material, target.tile, &target.layer)?
    } else {
        snapshot.document.preview_texture_channel_mix(&spec)?
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
