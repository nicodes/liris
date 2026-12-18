use liris::{ProjectError, ProjectFile, Snapshot};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const FUNCTIONS: &[&str] = &[
    "sum",
    "count",
    "average",
    "min",
    "max",
    "product",
    "count-numbers",
    "distinct-count",
];

pub(crate) const SORTS: &[&str] = &[
    "label-asc",
    "label-desc",
    "source",
    "total-asc",
    "total-desc",
];
pub(crate) const TOTALS: &[&str] = &["on", "off", "rows", "columns"];
pub(crate) const DETAILS_FLAGS: &[(&str, &str)] =
    &[("into", "new-sheet-id"), ("name", "new-sheet-name")];

pub(crate) const FLAGS: &[(&str, &str)] = &[
    ("range", "cell-range"),
    ("table", "table-id"),
    ("at", "cell-address"),
    ("rows", "header-name"),
    ("columns", "header-name-or-empty"),
    ("values", "header-name"),
    ("function", "aggregation"),
    ("row-sort", "pivot-sort"),
    ("column-sort", "pivot-sort"),
    ("row-items", "display-labels-json-or-all"),
    ("column-items", "display-labels-json-or-all"),
    ("grand-totals", "pivot-totals"),
];

pub(crate) fn help() -> Value {
    json!({
        "limits":{"maximum_pivots_per_workbook":liris::GRID_MAX_PIVOTS,
            "maximum_source_cells":liris::GRID_MAX_CELLS,
            "maximum_output_cells":liris::GRID_MAX_CELLS},
        "functions":FUNCTIONS,
        "grouping":"Text groups ignore case and keep the first spelling. Default sorting puts numbers before text and blank groups last.",
        "counting":"Count and Distinct-count include nonblank errors. Count-numbers counts numeric values.",
        "defaults":{"function":"sum","columns":null,"row_sort":"label-asc","column_sort":"label-asc","grand_totals":true,"grand_totals_mode":"on"},
        "sort":{"options":SORTS,"behavior":"Sort labels, preserve source order, or sort the selected aggregation. Aggregate ties use label order in the same direction. Errors sort last."},
        "items":"Use --row-items and --column-items with a JSON array of display labels or all to clear. Matching ignores case. Use (blank) for blank cells. Distinct typed groups can share a matching label.",
        "totals":{"options":TOTALS,"behavior":"Rows shows totals at right when columns are grouped. Columns shows totals below the report. Totals aggregate the filtered source records."},
        "fields":"Rows, columns and values select unique text headers on the same sheet, ignoring case. Use --columns '' to clear column grouping.",
        "source":"Use --range or --table. --table copies the named table's current range and guards its revision. Later table resizing does not change the pivot's source range.",
        "output":"The report reserves the rectangular output starting at --at, including blank intersections. The destination must be free of cells, spills, tables and other pivots, and outside the source. Cell styles can be applied to the report.",
        "refresh":"Source edits leave the saved report in place. Use refresh-pivot to recalculate or set-pivot to change settings and rebuild. Remove-pivot clears the report cells.",
        "state":"Inspect docs.sheets[].pivots for settings. Read-pivot returns the saved report's live grid cell objects, including report headers and totals.",
        "details":"Read-pivot-details returns calculated source records for a report value or grand total. Show-pivot-details creates an ordinary values sheet before the source sheet and requires --if-revision. Refresh stale reports before showing details.",
        "scope":"XLSX, CSV and TSV export report cells. Native projects retain sort, filters and totals. Details sheets export as ordinary cells. Editable pivot objects, slicers and nested grouping are outside interchange scope."
    })
}

pub(crate) fn change(
    project: &ProjectFile,
    expected: &mut Option<u64>,
    verb: &str,
    args: &[String],
) -> Result<Value> {
    let mut edit = super::range_object_change(verb, args, FLAGS)?;
    for key in ["row_items", "column_items"] {
        if let Some(text) = edit.get(key).and_then(Value::as_str) {
            let items = if text == "all" {
                Vec::new()
            } else {
                serde_json::from_str::<Vec<String>>(text).map_err(|error| {
                    format!(
                        "Expected a JSON array of display labels or all for --{}: {error}",
                        key.replace('_', "-")
                    )
                })?
            };
            edit[key] = json!(items);
        }
    }
    if verb == "add-pivot" {
        for field in ["at", "rows", "values"] {
            if edit.get(field).is_none() {
                return Err(format!("add-pivot requires --{field}"));
            }
        }
    }
    if let Some(table) = edit.as_object_mut().unwrap().remove("table") {
        if edit.get("range").is_some() {
            return Err("Supply only one of --table or --range".into());
        }
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if expected.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        let table = snapshot
            .document
            .sheet_table(edit["sheet"].as_str().unwrap(), table.as_str().unwrap())?;
        edit["range"] = table["table"]["range"].clone();
        *expected = Some(snapshot.revision);
    }
    edit["op"] = json!(verb.replace('-', "_"));
    Ok(edit)
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [sheet, id] = args else {
        return Err("Expected liris docs read-pivot PROJECT SHEET ID".into());
    };
    let mut result = snapshot.document.sheet_pivot(sheet, id)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(crate) fn details(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [sheet, id, cell] = args else {
        return Err("Expected liris docs read-pivot-details PROJECT SHEET ID CELL".into());
    };
    let mut result = snapshot.document.sheet_pivot_details(sheet, id, cell)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(crate) fn show_details(args: &[String], expected: Option<u64>) -> Result<Value> {
    let [sheet, id, cell, flags @ ..] = args else {
        return Err("Expected liris docs show-pivot-details PROJECT SHEET ID CELL --into SHEET_ID --if-revision N".into());
    };
    if expected.is_none() {
        return Err("show-pivot-details requires --if-revision N".into());
    }
    let args = [sheet.clone(), id.clone()]
        .into_iter()
        .chain(flags.iter().cloned())
        .collect::<Vec<_>>();
    let mut edit = super::range_object_change("show-pivot-details", &args, DETAILS_FLAGS)?;
    if edit.get("into").is_none() {
        return Err("show-pivot-details requires --into SHEET_ID".into());
    }
    edit["op"] = json!("show_pivot_details");
    edit["cell"] = json!(cell);
    Ok(edit)
}
