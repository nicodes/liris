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

pub(crate) fn change(verb: &str, args: &[String]) -> Result<Value> {
    let [sheet, id, flags @ ..] = args else {
        return Err(format!("Expected liris docs {verb} PROJECT SHEET ID"));
    };
    let mut change = json!({"sheet":sheet,"id":id});
    if verb == "remove-chart" {
        return if flags.is_empty() {
            Ok(change)
        } else {
            Err("Unexpected options for remove-chart".into())
        };
    }
    if flags.is_empty() || !flags.len().is_multiple_of(2) {
        return Err(format!("{verb} requires chart options with values"));
    }
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].strip_prefix("--").unwrap_or_default();
        let (_, kind) = FLAGS
            .iter()
            .find(|(name, _)| *name == flag)
            .ok_or_else(|| format!("Unknown chart option {:?}", pair[0]))?;
        let key = flag.replace('-', "_");
        if change.get(&key).is_some() {
            return Err(format!("Repeated chart option --{flag}"));
        }
        change[key] = if *kind == "boolean" {
            match pair[1].as_str() {
                "true" => json!(true),
                "false" => json!(false),
                _ => return Err(format!("Expected true or false for --{flag}")),
            }
        } else {
            json!(pair[1])
        };
    }
    if verb == "add-chart" && change.get("range").is_none() {
        return Err("add-chart requires --range".into());
    }
    Ok(change)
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
