use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-sparklines",
    "preview-sparklines",
    "set-sparklines",
    "remove-sparklines",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (behavior, description) = match verb {
        "read-sparklines" => (
            "List worksheet sparklines with live calculated samples and native chart coordinates.",
            "",
        ),
        "preview-sparklines" => (
            "Review a set or removal against the guarded revision, with exact before and after samples and geometry.",
            r#" '{"action":"set","charts":[{"cell":"E1","range":"A1:D1","kind":"line","markers":true}]}'"#,
        ),
        "set-sparklines" => (
            "Create or replace one or more in-cell charts as one undoable edit.",
            r#" '[{"cell":"E1","range":"A1:D1","kind":"line","markers":true}]'"#,
        ),
        "remove-sparklines" => (
            "Remove one or more in-cell charts without changing worksheet cells or formulas.",
            r#" '["E1"]'"#,
        ),
        _ => return None,
    };
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("sheet", "sheet-id", true),
    ];
    if !description.is_empty() {
        arguments.push(argument("spec", "json", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET{} --if-revision N",
            if description.is_empty() { "" } else { " SPEC" }),
        "arguments":arguments,"options":[option("if-revision","nonnegative-integer",true)],
        "behavior":behavior,
        "spec":{
            "preview":"An object with action=set and charts, or action=remove and cells",
            "set":"Array of {cell,range,kind,markers?}. Kind is line, column or win_loss. Markers are optional for line only.",
            "remove":"Array of destination addresses",
        },
        "limits":"64 destinations per sheet, 2–128 cells in each same-sheet row/column, 16,384 workbook samples. Destinations must be blank, outside their source and free of formula spills. Text, errors and blanks are gaps. Hidden rows are excluded. XLSX supports the default same-sheet sparkline subset. Theme Accent 1 is retained as a slot and normalized to the receiving application’s default theme on export. Sort and deduplication cannot move sparkline destinations. CSV/TSV refuse to omit these charts.",
        "examples":[format!("liris docs {verb} trends.json sheet-1{description} --if-revision 2")],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, sheet, positional @ .., flag, revision] = args else {
        return Err("Provide PROJECT SHEET and --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Specify --if-revision N".into());
    }
    let revision: u64 = revision.parse().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let current = project.read().map_err(|error| error.to_string())?;
    if current.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: current.revision,
        }
        .to_string());
    }
    if verb == "read-sparklines" && positional.is_empty() {
        let mut result = current.document.sheet_sparklines(sheet)?;
        result["revision"] = json!(revision);
        return Ok(Some(result));
    }
    let [spec] = positional else {
        return Err(format!("Wrong arguments. Run liris docs describe {verb}"));
    };
    if spec.len() > 16_384 {
        return Err("Sparkline specification exceeds 16 KiB".into());
    }
    let spec: Value = serde_json::from_str(spec).map_err(|error| error.to_string())?;
    let edit = match verb {
        "preview-sparklines" => spec,
        "set-sparklines" => json!({"action":"set","charts":spec}),
        "remove-sparklines" => json!({"action":"remove","cells":spec}),
        _ => return Err(format!("Wrong arguments. Run liris docs describe {verb}")),
    };
    let change = json!({"sheet":sheet,"edit":edit});
    let mut report = current.document.preview_sparklines(change.clone())?;
    let final_revision = if verb == "preview-sparklines" {
        revision
    } else {
        let mut change = change;
        change["op"] = json!("sparkline");
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    report["revision"] = json!(final_revision);
    Ok(Some(report))
}
