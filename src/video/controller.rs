use liris::{
    EditBatch, MAX_CONTROLLER_COORDINATE, MAX_CONTROLLER_KEYS, MAX_CONTROLLER_LINKS,
    MAX_MOTION_CONTROLLERS, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-motion-controllers", "edit-motion-controller"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let read = match verb {
        "read-motion-controllers" => true,
        "edit-motion-controller" => false,
        _ => return None,
    };
    let syntax = if read {
        "liris video read-motion-controllers PROJECT [--frame FRAME] [--if-revision N]"
    } else {
        "liris video edit-motion-controller PROJECT EDIT_JSON --if-revision N"
    };
    let add = json!({"kind":"add","id":"badge-slide"});
    let key = json!({"kind":"set_key","id":"badge-slide","key":{"frame":6,"position":[30,0],"interpolation":"linear"}});
    let attach = json!({"kind":"attach","id":"badge-slide","layer":"badge","frame":6});
    Some(json!({
        "verb":verb,"syntax":syntax,
        "arguments":if read {vec![argument("project","project-file",true)]}
            else {vec![argument("project","project-file",true),argument("edit","controller-edit-json",true)]},
        "options":if read {vec![option("frame","zero-based-frame",false),option("if-revision","nonnegative-integer",false)]}
            else {vec![option("if-revision","nonnegative-integer",true)]},
        "examples":if read {vec!["liris video read-motion-controllers cut.json --frame 6".to_string()]}
            else {vec![format!("liris video {verb} cut.json '{add}' --if-revision 1"),
                       format!("liris video {verb} cut.json '{key}' --if-revision 2"),
                       format!("liris video {verb} cut.json '{attach}' --if-revision 3")]},
        "edits":[add,key,attach,
            {"kind":"detach","layer":"badge","frame":6},
            {"kind":"remove_key","id":"badge-slide","frame":6},
            {"kind":"remove","id":"badge-slide"}],
        "behavior":"Controller tracks are invisible and have X/Y keys in composition pixels. Their translation is independent of the child layer's own keys. Attach preserves placement at the specified frame. Detach retains that frame's offset as a constant change to the child’s position and keys, so motion at other frames can change.",
        "timing":"Controller keys use the project clock and hold their first and last value. Linear and hold interpolation are supported. Editing a controller can change the child at its original attachment frame.",
        "scope":"One controller per ungrouped 2D picture layer. Detach before adding depth, motion paths, rotation, scale, or other coordinate transforms. Controller IDs and picture layer IDs occupy separate namespaces. Controllers cannot be children.",
        "limits":{"controller_count":MAX_MOTION_CONTROLLERS,"keys_per_controller":MAX_CONTROLLER_KEYS,"links":MAX_CONTROLLER_LINKS,"coordinate_magnitude_px":MAX_CONTROLLER_COORDINATE},
        "exchange":"Native projects preserve controllers. Rendered stills, PNG sequences and movies include child motion. Editable timeline and vector Lottie exchange refuse controller projects.",
        "batch_example":[{"op":"edit_motion_controller","edit":add},{"op":"edit_motion_controller","edit":key},{"op":"edit_motion_controller","edit":attach}],
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let read = verb == "read-motion-controllers";
    let (edit, flags) = if read {
        (None, args)
    } else {
        let (text, flags) = args
            .split_first()
            .ok_or("Provide a controller edit JSON object.")?;
        let edit: Value = serde_json::from_str(text)
            .map_err(|error| format!("Invalid controller edit JSON: {error}."))?;
        (Some(edit), flags)
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Motion controller flags require values.".into());
    }
    let mut frame = None;
    let mut revision = None;
    for flag in flags.chunks_exact(2) {
        match flag[0].as_str() {
            "--frame" if read && frame.is_none() => {
                frame = Some(flag[1].parse::<u32>().map_err(|_| "Invalid frame.")?);
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(flag[1].parse::<u64>().map_err(|_| "Invalid revision.")?);
            }
            other => return Err(format!("Unknown or repeated {verb} option {other}.")),
        }
    }
    let snapshot = if let Some(edit) = edit {
        let revision = revision.ok_or("Motion controller edits require --if-revision.")?;
        let batch = EditBatch::try_from(vec![json!({"op":"edit_motion_controller","edit":edit})])
            .map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    } else {
        let saved = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != saved.revision) {
            return Err(ProjectError::Conflict {
                current_revision: saved.revision,
            }
            .to_string());
        }
        saved
    };
    Ok(Some(json!({
        "action":verb,"revision":snapshot.revision,
        "motion_controllers":snapshot.document.inspect_motion_controllers(frame)?,
    })))
}
