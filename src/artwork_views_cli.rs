use std::path::Path;

use liris::{ArtworkViewEdit, ProjectEdit, ProjectError, ProjectFile, Snapshot};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-artwork-views",
    "edit-artwork-view",
    "proof-artwork-view",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let (syntax, behavior, extra, example) = match verb {
        "list-artwork-views" => (
            "",
            "Inspect saved world bounds, center, artboard and output size.",
            vec![],
            "",
        ),
        "edit-artwork-view" => (
            " EDIT",
            "Add, update, rename or remove a saved artwork view.",
            vec![argument("edit", "json-object", true)],
            r#" '{"action":"add","name":"Overview","board":"main","area":{"kind":"bounds","target":"artboard"}}'"#,
        ),
        "proof-artwork-view" => (
            " NAME OUTPUT",
            "Export a transparent PNG of the saved world rectangle, up to 1536 pixels per edge, without overwriting an existing file.",
            vec![
                argument("name", "artwork-view-name", true),
                argument("output", "new-png-file", true),
            ],
            " Overview overview.png",
        ),
        _ => return None,
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    arguments.extend(extra);
    Some(json!({
        "verb":verb,
        "syntax":format!("liris {workspace} {verb} PROJECT{syntax} --if-revision N"),
        "behavior":behavior,
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris {workspace} {verb} design.json{example} --if-revision 4")],
        "area_examples":{
            "rect":{"kind":"rect","bounds":{"x":-20,"y":15,"width":240,"height":120}},
            "bounds":{"kind":"bounds","target":"selection:card,caption"}
        },
        "edit_examples":{
            "update":{"action":"update","name":"Overview","board":"main","area":{"kind":"bounds","target":"all"}},
            "rename":{"action":"rename","name":"Overview","new_name":"Detail"},
            "remove":{"action":"remove","name":"Detail"}
        },
        "coordinates":"Fixed document pixels. Moving an artboard keeps the rectangle fixed. Deleting its artboard removes the saved view in the same undoable edit.",
    }))
}

pub(crate) fn run(workspace: &str, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let syntax = || {
        describe(workspace, verb).unwrap()["syntax"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let [file, values @ .., guard, revision] = args else {
        return Err(syntax());
    };
    if guard != "--if-revision" {
        return Err(syntax());
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    let file = ProjectFile::new(file);
    let read = || -> Result<Snapshot> {
        let snapshot = file.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        Ok(snapshot)
    };
    let data = match (verb, values) {
        ("list-artwork-views", []) => {
            json!({"revision":revision,"views":read()?.document.inspect_artwork_views()})
        }
        ("edit-artwork-view", [input]) => {
            if input.len() > 4096 {
                return Err("Saved artwork view edits are limited to 4096 bytes".into());
            }
            let edit: ArtworkViewEdit = serde_json::from_str(input)
                .map_err(|error| format!("Invalid saved artwork view edit: {error}"))?;
            let saved = file
                .update(Some(revision), ProjectEdit::ArtworkView(edit))
                .map_err(|error| error.to_string())?;
            json!({"revision":saved.revision,"views":saved.document.inspect_artwork_views()})
        }
        ("proof-artwork-view", [name, output]) => {
            let bytes = read()?
                .write_artwork_view(Path::new(output), name)
                .map_err(|error| error.to_string())?;
            json!({"revision":revision,"name":name,"path":output,"bytes":bytes})
        }
        _ => return Err(syntax()),
    };
    Ok(Some(data))
}
