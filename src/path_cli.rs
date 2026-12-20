use liris::{MAX_SIMPLIFY_PATH_COMMANDS, ProjectEdit, ProjectFile, SimplifyPathOptions};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const SIMPLIFY_VERBS: &[&str] = &["preview-simplify-path", "simplify-path"];
pub(crate) const ENDPOINT_VERBS: &[&str] = &["preview-path-endpoints", "edit-path-endpoints"];
pub(crate) const ANCHOR_VERBS: &[&str] = &["preview-insert-path-anchors", "insert-path-anchors"];
pub(crate) const OUTLINE_VERBS: &[&str] = &["preview-outline-stroke", "outline-stroke"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if ANCHOR_VERBS.contains(&verb) {
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris draw {verb} PROJECT ID [--segment N] [--parameter T] --if-revision N"),
            "arguments":[argument("file","project-file",true),argument("id","path-id-or-@selection",true)],
            "options":[option("segment","zero-based-path-command",false),option("parameter","number-in-open-unit-interval",false),option("if-revision","nonnegative-integer",true)],
            "requires_revision":true,
            "behavior":"Insert anchors without moving the contour. Choose one L, Q, C or Z command by its zero-based index (counting M) or subdivide all usable segments. The default parameter is 0.5. The Bézier parameter measures progress along its parametric curve, which can differ from arc length. A real closing edge retains the Z command.",
            "limits":{"source_commands":liris::MAX_SUBDIVISION_SOURCE_COMMANDS,"output_commands":liris::MAX_SUBDIVISION_OUTPUT_COMMANDS},
            "scope":"Visible editable paths with solid strokes or no stroke. Refuses shape tween geometry, motion guides, dashed strokes, components, live compounds, effects, masks, and locked artwork.",
            "examples":[format!("liris draw {verb} cutout.json @selection --segment 1 --parameter 0.5 --if-revision 3")],
            "batch_example":[{"op":"insert_path_anchors","edit":{"id":"curve","segment":1,"parameter":0.5}}],
        }));
    }

    if ENDPOINT_VERBS.contains(&verb) {
        let example = json!({"action":"average_join","first":"left","first_end":"last","second":"right","second_end":"first","seam":"preserve"});
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris draw {verb} PROJECT --spec JSON|- --if-revision N"),
            "arguments":[argument("project","project-file",true)],
            "options":[option("spec","endpoint-edit-json-or-stdin",true), option("if-revision","nonnegative-integer",true)],
            "behavior":"Average X, Y or both coordinates, join with a straight connector between distinct endpoints, or average and join at the midpoint. Omit the second layer to edit the two ends of one contour. Omit ends to use the closest eligible pair.",
            "seams":["preserve retains translated cubic handles (default)","corner retracts both seam handles","smooth aligns handles along the chord between adjacent anchors, at one-third of each adjacent distance"],
            "limits":"Single open contours on visible static unit-scale top-level paths. Two-path joins require adjacent layers, matching undashed solid strokes, no fill, normal blend and full opacity.",
            "batch_example":[{"op":"edit_path_endpoints","edit":example}],
            "examples":[format!("liris draw {verb} drawing.json --spec '{example}' --if-revision 3")],
        }));
    }
    if OUTLINE_VERBS.contains(&verb) {
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris draw {verb} PROJECT ID --if-revision N"),
            "arguments":[argument("file","project-file",true), argument("id","path-id-or-@selection",true)],
            "options":[option("if-revision","nonnegative-integer",true)],
            "maximum_source_commands":liris::MAX_OUTLINE_SOURCE_COMMANDS,
            "maximum_outline_commands":liris::MAX_OUTLINE_OUTPUT_COMMANDS,
            "behavior":"Convert a static path stroke into editable filled contours. Caps, joins, miter limits, dashes and transforms are evaluated at the saved revision. A fully opaque path with normal blending keeps its existing fill beneath a new outline.",
            "examples":[format!("liris draw {verb} drawing.json ribbon --if-revision 1")],
            "batch_example":[{"op":"outline_stroke","id":"ribbon"}],
            "preview_response":["revision","outline"]
        }));
    }
    if !SIMPLIFY_VERBS.contains(&verb) {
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
    if ANCHOR_VERBS.contains(&verb) {
        return insert_anchors(project, verb, args);
    }

    if ENDPOINT_VERBS.contains(&verb) {
        let mut pairs = args.chunks_exact(2);
        let (mut source, mut revision) = (None, None);
        for pair in &mut pairs {
            match pair[0].as_str() {
                "--spec" if source.is_none() => source = Some(pair[1].as_str()),
                "--if-revision" if revision.is_none() => {
                    revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
                }
                _ => return Err(format!("Unknown or repeated option {:?}", pair[0])),
            }
        }
        if !pairs.remainder().is_empty() {
            return Err("Endpoint options require values".into());
        }
        let revision = revision.ok_or("Specify --if-revision")?;
        let source = source.ok_or("Specify --spec JSON or -")?;
        let spec = if source == "-" {
            crate::read_source(source, 4 * 1024, "path endpoint edit")?
        } else {
            if source.len() > 4 * 1024 {
                return Err("Path endpoint JSON exceeds 4 KiB".into());
            }
            source.as_bytes().to_vec()
        };
        let edit: liris::PathEndpointEdit =
            serde_json::from_slice(&spec).map_err(|error| error.to_string())?;
        let before = project.read().map_err(|error| error.to_string())?;
        if before.revision != revision {
            return Err(liris::ProjectError::Conflict {
                current_revision: before.revision,
            }
            .to_string());
        }
        let plan = before.document.preview_path_endpoints(&edit)?;
        let revision = if verb == "edit-path-endpoints" {
            let batch =
                liris::EditBatch::try_from(vec![json!({"op":"edit_path_endpoints","edit":edit})])
                    .map_err(|error| error.to_string())?;
            project
                .update(Some(revision), ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?
                .revision
        } else {
            revision
        };
        return Ok(json!({"revision":revision,"endpoints":plan}));
    }
    if OUTLINE_VERBS.contains(&verb) {
        let [id, flag, revision] = args else {
            return Err("Provide a path ID and --if-revision N".into());
        };
        if flag != "--if-revision" || !revision.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Provide a path ID and --if-revision N".into());
        }
        let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
        if verb == "preview-outline-stroke" {
            let outline = project
                .preview_outline_stroke(revision, id)
                .map_err(|error| error.to_string())?;
            return Ok(json!({"revision":revision,"outline":outline}));
        }
        let batch = liris::EditBatch::try_from(vec![json!({"op":"outline_stroke","id":id})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(json!({"revision":saved.revision,"action":verb}));
    }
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

fn insert_anchors(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Value> {
    let (id, flags) = args
        .split_first()
        .ok_or("Provide a path ID or @selection.")?;
    let mut pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Anchor insertion options require values.".into());
    }
    let (mut segment, mut parameter, mut revision) = (None, None, None);
    for pair in &mut pairs {
        match pair[0].as_str() {
            "--segment" if segment.is_none() => {
                segment = Some(
                    pair[1]
                        .parse::<usize>()
                        .map_err(|_| "Invalid segment index.")?,
                );
            }
            "--parameter" if parameter.is_none() => {
                parameter = Some(crate::finite_number(&pair[1], "--parameter")?);
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision.")?);
            }
            other => {
                return Err(format!(
                    "Unknown or repeated anchor insertion option {other}."
                ));
            }
        }
    }
    let revision = revision.ok_or("Specify --if-revision for anchor insertion.")?;
    let edit = json!({"id":id,"segment":segment,"parameter":parameter.unwrap_or(0.5)});
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = json!({"op":"insert_path_anchors","edit":edit});
    let plan = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "insert-path-anchors" {
        let batch = liris::EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    Ok(json!({"revision":revision,"anchors":plan}))
}
