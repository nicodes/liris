use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-fill-down", "fill-down"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} PROJECT SHEET RANGE --if-revision N [--overwrite]"),
        "arguments":[argument("project","project-file",true),argument("sheet","sheet-id",true),
                     argument("range","a1-worksheet-range",true)],
        "options":[option("if-revision","nonnegative-integer",true),option("overwrite","boolean",false)],
        "behavior":"Copy each first-row cell down its own column, including its direct cell formatting and original input type. Relative rows in formulas shift; locked rows and both absolute and relative columns keep their column. Preview reports exact changed addresses, before/after values and direct styles, and destinations requiring overwrite. Apply saves one undoable edit.",
        "limits":"Select 2 or more rows and up to 4,096 cells. Use --overwrite only after reviewing occupied destinations, including styled blanks. Blank source cells can clear destinations. Hidden rows, spill arrays, table headers, pivot output and translations outside the grid are refused. Conditional formatting rules and list validation stay in place.",
        "examples":[format!("liris docs {verb} inventory.json sheet-1 D2:E6 --if-revision 7 --overwrite")],
        "batch_example":[{"op":"fill_down","sheet":"sheet-1","range":"D2:E6","overwrite":true}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, sheet, range, rest @ ..] = args else {
        return Err("Provide PROJECT SHEET RANGE --if-revision N [--overwrite]".into());
    };
    let mut overwrite = false;
    let mut revision = None;
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--overwrite" if !overwrite => overwrite = true,
            "--if-revision" if revision.is_none() => {
                revision = Some(
                    rest.next()
                        .ok_or("Specify --if-revision N")?
                        .parse::<u64>()
                        .map_err(|_| "Invalid revision")?,
                );
            }
            _ => return Err("Use --if-revision N and optionally --overwrite".into()),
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
    if verb == "preview-fill-down" {
        let mut report = before.document.preview_fill_down(sheet, range, overwrite)?;
        report["revision"] = json!(revision);
        return Ok(Some(report));
    }
    let batch = EditBatch::try_from(vec![
        json!({"op":"fill_down","sheet":sheet,"range":range,"overwrite":overwrite}),
    ])
    .map_err(|error| error.to_string())?;
    let after = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":after.revision,"sheet":sheet,"range":range,"overwrite":overwrite}),
    ))
}
