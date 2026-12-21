use liris::clip_label_presets::{Edit, LabelPreset, MAX_BYTES};
use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-label-presets",
    "preview-label-preset",
    "edit-label-preset",
    "export-label-preset",
    "preview-import-label-preset",
    "import-label-preset",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let (extra, kind, example) = match verb {
        "read-label-presets" => ("", "", ""),
        "export-label-preset" => ("ID", "custom-label-preset-id", " pickup"),
        "preview-import-label-preset" | "import-label-preset" => (
            "INPUT.json|-",
            "version-1-label-preset-file-or-stdin",
            " pickup.json",
        ),
        _ => (
            "EDIT_JSON|-",
            "label-preset-edit-json-or-stdin",
            r#" '{"kind":"activate","id":"pickup"}'"#,
        ),
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if !extra.is_empty() {
        arguments.push(argument("input", kind, true));
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT {extra} --if-revision N"),
        "arguments":arguments,"options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} edit.json{example} --if-revision 4")],
        "scope":"Project-local editorial names and #RRGGBB colors for stable built-in label IDs. Sparse overrides fall back to the default palette. Activation changes display names and swatches only. Clip IDs, saved label IDs and rendered picture and sound remain unchanged. Activate another preset before deleting the active one.",
        "exports":"Portable version 1 JSON on stdout. Imported IDs/names cannot overwrite existing presets. The Default palette is built in.",
        "operations":[{"kind":"save","preset":{"version":1,"id":"pickup","name":"Pickup notes",
            "swatches":[{"id":"rose","name":"Review","color":"#4786b7"}]}},
            {"kind":"activate","id":"pickup"},{"kind":"delete","id":"pickup"}],
        "batch_example":[{"op":"edit_label_preset","edit":{"kind":"activate","id":"pickup"}}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (file, input, flag, revision) = match (verb, args) {
        ("read-label-presets", [file, flag, revision]) => (file, None, flag, revision),
        (verb, [file, input, flag, revision]) if verb != "read-label-presets" => {
            (file, Some(input.as_str()), flag, revision)
        }
        _ => {
            return Err(format!(
                "Run liris video describe {verb} for the expected arguments"
            ));
        }
    };
    if flag != "--if-revision" {
        return Err("Supply --if-revision N".into());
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
    if verb == "read-label-presets" {
        return Ok(Some(
            json!({"revision":revision,"library":snapshot.document.read_label_presets()}),
        ));
    }
    let input = input.expect("validated required input");
    if verb == "export-label-preset" {
        return Ok(Some(
            serde_json::to_value(snapshot.document.export_label_preset(input)?)
                .map_err(|error| error.to_string())?,
        ));
    }
    let edit: Edit = if verb.ends_with("import-label-preset") {
        let bytes = crate::read_source(input, MAX_BYTES, "label preset")?;
        let preset: LabelPreset = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid label preset: {error}"))?;
        Edit::Save {
            preset,
            replace: false,
        }
    } else {
        let read;
        let bytes = if input == "-" {
            read = crate::read_source("-", MAX_BYTES, "label preset edit")?;
            read.as_slice()
        } else {
            if input.len() > MAX_BYTES {
                return Err("Label preset edit exceeds 16 KiB".into());
            }
            input.as_bytes()
        };
        serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid label preset edit: {error}"))?
    };
    let plan = snapshot.document.preview_label_preset(edit.clone())?;
    let revision = if verb.starts_with("preview-") {
        revision
    } else {
        let batch = EditBatch::try_from(vec![json!({"op":"edit_label_preset","edit":edit})])
            .map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    Ok(Some(json!({"revision":revision,"plan":plan})))
}
