mod export;

use std::path::Path;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const READ: &str = "layer-comps";
const EDIT: &str = "edit-layer-comps";
const PREVIEW: &str = "preview-layer-comp";
pub(crate) const VERBS: &[&str] = &[READ, EDIT, PREVIEW, export::PLAN, export::EXPORT];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if matches!(verb, export::PLAN | export::EXPORT) {
        return export::describe(verb);
    }
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", verb != READ)];
    let (syntax, example, behavior) = match verb {
        READ => (
            " [--if-revision N]",
            "design.json",
            "List saved Layer Comps in navigation order, missing object IDs, and whether a working state can be restored.",
        ),
        EDIT => {
            arguments.push(argument("edit", "layer-comp-edit-json-or-stdin", true));
            (
                " EDIT|- --if-revision N",
                "design.json '{\"action\":\"capture\",\"id\":\"cover\",\"name\":\"Cover\"}' --if-revision 0",
                "Capture, update, reorder, duplicate, remove or apply a Layer Comp in one undoable edit. Use restore to return to the working state while keeping later changes to individual fields.",
            )
        }
        PREVIEW => {
            arguments.push(argument("id", "layer-comp-id-or-working-state", true));
            options.push(option("output", "new-png-file-or-stdout", false));
            (
                " ID|@working --if-revision N [--output PNG|-]",
                "design.json cover --if-revision 2 --output cover.png",
                "Preview a saved composition or working-state restoration without editing. The report identifies missing objects, skipped positions, locked changes and preserved later edits.",
            )
        }
        _ => return None,
    };
    Some(json!({
        "verb":verb, "syntax":format!("liris photo {verb} PROJECT{syntax}"),
        "arguments":arguments, "options":options,
        "examples":[format!("liris photo {verb} {example}")],
        "behavior":behavior,
        "scope":"Visibility, local position, opacity and blend for existing layers and groups. Position leaves the layer size, rotation, hierarchy and source artwork editable. Positions under managed layout or a different parent are skipped. Locked changes refuse the whole apply.",
        "actions":{
            "capture":{"action":"capture","id":"cover","name":"Cover","comment":"Print variant","options":{"visibility":true,"position":true,"appearance":true}},
            "update":{"action":"update","id":"cover","what":"position"},
            "set_options":{"action":"set_options","id":"cover","name":"Front cover","comment":"Print variant"},
            "apply":{"action":"apply","id":"cover"},
            "next":{"action":"next"},"previous":{"action":"previous"},"restore":{"action":"restore"},
            "duplicate":{"action":"duplicate","id":"cover","new_id":"cover-copy"},
            "reorder":{"action":"reorder","id":"cover","index":0},
            "remove":{"action":"remove","id":"cover"},
            "clear_missing":{"action":"clear_missing","id":"cover"}
        }
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if matches!(verb, export::PLAN | export::EXPORT) {
        return export::run(verb, args);
    }
    let [path, tail @ ..] = args else {
        return Err("Specify a native Photo project".into());
    };
    let (target, flags) = if verb == READ {
        (None, tail)
    } else {
        let [value, flags @ ..] = tail else {
            return Err("Specify a Layer Comp or a Layer Comp edit".into());
        };
        (Some(value.as_str()), flags)
    };
    let (revision, output) = flags_for(verb, flags)?;
    let file = ProjectFile::new(path);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = match verb {
        READ => snapshot.document.read_layer_comps(),
        EDIT => {
            let target = target.expect("validated edit argument");
            let edit: Value = if target == "-" {
                serde_json::from_slice(&super::read_input("-", 16 * 1024, "Layer Comp edit")?)
            } else {
                serde_json::from_str(target)
            }
            .map_err(|error| format!("Invalid Layer Comp edit: {error}"))?;
            let batch = EditBatch::try_from(vec![json!({"op":"edit_layer_comps","edit":edit})])
                .map_err(|error| error.to_string())?;
            let saved = file
                .update(revision, ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?;
            let mut result = saved.document.read_layer_comps();
            result["revision"] = json!(saved.revision);
            return Ok(Some(result));
        }
        PREVIEW => {
            let id = target.filter(|target| *target != "@working");
            let report = snapshot.document.preview_layer_comp(id)?;
            if let Some(output) = output {
                if output == "-" {
                    return crate::write_binary_stdout(
                        &snapshot.document.preview_layer_comp_png(id)?,
                    );
                }
                let bytes = snapshot
                    .write_layer_comp_png(Path::new(output), id)
                    .map_err(|error| error.to_string())?;
                json!({"report":report,"bytes":bytes,"output":output})
            } else {
                json!({"report":report})
            }
        }
        _ => unreachable!("Layer Comp commands are registered together"),
    };
    report["revision"] = json!(snapshot.revision);
    Ok(Some(report))
}

fn flags_for<'a>(verb: &str, flags: &'a [String]) -> Result<(Option<u64>, Option<&'a str>)> {
    let mut revision = None;
    let mut output = None;
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for every Layer Comp option".into());
    }
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    pair[1]
                        .parse::<u64>()
                        .map_err(|_| "Enter a valid --if-revision")?,
                );
            }
            "--output" if verb == PREVIEW && output.is_none() => output = Some(pair[1].as_str()),
            other => return Err(format!("Unknown or repeated Layer Comp option {other}")),
        }
    }
    if verb != READ && revision.is_none() {
        return Err("Layer Comp edits and previews require --if-revision".into());
    }
    Ok((revision, output))
}
