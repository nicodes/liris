use crate::{Result, finite_number, write_binary_stdout};
use liris::{
    EditBatch, ProjectEdit, ProjectFile,
    render_queue::{RenderQueue, RenderSpec},
};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) const VERBS: &[&str] = &[
    "read-expressions",
    "set-expression",
    "remove-expression",
    "set-blur",
    "queue-render",
    "list-renders",
    "run-render",
    "cancel-render",
    "export-render",
    "remove-render",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, example, detail) = match verb {
        "read-expressions" => (
            "[FRAME] [--if-revision N]",
            "6",
            "Inspect saved formulas and optional evaluated artwork.",
        ),
        "set-expression" => (
            "LAYER PROPERTY FORMULA [--if-revision N]",
            "lamp opacity 'value + 0.15*sin(time*pi)'",
            "Properties are x, y, opacity and blur. Set Gaussian blur before binding its radius.",
        ),
        "remove-expression" => (
            "LAYER PROPERTY [--if-revision N]",
            "lamp opacity",
            "Restore the native keyed or base value of the property.",
        ),
        "set-blur" => (
            "LAYER RADIUS|none [--if-revision N]",
            "lamp 4",
            "Set Gaussian standard deviation from 0 to 32 pixels, or remove the effect and its expression.",
        ),
        "queue-render" => (
            "png|apng FROM TO --if-revision N",
            "apng 0 11 --if-revision 7",
            "Capture the specified revision into an explicit project-adjacent queue. Ranges are inclusive, up to 96 frames.",
        ),
        "list-renders" => ("", "", "Read saved render statuses for this local project."),
        "run-render" => (
            "JOB",
            "JOB",
            "Start one job and wait. Use a second CLI invocation or Studio to request cancellation.",
        ),
        "cancel-render" => (
            "JOB",
            "JOB",
            "Cancel a pending job or signal an active worker.",
        ),
        "export-render" => (
            "JOB OUTPUT.png|-",
            "JOB preview.png",
            "Copy a completed result to a new file or stdout.",
        ),
        "remove-render" => (
            "JOB",
            "JOB",
            "Remove a terminal job and its local snapshot and output.",
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT {syntax}").trim_end(),
        "examples":[format!("liris video {verb} lamp.json {example}").trim_end()],
        "behavior":detail,
        "formula":"Ascii decimal numbers, frame, time in seconds, value in native units, pi, + - * /, parentheses, sin, cos, abs, min, max and clamp. Opacity uses 0 to 1. Nonfinite evaluations fail the frame.",
        "queue":"Jobs are outside portable history. Source changes after enqueue have no effect on a captured snapshot."
    }))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    if matches!(
        verb,
        "read-expressions" | "set-expression" | "remove-expression" | "set-blur"
    ) {
        let (args, expected) = revision(args)?;
        if verb == "read-expressions" {
            let frame = match args {
                [] => None,
                [frame] => Some(super::frame_number(frame)?),
                _ => return Err("provide one optional frame".into()),
            };
            let snapshot = project.read().map_err(|e| e.to_string())?;
            if expected.is_some_and(|value| value != snapshot.revision) {
                return Err(format!(
                    "project revision conflict: current revision {}",
                    snapshot.revision
                ));
            }
            return Ok(Some(
                json!({"revision":snapshot.revision,"expressions":snapshot.document.inspect_expressions(frame)?}),
            ));
        }
        let edit = match (verb, args) {
            ("set-expression", [layer, property, source]) => {
                json!({"kind":"set","layer":layer,"property":property,"source":source})
            }
            ("remove-expression", [layer, property]) => {
                json!({"kind":"remove","layer":layer,"property":property})
            }
            ("set-blur", [layer, radius]) => {
                let radius = if radius == "none" {
                    None
                } else {
                    Some(finite_number(radius, "blur radius")?)
                };
                json!({"kind":"blur","layer":layer,"radius":radius})
            }
            _ => return Err(format!("invalid arguments for {verb}")),
        };
        let batch = EditBatch::try_from(vec![json!({"op":"edit_expression","edit":edit})])
            .map_err(|e| e.to_string())?;
        let saved = project
            .update(expected, ProjectEdit::Batch(batch))
            .map_err(|e| e.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    let queue = RenderQueue::new(project.path())?;
    let output = match (verb, args) {
        ("queue-render", [format, from, to, flag, revision]) if flag == "--if-revision" => {
            let format = serde_json::from_value(json!(format))
                .map_err(|_| "render format must be png or apng")?;
            let spec = RenderSpec {
                format,
                from: super::frame_number(from)?,
                to: super::frame_number(to)?,
            };
            json!(queue.enqueue(revision.parse().map_err(|_| "invalid revision")?, spec)?)
        }
        ("list-renders", []) => json!({"jobs":queue.list()?}),
        ("run-render", [id]) => json!(queue.run(id)?),
        ("cancel-render", [id]) => json!(queue.cancel(id)?),
        ("remove-render", [id]) => {
            queue.remove(id)?;
            json!({"removed":id})
        }
        ("export-render", [id, path]) if path == "-" => {
            return write_binary_stdout(&queue.output(id)?);
        }
        ("export-render", [id, path]) => {
            json!({"job":id,"bytes":queue.export(id,Path::new(path))?,"output":path})
        }
        _ => return Err(format!("invalid arguments for {verb}")),
    };
    Ok(Some(output))
}

fn revision(args: &[String]) -> Result<(&[String], Option<u64>)> {
    if let [head @ .., flag, value] = args
        && flag == "--if-revision"
    {
        return Ok((head, Some(value.parse().map_err(|_| "invalid revision")?)));
    }
    Ok((args, None))
}
