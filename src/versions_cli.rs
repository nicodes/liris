use liris::{MAX_PROJECT_VERSIONS, ProjectEdit, ProjectFile, ProjectVersionEdit};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-versions",
    "create-version",
    "rename-version",
    "replace-version",
    "delete-version",
    "restore-version",
];

pub(crate) fn describe(namespace: &str, verb: &str) -> Option<Value> {
    let (args, example, behavior) = match verb {
        "list-versions" => (
            "",
            "",
            "Lists versions saved in this project file. Versions and their private assets stay local during sync and shared transfer.",
        ),
        "create-version" => (
            " ID NAME",
            " first 'First draft'",
            "Retains the current document and its assets as a named version independent of Undo.",
        ),
        "rename-version" => (
            " ID NAME",
            " first 'Reviewed draft'",
            "Renames the version identified by ID without changing its saved document.",
        ),
        "replace-version" => (
            " ID --confirm",
            " first --confirm",
            "Explicitly replaces the identified version with the current document and keeps its name.",
        ),
        "delete-version" => (
            " ID --confirm",
            " first --confirm",
            "Explicitly deletes the identified version and releases assets that no remaining document references.",
        ),
        "restore-version" => (
            " ID",
            " first",
            "Restores the saved document as a new Undoable edit. Its current artwork and normal history can then be shared.",
        ),
        _ => return None,
    };
    let writes = verb != "list-versions";
    let pattern = if writes {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    };
    let guard = if writes { " --if-revision 8" } else { "" };
    let mut arguments = vec![argument("file", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", writes)];
    if writes {
        arguments.push(argument("id", "stable-version-id", true));
    }
    if matches!(verb, "create-version" | "rename-version") {
        arguments.push(argument("name", "version-name", true));
    }
    if matches!(verb, "replace-version" | "delete-version") {
        options.push(option("confirm", "switch", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris {namespace} {verb} FILE{args}{pattern}"),
        "arguments":arguments,
        "options":options,
        "behavior":behavior,
        "maximum_versions":MAX_PROJECT_VERSIONS,
        "examples":[format!("liris {namespace} {verb} project.json{example}{guard}")],
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (args, revision) = match args {
        [args @ .., flag, number] if flag == "--if-revision" => {
            let revision = number
                .parse::<u64>()
                .ok()
                .filter(|_| number.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or("Expected a nonnegative --if-revision integer")?;
            (args, Some(revision))
        }
        args => (args, None),
    };
    if verb == "list-versions" && args.is_empty() {
        return project
            .named_versions(revision)
            .map(|versions| Some(json!(versions)))
            .map_err(|error| error.to_string());
    }
    let revision = revision.ok_or("Named version edits require --if-revision")?;
    let edit = match (verb, args) {
        ("create-version", [id, name]) => ProjectVersionEdit::Create {
            id: id.clone(),
            name: name.clone(),
        },
        ("rename-version", [id, name]) => ProjectVersionEdit::Rename {
            id: id.clone(),
            name: name.clone(),
        },
        ("replace-version", [id, flag]) if flag == "--confirm" => ProjectVersionEdit::Replace {
            id: id.clone(),
            confirm: true,
        },
        ("delete-version", [id, flag]) if flag == "--confirm" => ProjectVersionEdit::Delete {
            id: id.clone(),
            confirm: true,
        },
        ("restore-version", [id]) => ProjectVersionEdit::Restore { id: id.clone() },
        ("replace-version" | "delete-version", [_]) => {
            return Err("Replacing or deleting a named version requires --confirm".into());
        }
        _ => return Err(format!("Invalid arguments for {verb}. Run {verb} --help")),
    };
    let id = edit.id().to_owned();
    let saved = project
        .update(Some(revision), ProjectEdit::NamedVersion(edit))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"action":verb,"id":id}),
    ))
}
