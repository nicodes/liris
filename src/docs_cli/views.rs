use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-sheet-views",
    "save-sheet-view",
    "replace-sheet-view",
    "rename-sheet-view",
    "delete-sheet-view",
    "preview-sheet-view",
    "restore-sheet-view",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("sheet", "sheet-id", true),
    ];
    let read = verb == "read-sheet-views";
    let named = matches!(verb, "save-sheet-view" | "rename-sheet-view");
    let (id, example_id) = if read {
        ("", "")
    } else {
        arguments.push(argument("id", "sheet-view-id", true));
        (" ID", " north")
    };
    let (name, example_name) = if named {
        arguments.push(argument("name", "text", true));
        (" NAME", " 'North inventory'")
    } else {
        ("", "")
    };
    let behavior = match verb {
        "read-sheet-views" => {
            "List the selected worksheet's native saved views and its active settings."
        }
        "save-sheet-view" => {
            "Capture the current frozen panes and AutoFilter definition under a new stable ID and distinct name."
        }
        "replace-sheet-view" => {
            "Capture the current panes and filter using an existing view's ID and name."
        }
        "rename-sheet-view" => "Change a saved view's name while retaining its ID and settings.",
        "delete-sheet-view" => {
            "Remove the saved view while leaving the active panes and filter intact."
        }
        "preview-sheet-view" => {
            "Compare active and proposed panes and row visibility using current worksheet formulas and values."
        }
        _ => {
            "Restore the saved panes and filter as one undoable edit, with criteria evaluated against current worksheet data."
        }
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris docs {verb} PROJECT SHEET{id}{name} --if-revision N"),
        "arguments":arguments,"options":[option("if-revision","nonnegative-integer",true)],
        "behavior":behavior,
        "limits":"Up to 16 views per worksheet, with a 256 KiB workbook definition limit. A view is local to its worksheet and stores panes and filter criteria only. Named views stay in the native project. XLSX exports active supported panes and filters. Zoom, selection, cells, formatting, charts and manually hidden rows are outside the view.",
        "examples":[format!("liris docs {verb} inventory.json sheet-1{example_id}{example_name} --if-revision 7")],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, sheet, positional @ .., flag, revision] = args else {
        return Err("Provide PROJECT SHEET and --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Specify --if-revision N".into());
    }
    let rev: u64 = revision.parse().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let current = project.read().map_err(|error| error.to_string())?;
    if current.revision != rev {
        return Err(ProjectError::Conflict {
            current_revision: current.revision,
        }
        .to_string());
    }
    let mut report = match (verb, positional) {
        ("read-sheet-views", []) => current.document.sheet_views(sheet)?,
        ("preview-sheet-view", [id]) => current.document.preview_sheet_view(sheet, id)?,
        ("save-sheet-view" | "rename-sheet-view", [id, name]) => update(
            &project,
            rev,
            sheet,
            json!({
                "action": if verb == "save-sheet-view" {"save"} else {"rename"},
                "id":id,"name":name,
            }),
        )?,
        ("replace-sheet-view" | "delete-sheet-view" | "restore-sheet-view", [id]) => {
            let action = verb.split_once('-').expect("known sheet view verb").0;
            update(&project, rev, sheet, json!({"action":action,"id":id}))?
        }
        _ => return Err(format!("Wrong arguments. Run liris docs describe {verb}")),
    };
    if report.get("revision").is_none() {
        report["revision"] = json!(rev);
    }
    Ok(Some(report))
}

fn update(project: &ProjectFile, rev: u64, sheet: &str, edit: Value) -> Result<Value> {
    let batch = EditBatch::try_from(vec![json!({"op":"sheet_view","sheet":sheet,"edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(rev), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let mut report = saved.document.sheet_views(sheet)?;
    report["revision"] = json!(saved.revision);
    Ok(report)
}
