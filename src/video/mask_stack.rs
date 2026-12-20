use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-layer-masks", "set-layer-masks", "preview-layer-masks"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let read = verb == "read-layer-masks";
    let preview = verb == "preview-layer-masks";
    let definition = json!([
        {"id":"window","shape":"rectangle","mode":"add","x":0,"y":0,"width":40,"height":30},
        {"id":"hole","shape":"ellipse","mode":"subtract","x":12,"y":4,"width":18,"height":20},
    ]);
    let suffix = if preview {
        " SHAPES_JSON --frame N"
    } else if read {
        ""
    } else {
        " SHAPES_JSON"
    };
    let args = if read {
        String::new()
    } else {
        format!(" '{definition}'")
    };
    let flags = if preview {
        " --frame 6 --if-revision 4 > proof.png"
    } else {
        " --if-revision 4"
    };
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("layer", "layer-id", true),
    ];
    if !read {
        arguments.push(argument("shapes", "mask-shapes-json-array", true));
    }
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if preview {
        options.push(option("frame", "frame-index", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT LAYER{suffix} --if-revision N"),
        "arguments":arguments,"options":options,
        "behavior":"Read or replace an ordered static mask stack. Rectangle and ellipse bounds use pixels relative to the picture layer's top left. Add makes coverage and subtract cuts it out. Add first starts transparent. Subtract first starts from full picture coverage. Apply saves one undoable edit. Preview writes a draft PNG to standard output.",
        "limits":"Up to eight unique shape IDs per plain top-level picture layer. Shapes inherit the layer transform and intersect any existing keyed rectangle and track matte. Use [] to clear the stack. Animated shape geometry, feathering and editable exchange are unsupported.",
        "examples":[format!("liris video {verb} sequence.json badge{args}{flags}")],
        "batch_example":[{"op":"edit_motion","edit":{"kind":"set_mask_stack","layer":"badge","shapes":definition}}],
    }))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let (layer, shapes, rest) = match (verb, args) {
        ("read-layer-masks", [layer, rest @ ..]) => (layer, None, rest),
        ("set-layer-masks" | "preview-layer-masks", [layer, shapes, rest @ ..]) => {
            (layer, Some(shapes), rest)
        }
        _ => {
            return Err(
                "Provide a layer ID and, for set or preview, the ordered shapes JSON".into(),
            );
        }
    };
    let mut revision = None;
    let mut frame = None;
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    rest.next()
                        .ok_or("Specify --if-revision N")?
                        .parse::<u64>()
                        .map_err(|_| "Invalid revision")?,
                );
            }
            "--frame" if frame.is_none() && verb == "preview-layer-masks" => {
                frame = Some(super::frame_number(
                    rest.next().ok_or("Specify --frame N")?,
                )?);
            }
            _ => return Err(format!("Unknown or repeated layer mask option {flag}")),
        }
    }
    let revision = revision.ok_or("Specify --if-revision N")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if let Some(shapes) = shapes {
        if shapes.len() > 8192 {
            return Err("Layer mask shape JSON exceeds 8 KiB".into());
        }
        let shapes: Value = serde_json::from_str(shapes)
            .map_err(|error| format!("Invalid layer mask JSON: {error}"))?;
        if verb == "preview-layer-masks" {
            let frame = frame.ok_or("Specify --frame N")?;
            let png = snapshot
                .document
                .preview_layer_masks(layer, shapes, frame)?;
            return crate::write_binary_stdout(&png);
        }
        let edits = EditBatch::try_from(vec![
            json!({"op":"edit_motion","edit":{"kind":"set_mask_stack","layer":layer,"shapes":shapes}}),
        ]).map_err(|error| error.to_string())?;
        let after = project
            .update(Some(revision), ProjectEdit::Batch(edits))
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":after.revision,"mask_stack":after.document.read_layer_masks(layer)?}),
        ));
    }
    Ok(Some(
        json!({"revision":revision,"mask_stack":snapshot.document.read_layer_masks(layer)?}),
    ))
}
