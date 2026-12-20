use std::io::{self, Read};

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const PREVIEW: &str = "preview-texture-stack";
const EDIT: &str = "edit-texture-stack";
pub(crate) const VERBS: &[&str] = &[PREVIEW, EDIT];
pub(crate) const MAX_BYTES: usize = 8192;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb, "syntax":format!("liris sculpt {verb} PROJECT --spec JSON|- --if-revision N"),
        "arguments":[argument("file", "project-file", true)],
        "options":[option("spec","texture-stack-edit-json-or-stdin",true),
            option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris sculpt {verb} mesh.json --spec '{{\"material\":\"Stone\",\"tile\":1001,\"layers\":[\"ink\",\"shade\"],\"action\":{{\"kind\":\"visibility\",\"visible\":false}}}}' --if-revision 3")],
        "actions":[
            {"kind":"visibility","visible":false},
            {"kind":"move","index":2},
            {"kind":"duplicate","new_ids":["ink-copy","shade-copy"]},
            {"kind":"remove"}
        ],
        "scope":{
            "selection":"Explicit unique existing layer IDs within one material and tile. Selection itself is transient.",
            "move":"A contiguous block goes to its zero-based final bottom-to-top index. Relative order is retained.",
            "duplicate":"Copies are inserted as a block above the highest selected layer. Pair new_ids by position with the layers request.",
            "limits":"At most 16 layers. Retain at least one. Existing texture pixel/work, masks, channels and editable decal constraints apply."
        }
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, spec_flag, spec, revision_flag, revision] = args else {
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
        .map_err(|_| "Invalid texture stack revision")?;
    let mut stdin = Vec::new();
    let bytes = if spec == "-" {
        io::stdin()
            .lock()
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut stdin)
            .map_err(|error| format!("Cannot read texture stack request: {error}"))?;
        stdin.as_slice()
    } else {
        spec.as_bytes()
    };
    if bytes.len() > MAX_BYTES {
        return Err("Texture stack request exceeds 8 KiB".into());
    }
    let spec: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid texture stack request: {error}"))?;
    let project = ProjectFile::new(project);
    if verb == PREVIEW {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let mut plan = snapshot.document.preview_texture_stack(&spec)?;
        plan["revision"] = json!(revision);
        return Ok(Some(plan));
    }
    let material = spec["material"]
        .as_str()
        .ok_or("Expected a texture material")?;
    let tile = spec["tile"]
        .as_u64()
        .and_then(|tile| u32::try_from(tile).ok())
        .ok_or("Expected a texture UDIM tile")?;
    let batch = EditBatch::try_from(vec![json!({"op":"edit_texture_stack", "edit":spec})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let mut result = saved.document.texture_stack_state(material, tile)?;
    result["revision"] = json!(saved.revision);
    Ok(Some(result))
}
