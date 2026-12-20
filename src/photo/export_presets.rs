use std::io::{self, Read};

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-photo-export-presets",
    "read-photo-export-preset",
    "save-photo-export-preset",
    "rename-photo-export-preset",
    "delete-photo-export-preset",
];

pub(crate) fn describe(verb: &str) -> Value {
    let (suffix, example, behavior) = match verb {
        "list-photo-export-presets" => (
            "",
            "",
            "List all project-local presets and their numbered output defaults.",
        ),
        "read-photo-export-preset" => (
            " ID",
            " proof",
            "Inspect one preset's saved defaults by ID.",
        ),
        "save-photo-export-preset" => (
            " ID NAME SETTINGS_JSON|-",
            r#" proof 'Web proof' '{"prefix":"proof","start":7,"padding":2,"max_edge":1200,"format":"jpeg","quality":85}'"#,
            "Save one new named preset. IDs and names must be unique; export settings omit paths and photo IDs.",
        ),
        "rename-photo-export-preset" => (
            " ID NAME",
            " proof 'Client proof'",
            "Change the preset display name while preserving the ID and settings.",
        ),
        _ => (
            " ID",
            " proof",
            "Remove the saved defaults without removing photos or exported files.",
        ),
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if verb != "list-photo-export-presets" {
        arguments.push(argument("id", "photo-export-preset-id", true));
    }
    if matches!(
        verb,
        "save-photo-export-preset" | "rename-photo-export-preset"
    ) {
        arguments.push(argument("name", "display-name", true));
    }
    if verb == "save-photo-export-preset" {
        arguments.push(argument(
            "settings",
            "numbered-export-settings-json-or-stdin",
            true,
        ));
    }
    json!({
        "verb":verb,"syntax":format!("liris photo {verb} PROJECT{suffix} --if-revision N"),
        "arguments":arguments,"options":[option("if-revision","nonnegative-integer",true)],
        "behavior":behavior,
        "usage":"Review with photo preview-collection-export --preset ID --ids JSON and export with the same selection, current revision and chosen destination.",
        "limits":{"presets":liris::PHOTO_EXPORT_MAX_PRESETS},
        "examples":[format!("liris photo {verb} library.json{example} --if-revision 3")],
    })
}

pub(super) fn json_input(text: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if text == "-" {
        io::stdin()
            .lock()
            .take(8193)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
    } else {
        bytes.extend_from_slice(text.as_bytes());
    }
    if bytes.len() > 8192 {
        return Err("Photo export JSON must fit in 8 KiB".into());
    }
    Ok(bytes)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, fields @ .., flag, revision] = args else {
        return Err("Provide the project and --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Specify --if-revision N after the preset arguments".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let edit = match (verb, fields) {
        ("list-photo-export-presets", []) | ("read-photo-export-preset", [_]) => {
            let mut result = snapshot
                .document
                .photo_export_presets(fields.first().map(String::as_str))?;
            result["revision"] = json!(revision);
            return Ok(Some(result));
        }
        ("save-photo-export-preset", [id, name, settings]) => {
            let settings =
                serde_json::from_slice::<liris::PhotoExportDefaults>(&json_input(settings)?)
                    .map_err(|error| format!("Invalid preset settings: {error}"))?;
            json!({"action":"save","id":id,"name":name,"settings":settings})
        }
        ("rename-photo-export-preset", [id, name]) => {
            json!({"action":"rename","id":id,"name":name})
        }
        ("delete-photo-export-preset", [id]) => json!({"action":"delete","id":id}),
        _ => {
            return Err(format!(
                "Expected {}",
                describe(verb)["syntax"].as_str().unwrap_or(verb)
            ));
        }
    };
    let batch = EditBatch::try_from(vec![json!({"op":"edit_photo_export_preset","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let mut result = saved.document.photo_export_presets(None)?;
    result["revision"] = json!(saved.revision);
    Ok(Some(result))
}
