use liris::{MAX_SIMPLIFY_PATH_COMMANDS, ProjectEdit, ProjectFile, SimplifyPathOptions};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-simplify-path", "simplify-path"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb": verb,
        "syntax": format!("liris draw {verb} PROJECT ID --tolerance PX [--corner-angle DEG] --if-revision N"),
        "arguments": [argument("file", "project-file", true), argument("id", "path-id-or-@selection", true)],
        "options": [option("tolerance", "positive-document-pixels", true),
            option("corner-angle", "degrees-above-0-up-to-180", false), option("if-revision", "nonnegative-integer", true)],
        "maximum_path_commands": MAX_SIMPLIFY_PATH_COMMANDS,
        "behavior": if verb == "preview-simplify-path" {
            "Measures a static line path and returns both geometries, anchor counts and the maximum centerline deviation in document pixels. Unchanged paths include a reason. Corner angle is the turning angle to keep, default 30 degrees."
        } else {
            "Recalculates and saves the guarded line simplification as one undoable edit. Refuses curves, live dependencies, dashed strokes, and changes that may alter contour topology."
        },
        "examples": [format!("liris draw {verb} drawing.json outline --tolerance 0.5 --if-revision 4")],
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Value> {
    let [id, flags @ ..] = args else {
        return Err("Provide a path ID or @selection".into());
    };
    let mut tolerance = None;
    let mut corner_angle = None;
    let mut revision = None;
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        let value = &pair[1];
        match pair[0].as_str() {
            "--tolerance" if tolerance.is_none() => {
                tolerance = Some(
                    value
                        .parse()
                        .map_err(|_| "Expected --tolerance in document pixels")?,
                );
            }
            "--corner-angle" if corner_angle.is_none() => {
                corner_angle = Some(
                    value
                        .parse()
                        .map_err(|_| "Expected --corner-angle in degrees")?,
                );
            }
            "--if-revision"
                if revision.is_none() && value.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                revision = Some(
                    value
                        .parse()
                        .map_err(|_| "Expected a nonnegative --if-revision integer")?,
                );
            }
            name => {
                return Err(format!(
                    "Unknown, invalid, or repeated path simplification option {name:?}"
                ));
            }
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Path simplification options require values".into());
    }
    let revision = revision.ok_or("Path simplification requires --if-revision")?;
    let options = SimplifyPathOptions {
        tolerance: tolerance.ok_or("Path simplification requires --tolerance")?,
        corner_angle: corner_angle.unwrap_or(30.0),
    };
    if verb == "preview-simplify-path" {
        let plan = project
            .preview_simplify_path(revision, id, options)
            .map_err(|error| error.to_string())?;
        return Ok(json!({"revision":revision,"simplification":plan}));
    }
    let saved = project
        .update(
            Some(revision),
            ProjectEdit::SimplifyPath(id.clone(), options),
        )
        .map_err(|error| error.to_string())?;
    Ok(json!({"revision":saved.revision,"action":verb}))
}
