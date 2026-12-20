use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-distinct-rows", "distinct-rows"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET RANGE --key COLUMN [--key COLUMN …] [--header] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("sheet","sheet-id",true),
                     argument("range","a1-worksheet-range",true)],
        "options":[option("key","worksheet-column (repeatable)",true),
                   option("header","boolean",false),option("if-revision","nonnegative-integer",true)],
        "behavior":"Keep the first row with each combination of keys. Compact survivors inside the selected rectangle and clear its vacated tail. Direct styles and original typed inputs move with survivors. Preview shows original rows, matching first occurrences, destination rows and changed formula results. Apply saves one undoable edit.",
        "limits":"At least two data rows, up to 4,096 selected cells and 4 unique keys. Compare calculated values as case-insensitive scalar text without trimming. For example, 2 matches text 2, but not text 02 or 2.0. Blanks and empty text match. Formula source text stays verbatim, so references can recalculate. Hidden rows, merge imports, tables, pivot output, array spills, error-valued keys and surviving keys that change when moved are refused.",
        "examples":[format!("liris docs {verb} stock.json sheet-1 A1:C7 --header --key A --key B --if-revision 7")],
        "batch_example":[{"op":"distinct_rows","sheet":"sheet-1","range":"A1:C7","header":true,"keys":["A","B"]}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, sheet, range, rest @ ..] = args else {
        return Err("Provide PROJECT SHEET RANGE --key COLUMN --if-revision N".into());
    };
    let mut header = false;
    let mut revision = None;
    let mut keys = Vec::new();
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--header" if !header => header = true,
            "--key" if keys.len() < 4 => keys.push(rest.next().ok_or("Use --key COLUMN")?),
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    rest.next()
                        .ok_or("Specify --if-revision N")?
                        .parse::<u64>()
                        .map_err(|_| "Invalid revision")?,
                );
            }
            _ => {
                return Err(
                    "Use up to four --key COLUMN options, --if-revision N and optionally --header"
                        .into(),
                );
            }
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
    if verb == "preview-distinct-rows" {
        let mut preview = before.document.preview_distinct_rows(request)?;
        preview["revision"] = json!(revision);
        return Ok(Some(preview));
    }
    request["op"] = json!("distinct_rows");
    let batch = EditBatch::try_from(vec![request]).map_err(|error| error.to_string())?;
    let after = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":after.revision,"sheet":sheet,"range":range}),
    ))
}
