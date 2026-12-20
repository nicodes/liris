use base64::{Engine as _, engine::general_purpose::STANDARD};
use liris::{EditBatch, PNG_IMPORT_MAX_BYTES, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, read_source};

pub(crate) fn run(project: &ProjectFile, args: &[String], revision: Option<u64>) -> Result<Value> {
    let expected = revision.ok_or("import-texture-mask requires --if-revision")?;
    let (source, flags) = args
        .split_first()
        .ok_or("Provide a mask PNG path or - for stdin")?;
    let mut change = super::edit_texture("import-texture-mask", flags)?;
    let current = project.read().map_err(|error| error.to_string())?.revision;
    if expected != current {
        return Err(ProjectError::Conflict {
            current_revision: current,
        }
        .to_string());
    }
    change["op"] = json!("import_texture_mask");
    change["image_data"] =
        json!(STANDARD.encode(read_source(source, PNG_IMPORT_MAX_BYTES, "mask PNG")?));
    let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(expected), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(json!({"action":"import-texture-mask","revision":saved.revision}))
}
