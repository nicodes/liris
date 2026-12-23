use crate::{Result, argument, finite_number, option, write_binary_stdout};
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
    let revision = |required| option("if-revision", "nonnegative-integer", required);
    let layer = || argument("layer", "layer-id", true);
    let property = || {
        json!({
            "name":"property","type":"enum","required":true,"values":["x","y","opacity","blur"],
        })
    };
    let job = || {
        json!({
            "name":"job","type":"render-job-id","required":true,
            "pattern":"^[0-9a-f]{32}$","source":"id from queue-render or list-renders",
        })
    };
    let (syntax, example, detail, args, options) = match verb {
        "read-expressions" => (
            "[FRAME] [--if-revision N]",
            "6",
            "Inspect saved expressions and their evaluated values at an optional frame.",
            vec![argument("frame", "zero-based-frame", false)],
            vec![revision(false)],
        ),
        "set-expression" => (
            "LAYER PROPERTY FORMULA [--if-revision N]",
            "lamp opacity 'value + 0.15*sin(time*pi)'",
            "Bind a formula to a property of a layer or a group. On a group, x and y are offsets from its saved place. Set Gaussian blur before binding its radius.",
            vec![layer(), property(), argument("formula", "expression", true)],
            vec![revision(false)],
        ),
        "remove-expression" => (
            "LAYER PROPERTY [--if-revision N]",
            "lamp opacity",
            "Restore the native keyed or base value of the property.",
            vec![layer(), property()],
            vec![revision(false)],
        ),
        "set-blur" => (
            "LAYER RADIUS|none [--if-revision N]",
            "lamp 4",
            "Set Gaussian standard deviation in pixels, on a layer, a group, a symbol or a composition. The whole picture blurs as one. Use none to remove the effect and its expression.",
            vec![
                layer(),
                json!({
                    "name":"radius","type":"number-or-none","required":true,
                    "minimum":0,"maximum":32,"special_value":"none",
                }),
            ],
            vec![revision(false)],
        ),
        "queue-render" => (
            "png|apng FROM TO --if-revision N",
            "apng 0 11 --if-revision 7",
            "Capture a project revision in the local queue. Ranges are inclusive and limited to the timeline. PNG requires FROM = TO. APNG supports up to 96 frames.",
            vec![
                json!({"name":"format","type":"enum","required":true,"values":["png","apng"]}),
                argument("from", "zero-based-frame", true),
                argument("to", "inclusive-zero-based-frame", true),
            ],
            vec![revision(true)],
        ),
        "list-renders" => (
            "",
            "",
            "Read saved render statuses for this local project.",
            vec![],
            vec![],
        ),
        "run-render" => (
            "JOB",
            r#""$JOB""#,
            "Start one job and wait. Use a second CLI invocation or Studio to request cancellation.",
            vec![job()],
            vec![],
        ),
        "cancel-render" => (
            "JOB",
            r#""$JOB""#,
            "Cancel a pending job or signal an active worker.",
            vec![job()],
            vec![],
        ),
        "export-render" => (
            "JOB OUTPUT|-",
            r#""$JOB" preview.png"#,
            "Copy a completed PNG or APNG to a new file or stdout.",
            vec![job(), argument("output", "new-image-file-or-stdout", true)],
            vec![],
        ),
        "remove-render" => (
            "JOB",
            r#""$JOB""#,
            "Remove a terminal job and its local snapshot and output.",
            vec![job()],
            vec![],
        ),
        _ => return None,
    };
    let arguments = [vec![argument("project", "project-file", true)], args].concat();
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT {syntax}").trim_end(),
        "examples":[format!("liris video {verb} lamp.json {example}").trim_end()],
        "arguments":arguments,"options":options,"behavior":detail,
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
