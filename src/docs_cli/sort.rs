use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-sort-range", "sort-range"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET RANGE --key COLUMN:asc|desc [--key COLUMN:asc|desc …] [--header] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("sheet","sheet-id",true),
                     argument("range","a1-worksheet-range",true)],
        "options":[option("key","column-and-direction (repeatable)",true),
                   option("header","boolean",false),option("if-revision","nonnegative-integer",true)],
        "behavior":"Sort rows inside one rectangular range. Keys use worksheet column letters in priority order; ties keep original order. Ascending groups numbers, case-insensitive text and booleans. Descending reverses the comparison. Blanks stay last. The preview maps original and destination row numbers; apply saves one undoable edit.",
        "limits":"At least two data rows, up to 4,096 selected cells and 4 keys. Direct styles and typed inputs move with each row. Relative formula rows shift; anchored rows stay fixed. Cell inputs outside the range stay in place and formulas can recalculate. Hidden rows, merged-sheet imports, tables, pivot output, array spills and calculated sort keys that cannot retain their values are refused.",
        "examples":[format!("liris docs {verb} stock.json sheet-1 A1:E6 --header --key B:asc --key C:desc --if-revision 7")],
        "batch_example":[{"op":"sort_range","sheet":"sheet-1","range":"A1:E6","header":true,
                          "keys":[{"column":"B","order":"asc"},{"column":"C","order":"desc"}]}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, sheet, range, rest @ ..] = args else {
        return Err("Provide PROJECT SHEET RANGE --key COLUMN:asc|desc --if-revision N".into());
    };
    let mut header = false;
    let mut revision = None;
    let mut keys = Vec::new();
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--header" if !header => header = true,
            "--key" if keys.len() < 4 => {
                let (column, order) = rest.next().and_then(|key| key.split_once(':'))
                    .filter(|(_,order)| matches!(*order,"asc"|"desc"))
                    .ok_or("Use --key COLUMN:asc or --key COLUMN:desc")?;
                keys.push(json!({"column":column,"order":order}));
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(rest.next().ok_or("Specify --if-revision N")?
                    .parse::<u64>().map_err(|_| "Invalid revision")?);
            }
            _ => return Err("Use up to four --key COLUMN:asc|desc options, --if-revision N and optionally --header".into()),
        }
    }
    let revision = revision.ok_or("Specify --if-revision N")?;
    let project = ProjectFile::new(file);
    let before = project.read().map_err(|error| error.to_string())?;
    if before.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let mut request = json!({"sheet":sheet,"range":range,"header":header,"keys":keys});
    if verb == "preview-sort-range" {
        let mut preview = before.document.preview_sort_range(request)?;
        preview["revision"] = json!(revision);
        return Ok(Some(preview));
    }
    request["op"] = json!("sort_range");
    let batch = EditBatch::try_from(vec![request]).map_err(|error| error.to_string())?;
    let after = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":after.revision,"sheet":sheet,"range":range}),
    ))
}
