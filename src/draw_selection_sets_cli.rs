use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "save-selection",
    "list-selections",
    "recall-selection",
    "rename-selection",
    "delete-selection",
];

pub(crate) fn describe(verb: &str) -> Value {
    let (suffix, example, behavior) = match verb {
        "save-selection" => (
            " NAME IDS_JSON",
            " 'Trim marks' '[\"north\",\"east\"]'",
            "Save 1–64 distinct, eligible objects in caller order. Names are unique and case-sensitive. A project can store up to 32 sets.",
        ),
        "list-selections" => (
            "",
            "",
            "Read names and stored members, including permanently missing objects, without writing the file.",
        ),
        "recall-selection" => (
            " NAME",
            " 'Trim marks'",
            "Return reusable eligible IDs in saved order and explicit skips for hidden, locked, missing or unsupported objects. Recall leaves the saved primary selection and revision intact.",
        ),
        "rename-selection" => (
            " NAME NEW_NAME",
            " 'Trim marks' 'Registration marks'",
            "Rename an existing set. The destination name must be unused.",
        ),
        _ => (
            " NAME",
            " 'Trim marks'",
            "Remove the set. The artwork stays unchanged.",
        ),
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if verb != "list-selections" {
        arguments.push(argument("name", "selection-set-name", true));
    }
    if verb == "save-selection" {
        arguments.push(argument("ids_json", "ordered-object-id-array", true));
    } else if verb == "rename-selection" {
        arguments.push(argument("new_name", "selection-set-name", true));
    }
    json!({
        "verb":verb,
        "syntax":format!("liris draw {verb} PROJECT{suffix} --if-revision N"),
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",true)],
        "behavior":behavior,
        "identity":"Deleted objects stay missing even if their IDs are reused. Undo can restore the original object and its membership. Sets are project-local.",
        "examples":[format!("liris draw {verb} art.json{example} --if-revision 1")],
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, fields @ .., flag, revision] = args else {
        return Err(format!(
            "Expected {}",
            describe(verb)["syntax"].as_str().unwrap_or(verb)
        ));
    };
    if flag != "--if-revision" {
        return Err("Specify --if-revision N after the selection set arguments".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let edit = match (verb, fields) {
        ("list-selections", []) => {
            return project
                .draw_selection_sets(None, revision)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        ("recall-selection", [name]) => {
            return project
                .draw_selection_sets(Some(name), revision)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        ("save-selection", [name, ids]) => {
            let ids: Vec<String> = serde_json::from_str(ids)
                .map_err(|error| format!("Invalid object IDs: {error}"))?;
            json!({"action":"save","name":name,"ids":ids})
        }
        ("rename-selection", [name, to]) => json!({"action":"rename","name":name,"to":to}),
        ("delete-selection", [name]) => json!({"action":"delete","name":name}),
        _ => {
            return Err(format!(
                "Expected {}",
                describe(verb)["syntax"].as_str().unwrap_or(verb)
            ));
        }
    };
    let batch = EditBatch::try_from(vec![json!({"op":"draw_selection_set","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"revision":saved.revision})))
}
