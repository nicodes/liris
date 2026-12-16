use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &["read-workbook-macros", "remove-workbook-macros"];
pub(super) const XLSM_MEDIA_TYPE: &str = "application/vnd.ms-excel.sheet.macroEnabled.12";

pub(super) fn help() -> Value {
    json!({
        "xlsm":"XLSM keeps editable worksheet data and supported Excel features with an optional opaque VBA project. Use --preserve-vba for importing or exporting a workbook that contains VBA. A macro project remains binary data throughout editing and export.",
        "binding":"VBA workbook and worksheet code names and the worksheet roster remain associated with the bytes. Remove the retained project before changing the roster or exporting XLSX. Read-workbook-macros reports the byte count, SHA-256 digest and bindings. Removing the project is undoable.",
        "scope":"Only one standard unsigned xl/vbaProject.bin part can be retained. The VBA part, content type and internal workbook relationship must agree. Retained VBA workbooks require visible worksheets. External resources, signatures, VBA sidecars, data connections, active controls and Excel 4 macro worksheets are unsupported.",
        "ods":"Data-only ODS import keeps named sheets, literal text, booleans and finite numbers, including saved formula results. Formulas are omitted. Dates and durations become numeric serials. Percentage and USD formats follow the saved value type. Charts, pictures, source styles and named expressions do not transfer. Export the result as XLSX, XLSM or delimited values. ODS is import-only.",
        "limits":{"input_bytes":liris::XLSX_IMPORT_MAX_BYTES,"expanded_bytes":33554432,"vba_bytes":liris::XLSM_VBA_MAX_BYTES},
        "examples":["liris docs import survey.json field.xlsm --preserve-vba", "liris docs read-workbook-macros survey.json --if-revision 2", "liris docs export survey.json field.xlsm --preserve-vba", "liris docs remove-workbook-macros survey.json --if-revision 2", "liris docs import static.json measurements.ods"],
        "batch_example":[{"op":"remove_workbook_macros"}]
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris docs {verb} FILE [--if-revision N]"),
        "arguments":[argument("file","project-file",true)],
        "options":[option("if-revision","nonnegative-integer",false)],
        "examples":[format!("liris docs {verb} survey.json --if-revision 2")],
        "workbook_exchange":help(),
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (path, revision) = match args {
        [path] => (path, None),
        [path, flag, revision] if flag == "--if-revision" => (
            path,
            Some(revision.parse::<u64>().map_err(|_| "Invalid revision")?),
        ),
        _ => return Err(format!("Expected liris docs {verb} FILE [--if-revision N]")),
    };
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "read-workbook-macros" {
        let mut result = snapshot.document.workbook_macros();
        result["revision"] = json!(snapshot.revision);
        return Ok(Some(result));
    }
    let batch = EditBatch::try_from(vec![json!({"op":"remove_workbook_macros"})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"retained":false}),
    ))
}
