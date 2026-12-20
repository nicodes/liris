use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-range-filter",
    "set-range-filter",
    "clear-range-filter",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let set = verb == "set-range-filter";
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("sheet", "sheet-id", true),
    ];
    let definition = json!({
        "range":"A1:C6",
        "criteria":[
            {"column":"B","condition":{"kind":"text","values":["North"]}},
            {"column":"C","condition":{"kind":"number","operator":"greater_than","value":3}}
        ],
    });
    if set {
        arguments.push(argument("definition", "worksheet-filter-json", true));
    }
    let example = if set {
        format!(" '{definition}'")
    } else {
        String::new()
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET{} --if-revision N", if set {" DEFINITION_JSON"} else {""}),
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",true)],
        "behavior":"Save or inspect one worksheet range filter. Criteria use absolute column letters and AND across columns. The first row of the filter range stays a header. Read lists the original one-based visible data rows, excluded rows, and independently hidden rows. Clear removes only the worksheet filter. Apply and clear participate in project undo.",
        "limits":"At most 16 criteria columns, 32 single-line text choices per column. Text matches use Unicode lowercase equality; text choices and optional blanks are alternatives. Numeric operators: equal, not_equal, less_than, less_than_or_equal, greater_than, greater_than_or_equal. Numbers use actual numeric values and formulas use calculated results. Errors never match. No sort or table filters, date groups, colors, or worksheet filters on a sheet with pivots. Worksheet filters and row visibility exchange in XLSX; CSV/TSV include all data.",
        "examples":[format!("liris docs {verb} inventory.json sheet-1{example} --if-revision 8")],
        "batch_example":[{"op":"set_range_filter","sheet":"sheet-1","filter":definition}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (file, sheet, definition, flags) = match (verb, args) {
        ("set-range-filter", [file, sheet, definition, flags @ ..]) => {
            (file, sheet, Some(definition), flags)
        }
        ("read-range-filter" | "clear-range-filter", [file, sheet, flags @ ..]) => {
            (file, sheet, None, flags)
        }
        _ => {
            return Err(
                "Provide PROJECT SHEET, a filter definition for set, and --if-revision N".into(),
            );
        }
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
    let after = if verb == "read-range-filter" {
        before
    } else {
        let definition = definition
            .map(|definition| {
                if definition.len() > 192 * 1024 {
                    return Err("Worksheet filter JSON exceeds 192 KiB".into());
                }
                let parsed: Value = serde_json::from_str(definition)
                    .map_err(|error| format!("Invalid worksheet filter JSON: {error}"))?;
                if !parsed.is_object() {
                    return Err("Provide a worksheet filter JSON object".into());
                }
                Ok::<_, String>(parsed)
            })
            .transpose()?;
        let batch = EditBatch::try_from(vec![
            json!({"op":"set_range_filter","sheet":sheet,"filter":definition}),
        ])
        .map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    };
    let mut report = after.document.sheet_range_filter(sheet)?;
    report["revision"] = json!(after.revision);
    Ok(Some(report))
}
