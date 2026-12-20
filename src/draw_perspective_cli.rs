use liris::{DrawPerspectiveEdit, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-perspective",
    "preview-perspective",
    "edit-perspective",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (behavior, example) = match verb {
        "read-perspective" => (
            "Read the current Draw perspective grid and attached layers.",
            "",
        ),
        "preview-perspective" => (
            "Project an editable straight path on a vertical plane or preview an attached path move. Leaves the project untouched.",
            r#" '{"action":"attach","id":"sign","plane":"right"}'"#,
        ),
        "edit-perspective" => (
            "Set a two-point grid, attach or move a straight path, or release its attachment without changing the visible path.",
            r#" '{"action":"normal"}'"#,
        ),
        _ => return None,
    };
    let mut arguments = vec![argument("file", "project-file", true)];
    if !example.is_empty() {
        arguments.push(argument("edit", "json-object", true));
    }
    let suffix = if example.is_empty() { "" } else { " EDIT_JSON" };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris draw {verb} FILE{suffix} --if-revision N"),
        "behavior":behavior,
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris draw {verb} drawing.json{example} --if-revision 3")],
        "planes":["left","right"],
        "limits":{"commands":liris::MAX_PERSPECTIVE_PATH_COMMANDS},
        "editorial":"SVG keeps the projected geometry. The grid and attachment metadata live in the native project.",
        "edits":[
            {"action":"normal"},
            {"action":"grid","grid":{"origin":[160,172],"horizon":92,"left_vp":6.4,"right_vp":313.6,"cell":11,"visible":true,"plane":"right"}},
            {"action":"attach","id":"sign","plane":"right"},
            {"action":"move","id":"sign","from":[151,121],"to":[163,128]},
            {"action":"release","id":"sign"}
        ]
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, params @ .., guard, revision] = args else {
        return Err("Draw perspective commands require a project and --if-revision".into());
    };
    if guard != "--if-revision" {
        return Err("Draw perspective commands require --if-revision".into());
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    let file = ProjectFile::new(file);
    let result = match (verb, params) {
        ("read-perspective", []) => {
            let snapshot = file.read().map_err(|error| error.to_string())?;
            if snapshot.revision != revision {
                return Err(liris::ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }
                .to_string());
            }
            json!({"revision":revision,"perspective":snapshot.document.inspect()["draw_perspective"]})
        }
        (verb @ ("preview-perspective" | "edit-perspective"), [edit]) => {
            if edit.len() > 4096 {
                return Err("Draw perspective edits are limited to 4096 bytes".into());
            }
            let edit: DrawPerspectiveEdit = serde_json::from_str(edit)
                .map_err(|error| format!("Invalid Draw perspective edit: {error}"))?;
            if verb == "preview-perspective" {
                let plan = file
                    .preview_draw_perspective(revision, &edit)
                    .map_err(|error| error.to_string())?;
                json!({"revision":revision,"projection":plan})
            } else {
                let saved = file
                    .update(Some(revision), ProjectEdit::DrawPerspective(edit))
                    .map_err(|error| error.to_string())?;
                json!({"revision":saved.revision,"perspective":saved.document.inspect()["draw_perspective"]})
            }
        }
        _ => {
            return Err(describe(verb).unwrap()["syntax"]
                .as_str()
                .unwrap()
                .to_string());
        }
    };
    Ok(Some(result))
}
