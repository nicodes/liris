use std::path::Path;

use liris::Snapshot;
use serde_json::{Value, json};

use crate::Result;

pub(crate) const FLAGS: &[(&str, &str)] = &[
    ("range", "cell-range"),
    ("kind", "column|bar|line|area"),
    ("by", "columns|rows"),
    ("title", "string"),
    ("legend", "bottom|none"),
    ("header-row", "boolean"),
    ("header-column", "boolean"),
];

pub(crate) fn help() -> Value {
    json!({
        "limits":{
            "maximum_charts":liris::GRID_MAX_CHARTS,
            "maximum_series":liris::GRID_MAX_CHART_SERIES,
            "maximum_categories":liris::GRID_MAX_CHART_CATEGORIES,
            "maximum_title_bytes":liris::GRID_MAX_CHART_TITLE_BYTES
        },
        "defaults":{"kind":"column","by":"columns (rows for a single row)","title":"","legend":"bottom"},
        "headers":"Header flags are inferred from the source on creation or range changes when omitted. Set explicit booleans to override. Changing orientation alone preserves the header flags.",
        "values":"Charts use live calculated cells. Blank, nonnumeric and errored values appear as gaps.",
        "export":"Export-chart produces standalone SVG. XLSX preserves supported editable column, bar, line and area charts. CSV and TSV contain cell values only."
    })
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [sheet, id] = args else {
        return Err("Expected liris docs read-chart PROJECT SHEET ID".into());
    };
    let mut result = snapshot.document.sheet_chart(sheet, id)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(crate) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [sheet, id, target] = args else {
        return Err("Expected liris docs export-chart PROJECT SHEET ID OUTPUT.svg|-".into());
    };
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.export_sheet_chart(sheet, id)?);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("svg"))
    {
        return Err("Chart output must have a .svg extension".into());
    }
    let bytes = snapshot
        .write_sheet_chart(path, sheet, id)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"sheet":sheet,"chart":id,"output":target,"bytes":bytes}),
    ))
}
