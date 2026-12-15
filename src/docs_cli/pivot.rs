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

pub(crate) const FLAGS: &[(&str, &str)] = &[
    ("range", "cell-range"),
    ("table", "table-id"),
    ("at", "cell-address"),
    ("rows", "header-name"),
    ("columns", "header-name-or-empty"),
    ("values", "header-name"),
    ("function", "aggregation"),
];

pub(crate) fn help() -> Value {
    json!({
        "limits":{"maximum_pivots_per_workbook":liris::GRID_MAX_PIVOTS,
            "maximum_source_cells":liris::GRID_MAX_CELLS,
            "maximum_output_cells":liris::GRID_MAX_CELLS},
        "functions":FUNCTIONS,
        "grouping":"Text groups ignore case and keep the first spelling. Numeric labels sort before text, and blank groups come last. Grand totals aggregate source rows. Aggregation errors are stored as spreadsheet errors.",
        "counting":"Count counts nonblank values, and Distinct-count counts unique nonblank values. Both ignore errors. Count-numbers counts numeric values.",
        "defaults":{"function":"sum","columns":null,"grand_totals":true},
        "fields":"Rows, columns and values select unique text headers on the same sheet, ignoring case. Use --columns '' to clear column grouping.",
        "source":"Use --range or --table. --table copies the named table's current range and guards its revision. Later table resizing does not change the pivot's source range.",
        "output":"The report reserves the rectangular output starting at --at, including blank intersections. The destination must be free of cells, spills, tables and other pivots, and outside the source. Cell styles can be applied to the report.",
        "refresh":"Source edits leave the saved report in place. Use refresh-pivot to recalculate or set-pivot to change settings and rebuild. Remove-pivot clears the report cells.",
        "state":"Inspect docs.sheets[].pivots for settings. Read-pivot returns the saved report's live grid cell objects, including report headers and totals.",
        "scope":"XLSX, CSV and TSV export the report cells. Pivot definitions, slicers and nested grouping are outside interchange scope."
    })
}

pub(crate) fn change(
    project: &ProjectFile,
    expected: &mut Option<u64>,
    verb: &str,
    args: &[String],
) -> Result<Value> {
    let mut edit = super::range_object_change(verb, args, FLAGS)?;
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
