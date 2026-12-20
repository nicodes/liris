use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-freeze-panes",
    "set-freeze-panes",
    "clear-freeze-panes",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("sheet", "sheet-id", true),
    ];
    let range = if verb == "set-freeze-panes" {
        arguments.push(argument("anchor", "a1-worksheet-address", true));
        " ANCHOR"
    } else {
        ""
    };
    let example = if range.is_empty() { "" } else { " C3" };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET{range} --if-revision N"),
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",true)],
        "behavior":"Freeze the leading rows above and columns left of one sheet anchor. A1 clears both, A2 keeps the top row and B1 keeps the first column. Read reports the saved boundary and any omitted XLSX pane layout.",
        "limits":"Saved per sheet. XLSX exchanges ordinary frozen panes. Split, combined split/frozen or ambiguous views are omitted on import with a sheet diagnostic.",
        "examples":[format!("liris docs {verb} budget.json sheet-1{example} --if-revision 8")],
        "batch_example":[{"op":"set_freeze_panes","sheet":"sheet-1","anchor":"C3"}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (file, sheet, anchor, flags) = match (verb, args) {
        ("set-freeze-panes", [file, sheet, anchor, flags @ ..]) => {
            (file, sheet, Some(anchor.as_str()), flags)
        }
        ("read-freeze-panes" | "clear-freeze-panes", [file, sheet, flags @ ..]) => {
            (file, sheet, None, flags)
        }
        _ => return Err("Provide PROJECT SHEET, an A1 anchor for set, and --if-revision N".into()),
    };
    let [flag, revision] = flags else {
        return Err("Specify --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Specify --if-revision N".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let before = project.read().map_err(|error| error.to_string())?;
    if before.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let after = if verb == "read-freeze-panes" {
        before
    } else {
        let batch = EditBatch::try_from(vec![
            json!({"op":"set_freeze_panes","sheet":sheet,"anchor":anchor}),
        ])
        .map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    };
    let mut report = after.document.sheet_freeze_panes(sheet)?;
    report["revision"] = json!(after.revision);
    Ok(Some(report))
}
