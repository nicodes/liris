use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-material-comments",
    "add-material-comment",
    "set-material-comment",
    "remove-material-comment",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (suffix, example, behavior) = match verb {
        "read-material-comments" => (
            "",
            "",
            "List saved comment IDs, text and signed graph coordinates.",
        ),
        "add-material-comment" => (
            " ID --text TEXT --x X --y Y",
            " surface --text 'Preserve the grain in this area' --x 24 --y 130",
            "Place new text at an explicit graph position.",
        ),
        "set-material-comment" => (
            " ID [--text TEXT] [--x X --y Y]",
            " surface --x -30 --y 186",
            "Edit text, move the comment, or do both in one edit.",
        ),
        "remove-material-comment" => (" ID", " surface", "Remove a comment by stable ID."),
        _ => return None,
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if verb != "read-material-comments" {
        arguments.push(argument("id", "material-comment-id", true));
    }
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if matches!(verb, "add-material-comment" | "set-material-comment") {
        let required = verb == "add-material-comment";
        options.extend([
            option("text", "multiline-comment-text", required),
            option("x", "signed-graph-coordinate", required),
            option("y", "signed-graph-coordinate", required),
        ]);
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT{suffix} --if-revision N"),
        "arguments":arguments,"options":options,"behavior":behavior,
        "scope":"Native material graph comments stay out of rendering. SBS export reports their omission and requires explicit loss acknowledgement.",
        "examples":[format!("liris sculpt {verb} surface.json{example} --if-revision 2")],
    }))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, input: &[String]) -> Result<Option<Value>> {
    let (id, options) = if verb == "read-material-comments" {
        (None, input)
    } else {
        let [id, options @ ..] = input else {
            return Err("Choose a material comment ID".into());
        };
        (Some(id), options)
    };
    let pairs = options.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Supply a value for each material comment option".into());
    }
    let mut fields = BTreeMap::new();
    for pair in pairs {
        if fields.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision N")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let document = if let Some(id) = id {
        let action = match verb {
            "add-material-comment" => "add",
            "set-material-comment" => "set",
            _ => "delete",
        };
        let mut edit = json!({"action":action,"id":id});
        if action != "delete" {
            let text = fields.remove("--text");
            let x = fields.remove("--x");
            let y = fields.remove("--y");
            if let (Some(x), Some(y)) = (x, y) {
                let coordinate = |value: &str| {
                    value
                        .parse::<i32>()
                        .map_err(|_| "Comment coordinates must be signed integers")
                };
                edit["at"] = json!([coordinate(x)?, coordinate(y)?]);
            } else if x.is_some() || y.is_some() || action == "add" {
                return Err("Specify both --x X and --y Y".into());
            }
            if let Some(text) = text {
                edit["text"] = json!(text);
            } else if action == "add" {
                return Err("Specify --text TEXT".into());
            }
        }
        if let Some(name) = fields.keys().next() {
            return Err(format!("Unknown option {name}"));
        }
        let change = json!({"op":"edit_material","edit":{"action":"comments","edit":edit}});
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    } else {
        if let Some(name) = fields.keys().next() {
            return Err(format!("Unknown option {name}"));
        }
        snapshot
    };
    let mut result = document.document.material_comments()?;
    result["revision"] = json!(document.revision);
    Ok(Some(result))
}
