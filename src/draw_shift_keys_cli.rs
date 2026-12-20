use liris::{DrawKeyShift, EditBatch, MAX_SHIFT_DRAW_KEYS, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-shift-keys", "shift-keys"];
pub(crate) const MAX_REQUEST_BYTES: usize = 40 * 1024;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let edit = json!({"id":"needle","by":5,"keys":[
        {"frame":3,"property":"x"},{"frame":3,"property":"rotation"}
    ]});
    let mut batch = edit.clone();
    batch["op"] = json!("shift_draw_keys");
    Some(json!({
        "verb":verb,
        "syntax":"PROJECT EDIT_JSON|- [--scene ID] --if-revision N",
        "arguments":[argument("project","project-file",true),argument("edit","draw-key-shift-json-or-stdin",true)],
        "options":[option("scene","owned-draw-scene-id",false),option("if-revision","nonnegative-integer",true)],
        "requires_revision":true,
        "behavior":if verb=="preview-shift-keys" {
            "Preview a signed shift of selected key channels on one layer. A common delta stops at the first stationary key on the same channel or the timeline boundary. A scene uses its local clock."
        } else {
            "Move the selected channel values and outgoing easing together as one edit. A zero accepted shift does not save."
        },
        "properties":["x","y","opacity","rotation","scale_x","scale_y","anchor_x","anchor_y","shape"],
        "limit":MAX_SHIFT_DRAW_KEYS,
        "batch_example":[batch],
        "examples":[format!("liris draw {verb} story.json '{edit}' --scene dial --if-revision 4")],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, input, flags @ ..] = args else {
        return Err("Expected PROJECT EDIT_JSON|- [--scene ID] --if-revision N".into());
    };
    let mut pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Draw key shift options require flag and value pairs".into());
    }
    let (mut scene, mut revision) = (None, None);
    for pair in &mut pairs {
        match pair[0].as_str() {
            "--scene" if scene.is_none() => scene = Some(pair[1].as_str()),
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            _ => {
                return Err(format!(
                    "Unknown or repeated Draw key shift option {}",
                    pair[0]
                ));
            }
        }
    }
    let revision = revision.ok_or("Draw key shifts require --if-revision")?;
    let raw = if input == "-" {
        use std::io::Read;
        let mut raw = Vec::new();
        std::io::stdin()
            .lock()
            .take((MAX_REQUEST_BYTES + 1) as u64)
            .read_to_end(&mut raw)
            .map_err(|err| err.to_string())?;
        raw
    } else {
        input.as_bytes().to_vec()
    };
    if raw.len() > MAX_REQUEST_BYTES {
        return Err("Draw key shift exceeds the 40 KiB JSON limit".into());
    }
    let edit: DrawKeyShift =
        serde_json::from_slice(&raw).map_err(|err| format!("Invalid Draw key shift: {err}"))?;
    let project = ProjectFile::new(path);
    let before = project.read().map_err(|err| err.to_string())?;
    if before.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let plan = before.document.preview_draw_key_shift(scene, &edit)?;
    if verb == "preview-shift-keys" {
        return Ok(Some(json!({"revision":revision,"plan":plan})));
    }
    let mut change = serde_json::to_value(edit).map_err(|err| err.to_string())?;
    change["op"] = json!("shift_draw_keys");
    let change = match scene {
        Some(id) => {
            json!({"op":"edit_draw_scene","edit":{"action":"edit","id":id,"changes":[change]}})
        }
        None => change,
    };
    let batch = EditBatch::try_from(vec![change]).map_err(|err| err.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|err| err.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"previous_revision":revision,"plan":plan}),
    ))
}
