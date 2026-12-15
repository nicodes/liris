use liris::Snapshot;
use serde_json::{Value, json};

use crate::Result;

pub(crate) const FLAGS: &[(&str, &str)] = &[
    ("range", "cell-range"),
    ("name", "table-name"),
    ("style", "table-style"),
    ("banded-rows", "boolean"),
    ("banded-columns", "boolean"),
    ("first-column", "boolean"),
    ("last-column", "boolean"),
];

pub(crate) fn help() -> Value {
    json!({
        "limits":{
            "maximum_tables_per_workbook":liris::GRID_MAX_TABLES,
            "maximum_cells_per_table":liris::GRID_MAX_CELLS,
            "maximum_table_name_bytes":liris::GRID_MAX_TABLE_NAME_BYTES,
            "maximum_column_header_bytes":liris::GRID_MAX_TABLE_HEADER_BYTES
        },
        "styles":liris::GRID_TABLE_STYLES,
        "defaults":{
            "name":"first free Table1, Table2, …","style":"TableStyleMedium2",
            "banded_rows":true,"banded_columns":false,"first_column":false,"last_column":false
        },
        "range":"Use an existing header row and at least one data row. Tables on the same sheet cannot overlap. Resize must keep the top row and overlap the current range.",
        "names":"Table names are workbook-unique, ignoring case. Start with an ASCII letter or underscore and use only ASCII letters, digits, underscores or periods. Cell references and the reserved names R and C are invalid.",
        "headers":"Header cells become literal text. Blank headers get ColumnN names and duplicate names receive numeric suffixes. Headers cannot contain a formula or spill.",
        "state":"Inspect docs.sheets[].tables. Read-table returns the table settings, resolved columns and live data rows without the header.",
        "scope":"Removing a table preserves underlying cells, styles and formulas. Totals, sorting, filtering, table references in formulas and slicers are unavailable. XLSX preserves supported named tables. CSV and TSV export cell values only."
    })
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [sheet, id] = args else {
        return Err("Expected liris docs read-table PROJECT SHEET ID".into());
    };
    let mut result = snapshot.document.sheet_table(sheet, id)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}
