use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, Snapshot};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

const READ: &str = "read-sampler-points";
const ADD: &str = "add-sampler-point";
const MOVE: &str = "move-sampler-point";
const DELETE: &str = "delete-sampler-point";
const CLEAR: &str = "clear-sampler-points";
pub(crate) const VERBS: &[&str] = &[READ, ADD, MOVE, DELETE, CLEAR];

pub(crate) fn describe(verb: &str) -> Value {
    let position = matches!(verb, ADD | MOVE);
    let has_id = position || verb == DELETE;
    let mut arguments = vec![argument("project", "project-file", true)];
    if has_id {
        arguments.push(argument("id", "sampler-id", true));
    }
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if position {
        options.extend([
            option("x", "document-pixel", true),
            option("y", "document-pixel", true),
        ]);
    }
    if verb == READ {
        options.push(option("size", "odd-window-size", false));
    }
    let behavior = match verb {
        READ => "Read live composite RGBA for all saved points in the current revision.",
        ADD => "Add one persistent sampler with a stable ID.",
        MOVE => "Move one sampler to a new document pixel without changing its ID.",
        DELETE => "Remove one sampler with a stable ID.",
        CLEAR => "Remove all sampler points as one undoable edit.",
        _ => unreachable!("known sampler verb"),
    };
    let (id, example) = if has_id { (" ID", " shadow") } else { ("", "") };
    let (flags, values) = if position {
        (" --x X --y Y", " --x 1.5 --y 2.5")
    } else if verb == READ {
        (" [--size N]", " --size 3")
    } else {
        ("", "")
    };
    json!({
        "verb":verb,
        "syntax":format!("liris photo {verb} PROJECT{id}{flags} --if-revision N"),
        "arguments":arguments,"options":options,"read_only":verb==READ,"behavior":behavior,
        "examples":[format!("liris photo {verb} image.json{example}{values} --if-revision 2")],
        "scope":"Ten editable points on a plain static Photo canvas within native PNG limits. Origin is the top left. X and Y are zero-based document pixels, snapped to the containing pixel. Existing points stay fixed after crop or resize and report outside_canvas where applicable. The marks never appear in image exports.",
        "sample":"Use size 1, 3, 5, 11, 31, 51 or 101, default 1. Readouts use native rendered straight RGBA8. Low-alpha components can be quantized by composition. Wider windows clip at the canvas edge, use alpha-weighted RGB, and average alpha. Fully transparent samples are [0,0,0,0]. No CMYK conversion.",
    })
}

pub(crate) fn read(snapshot: &Snapshot, size: u32) -> Result<Value> {
    let mut result = snapshot.document.read_sampler_points(size)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, rest @ ..] = args else {
        return Err("Provide the Photo project".into());
    };
    let (id, flags) = if matches!(verb, ADD | MOVE | DELETE) {
        let [id, flags @ ..] = rest else {
            return Err("Provide a sampler point ID".into());
        };
        (Some(id), flags)
    } else {
        (None, rest)
    };
    let (mut revision, mut x, mut y, mut size) = (None, None, None, None);
    for pair in flags.chunks(2) {
        match pair {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?);
            }
            [flag, value] if flag == "--x" && x.is_none() && matches!(verb, ADD | MOVE) => {
                x = Some(finite_number(value, "--x")?)
            }
            [flag, value] if flag == "--y" && y.is_none() && matches!(verb, ADD | MOVE) => {
                y = Some(finite_number(value, "--y")?)
            }
            [flag, value] if flag == "--size" && size.is_none() && verb == READ => {
                size = Some(value.parse::<u32>().map_err(|_| "Invalid sampler size")?)
            }
            _ => return Err("Unknown, repeated or missing sampler point option".into()),
        }
    }
    let revision = revision.ok_or("Provide --if-revision N")?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == READ {
        return Ok(Some(read(&snapshot, size.unwrap_or(1))?));
    }
    let edit = match verb {
        ADD | MOVE => json!({
            "action":if verb==ADD {"add"} else {"move"}, "id":id,
            "x":x.ok_or("Provide --x X")?, "y":y.ok_or("Provide --y Y")?,
        }),
        DELETE => json!({"action":"delete","id":id}),
        CLEAR => json!({"action":"clear"}),
        _ => unreachable!("known sampler verb"),
    };
    let changes = EditBatch::try_from(vec![json!({"op":"photo_sampler_point","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(changes))
        .map_err(|error| error.to_string())?;
    let points = saved.document.inspect()["photo_sampler_points"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok(Some(json!({"revision":saved.revision,"points":points})))
}
