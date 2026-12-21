use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

pub(crate) const VERBS: &[&str] = &[
    "read-scene-camera",
    "add-scene-camera",
    "set-scene-camera",
    "remove-scene-camera",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let (suffix, example) = match verb {
        "read-scene-camera" => {
            options.push(option("frame", "zero-based-global-frame", false));
            ("[--frame FRAME]", "--frame 6")
        }
        "add-scene-camera" => ("", ""),
        "set-scene-camera" => {
            options.extend([
                option("frame", "zero-based-global-frame", true),
                option("x", "stage-pixels", true),
                option("y", "stage-pixels", true),
                option("zoom", "percent-from-5-to-2000", true),
                option("interpolation", "linear|hold", false),
            ]);
            (
                "--frame FRAME --x X --y Y --zoom PERCENT [--interpolation linear|hold]",
                "--frame 6 --x 48 --y 32 --zoom 175",
            )
        }
        "remove-scene-camera" => {
            options.push(option("frame", "zero-based-global-frame", false));
            ("[--frame FRAME]", "--frame 6")
        }
        _ => return None,
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris draw {verb} PROJECT --if-revision N {suffix}").trim(),
        "arguments":[argument("project","project-file",true)],
        "options":options,
        "examples":[format!("liris draw {verb} shot.json --if-revision 3 {example}").trim()],
        "requires_revision":true,
        "scope":"Whole-stage 2D framing on the shared timeline. Camera keys are at global frames and hold beyond their endpoints. A scene move or resize leaves the camera clock intact. Pan sets the stage center in artwork coordinates. Zoom is a percentage. Rotation, tint, per-layer depth and multiple artboards are unsupported.",
        "render":"Use draw render --frame or a rendered frame range for the camera output. Untimed drawing exports use the editable unframed stage.",
        "remove":"Use --frame to remove just one key. Without it the entire whole-stage camera is removed as one undoable edit.",
        "batch_example":{"op":"edit_motion","edit":{"kind":"set_stage_camera","frame":6,"x":48,"y":32,"zoom":175,"interpolation":"linear"}}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let Some((path, pairs)) = args.split_first() else {
        return Err("Provide a project and --if-revision".into());
    };
    if !pairs.len().is_multiple_of(2) {
        return Err("Expected named scene camera option and value pairs".into());
    }
    let mut fields = BTreeMap::new();
    for item in pairs.chunks_exact(2) {
        if fields.insert(item[0].as_str(), item[1].as_str()).is_some() {
            return Err("Repeated scene camera option".into());
        }
    }
    let revision = fields
        .remove("--if-revision")
        .ok_or("Provide --if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let frame = if verb != "add-scene-camera" {
        fields
            .remove("--frame")
            .map(crate::video::frame_number)
            .transpose()?
    } else {
        None
    };
    let project = ProjectFile::new(path);
    let edit = match verb {
        "read-scene-camera" => None,
        "add-scene-camera" => Some(json!({"kind":"add_stage_camera"})),
        "set-scene-camera" => {
            let frame = frame.ok_or("Provide the global --frame")?;
            let mut value = |field| {
                finite_number(
                    fields.remove(field).ok_or("Provide --x, --y and --zoom")?,
                    field,
                )
            };
            let (x, y, zoom) = (value("--x")?, value("--y")?, value("--zoom")?);
            Some(
                json!({"kind":"set_stage_camera","frame":frame,"x":x,"y":y,"zoom":zoom,
                "interpolation":fields.remove("--interpolation").unwrap_or("linear")}),
            )
        }
        "remove-scene-camera" => Some(json!({"kind":"remove_stage_camera","frame":frame})),
        _ => unreachable!(),
    };
    if !fields.is_empty() {
        return Err("Unexpected scene camera option".into());
    }
    let saved = if let Some(edit) = edit {
        let batch = EditBatch::try_from(vec![json!({"op":"edit_motion","edit":edit})])
            .map_err(|e| e.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|e| e.to_string())?
    } else {
        let snapshot = project.read().map_err(|e| e.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        snapshot
    };
    Ok(Some(
        json!({"revision":saved.revision,"stage_camera":saved.document.read_draw_camera(frame.unwrap_or(0))?}),
    ))
}
