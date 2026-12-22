use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Address, CalculatedCells, Document, Range, Scalar, Sheet};

pub(super) const MAX_PER_SHEET: usize = 64;
const MAX_POINTS: usize = 128;
const MAX_WORKBOOK_POINTS: usize = 16_384;
const WIDTH: f64 = 1000.0;
const HEIGHT: f64 = 240.0;
const INSET: f64 = 20.0;
const COLOR_POLICY: &str = "Studio uses its interface color. XLSX carries theme Accent 1. Source workbook theme colors are normalized to the receiving application’s default theme on export.";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Line,
    Column,
    WinLoss,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sparkline {
    pub(super) range: String,
    pub(super) kind: Kind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) markers: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SparklineEdit {
    sheet: String,
    edit: Edit,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Set { charts: Vec<SetChart> },
    Remove { cells: Vec<String> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetChart {
    cell: String,
    range: String,
    kind: Kind,
    #[serde(default)]
    markers: bool,
}

pub(super) fn normalized_range(text: &str) -> Result<(Range, String), String> {
    let range = Range::parse(text)?;
    if (range.start.row() != range.end.row() && range.start.col() != range.end.col())
        || !(2..=MAX_POINTS).contains(&range.area())
    {
        return Err(format!(
            "A sparkline needs one row or column with 2 to {MAX_POINTS} source cells"
        ));
    }
    Ok((range, format!("{}:{}", range.start, range.end)))
}

fn validate_chart(sheet: &Sheet, cell: Address, chart: &Sparkline) -> Result<usize, String> {
    let (range, canonical) = normalized_range(&chart.range)?;
    if chart.range != canonical {
        return Err("Stored sparkline ranges must use canonical A1 form".into());
    }
    if range.contains(cell) || sheet.cells.contains_key(&cell) {
        return Err(format!(
            "Sparkline destination {cell} must be empty and outside its source"
        ));
    }
    if sheet.xlsx_source_merges {
        return Err(
            "Sparklines are unsupported on worksheets with unrepresented merged cells".into(),
        );
    }
    sheet.require_unreserved_pivot_range(Range::new(cell, cell))?;
    if chart.markers && chart.kind != Kind::Line {
        return Err("Sparkline markers are supported for line charts only".into());
    }
    Ok(range.area())
}

fn check_count(count: usize) -> Result<(), String> {
    if !(1..=MAX_PER_SHEET).contains(&count) {
        return Err(format!(
            "Provide 1 to {MAX_PER_SHEET} sparkline destinations"
        ));
    }
    Ok(())
}

pub(super) fn validate(sheets: &[Sheet]) -> Result<(), String> {
    let mut points = 0;
    for sheet in sheets {
        points += sheet.validate_sparklines(&sheet.sparklines)?;
    }
    if points > MAX_WORKBOOK_POINTS {
        return Err(format!(
            "Sparklines exceed {MAX_WORKBOOK_POINTS} workbook source cells"
        ));
    }
    Ok(())
}

pub(super) fn validate_calculated(sheet: &Sheet, cells: &CalculatedCells) -> Result<(), String> {
    for address in sheet.sparklines.keys() {
        if cells.contains_key(address) {
            return Err(format!(
                "Calculated data at {address} overlaps a sparkline destination"
            ));
        }
    }
    Ok(())
}

impl Sheet {
    pub(super) fn protect_sparkline_destinations(
        &self,
        range: Range,
        operation: &str,
    ) -> Result<(), String> {
        if let Some(cell) = self.sparklines.keys().find(|&&cell| range.contains(cell)) {
            return Err(format!(
                "{operation} cannot move sparkline destination {cell}. Exclude it or remove the sparkline first."
            ));
        }
        Ok(())
    }

    fn validate_sparklines(&self, charts: &BTreeMap<Address, Sparkline>) -> Result<usize, String> {
        if !charts.is_empty() {
            check_count(charts.len())?;
        }
        charts.iter().try_fold(0, |count, (&cell, chart)| {
            Ok(count + validate_chart(self, cell, chart)?)
        })
    }

    fn sparkline_hidden_rows(&self, cells: &CalculatedCells) -> Result<BTreeSet<u32>, String> {
        let mut hidden = self.filtered_rows(cells)?;
        hidden.extend(self.manually_hidden_rows.iter().copied());
        Ok(hidden)
    }

    pub(super) fn sparkline_view(
        &self,
        cells: &CalculatedCells,
        charts: &BTreeMap<Address, Sparkline>,
    ) -> Result<Value, String> {
        let mut result = BTreeMap::new();
        if !charts.is_empty() {
            let hidden = self.sparkline_hidden_rows(cells)?;
            for (&address, chart) in charts {
                let report = chart.report(cells, &hidden)?;
                result.insert(address, report);
            }
        }
        Ok(json!(result))
    }
}

#[derive(Serialize)]
struct Sample {
    cell: Address,
    value: Option<f64>,
    hidden: bool,
    error: Option<super::Error>,
}

impl Sparkline {
    fn report(&self, cells: &CalculatedCells, hidden: &BTreeSet<u32>) -> Result<Value, String> {
        let (range, _) = normalized_range(&self.range)?;
        let samples: Vec<_> = range
            .cells()
            .map(|address| {
                let cell = cells.get(&address);
                let error = cell.and_then(|cell| cell.error);
                let value = cell.and_then(|cell| match cell.value {
                    Scalar::Number(n) if n.is_finite() && error.is_none() => Some(n),
                    _ => None,
                });
                Sample {
                    cell: address,
                    value,
                    hidden: hidden.contains(&(address.row() + 1)),
                    error,
                }
            })
            .collect();
        let visible: Vec<_> = samples
            .iter()
            .filter(|sample| !sample.hidden)
            .map(|sample| sample.value)
            .collect();
        let geometry = geometry(self.kind, &visible);
        Ok(json!({
            "definition":self,
            "samples":samples,
            "geometry":geometry,
        }))
    }
}

fn coordinate(n: f64) -> i32 {
    n.round() as i32
}

fn geometry(kind: Kind, samples: &[Option<f64>]) -> Value {
    let column = kind != Kind::Line;
    let scale = samples
        .iter()
        .flatten()
        .fold(0.0_f64, |m, n| m.max(n.abs()));
    let scale = if scale == 0.0 { 1.0 } else { scale };
    let normalized: Vec<_> = samples
        .iter()
        .map(|n| {
            n.map(|n| {
                if kind == Kind::WinLoss {
                    if n == 0.0 { 0.0 } else { n.signum() }
                } else {
                    n / scale
                }
            })
        })
        .collect();
    let seed = if kind == Kind::WinLoss {
        Some((-1.0, 1.0))
    } else if column {
        Some((0.0, 0.0))
    } else {
        None
    };
    let bounds = normalized.iter().flatten().fold(seed, |bounds, &n| {
        Some(bounds.map_or((n, n), |(min, max)| (min.min(n), max.max(n))))
    });
    let (min, max) = bounds.unwrap_or((0.0, 0.0));
    let y = |n: f64| {
        if min == max {
            HEIGHT / 2.0
        } else {
            INSET + (max - n) / (max - min) * (HEIGHT - 2.0 * INSET)
        }
    };
    let baseline = coordinate(y(0.0));
    let mut points = Vec::new();
    let mut bars = Vec::new();
    let slot = (WIDTH - 2.0 * INSET) / samples.len().max(1) as f64;
    for (index, n) in normalized.into_iter().enumerate() {
        if column {
            if let Some(n) = n.filter(|&n| n != 0.0) {
                let x = coordinate(INSET + (index as f64 + 0.15) * slot);
                let right = coordinate(INSET + (index as f64 + 0.85) * slot);
                let end = coordinate(y(n));
                bars.push([
                    x,
                    baseline.min(end),
                    (right - x).max(1),
                    (baseline - end).abs().max(1),
                ]);
            }
        } else {
            let x = if samples.len() <= 1 {
                WIDTH / 2.0
            } else {
                INSET + index as f64 * (WIDTH - 2.0 * INSET) / (samples.len() - 1) as f64
            };
            points.push(n.map(|n| [coordinate(x), coordinate(y(n))]));
        }
    }
    json!({"points":points,"bars":bars,"baseline":column.then_some(baseline)})
}

impl Document {
    /// Lists live, calculated sparkline samples and geometry on a worksheet.
    pub fn sheet_sparklines(&self, id: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(id)?;
        let sheet = &docs.sheets[index];
        let cells = &docs.calculated_grid()?[index];
        Ok(
            json!({"sheet":id,"color_policy":COLOR_POLICY,"sparklines":sheet.sparkline_view(cells, &sheet.sparklines)?}),
        )
    }

    /// Reviews one typed set or remove operation against the current workbook.
    pub fn preview_sparklines(&self, change: Value) -> Result<Value, String> {
        let edit = serde_json::from_value(change).map_err(|error| error.to_string())?;
        self.preview_sparkline_edit(&edit)
    }

    pub(crate) fn preview_sparkline_edit(&self, edit: &SparklineEdit) -> Result<Value, String> {
        let (index, updated) = self.plan_sparklines(edit)?;
        let docs = self.docs.as_ref().expect("plan requires Docs");
        let sheet = &docs.sheets[index];
        let cells = &docs.calculated_grid()?[index];
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        let hidden = sheet.sparkline_hidden_rows(cells)?;
        for address in sheet
            .sparklines
            .keys()
            .chain(updated.keys())
            .collect::<BTreeSet<_>>()
        {
            let old = sheet.sparklines.get(address);
            let new = updated.get(address);
            if old != new {
                before.insert(*address, old.map(|c| c.report(cells, &hidden)).transpose()?);
                after.insert(*address, new.map(|c| c.report(cells, &hidden)).transpose()?);
            }
        }
        Ok(
            json!({"sheet":sheet.id,"color_policy":COLOR_POLICY,"changed":!after.is_empty(),"before":before,"after":after}),
        )
    }

    pub(crate) fn edit_sparklines(
        &mut self,
        edit: SparklineEdit,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        self.docs_mut()?
            .calculate_grid_intermediate(recalculations, "Sparkline edit")?;
        let (index, updated) = self.plan_sparklines(&edit)?;
        let sheet = &mut self.docs_mut()?.sheets[index];
        if updated == sheet.sparklines {
            return Err("Sparkline edit has no changes".into());
        }
        sheet.sparklines = updated;
        Ok(())
    }

    fn plan_sparklines(
        &self,
        edit: &SparklineEdit,
    ) -> Result<(usize, BTreeMap<Address, Sparkline>), String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(&edit.sheet)?;
        let sheet = &docs.sheets[index];
        let mut updated = sheet.sparklines.clone();
        let mut seen = BTreeSet::new();
        let cells = &docs.calculated_grid()?[index];
        match &edit.edit {
            Edit::Set { charts } => {
                check_count(charts.len())?;
                for set in charts {
                    let cell = Address::parse(&set.cell)?;
                    if !seen.insert(cell) {
                        return Err(format!("Duplicate sparkline destination {cell}"));
                    }
                    if cells.contains_key(&cell) {
                        return Err(format!("Sparkline destination {cell} contains data"));
                    }
                    let (_, range) = normalized_range(&set.range)?;
                    let chart = Sparkline {
                        range,
                        kind: set.kind,
                        markers: set.markers,
                    };
                    updated.insert(cell, chart);
                }
            }
            Edit::Remove { cells } => {
                check_count(cells.len())?;
                for cell in cells {
                    let cell = Address::parse(cell)?;
                    if !seen.insert(cell) || updated.remove(&cell).is_none() {
                        return Err(format!("No remaining sparkline at {cell}"));
                    }
                }
            }
        }
        let mut points = sheet.validate_sparklines(&updated)?;
        for (other, sheet) in docs.sheets.iter().enumerate() {
            if other != index {
                points += sheet.validate_sparklines(&sheet.sparklines)?;
            }
        }
        if points > MAX_WORKBOOK_POINTS {
            return Err(format!(
                "Sparklines exceed {MAX_WORKBOOK_POINTS} workbook source cells"
            ));
        }
        Ok((index, updated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"before","name":"Field notes"}),
            json!({"op":"set_range","sheet":"before","start":"A1","values":[
                [4,null,"=-A1",0],
                [1,2,3,4]
            ]}),
        ])
        .unwrap();
        doc
    }

    fn change(charts: Value) -> Value {
        json!({"op":"sparkline","sheet":"before","edit":{"action":"set","charts":charts}})
    }

    #[test]
    fn previews_live_values_and_refuses_destination_overlap_atomically() {
        let mut doc = seeded();
        let mut request = change(json!([
            {"cell":"E1","range":"$A$1:d1","kind":"line","markers":true},
            {"cell":"E2","range":"A1:A2","kind":"column"},
            {"cell":"F1","range":"A1:D1","kind":"win_loss"}
        ]));
        let preview = {
            let mut payload = request.clone();
            payload.as_object_mut().unwrap().remove("op");
            doc.preview_sparklines(payload).unwrap()
        };
        assert_eq!(
            preview["after"]["E1"]["geometry"]["points"],
            json!([[20, 20], null, [660, 220], [980, 120]])
        );
        assert_eq!(preview["after"]["E2"]["geometry"]["baseline"], 220);
        assert_eq!(
            preview["after"]["F1"]["geometry"]["bars"],
            json!([[56, 20, 168, 100], [536, 120, 168, 100]])
        );
        assert_eq!(
            doc.sheet_sparklines("before").unwrap()["sparklines"],
            json!({})
        );
        doc.edit(&[request.take()]).unwrap();
        assert_eq!(
            doc.sheet_sparklines("before").unwrap()["sparklines"]["E1"],
            preview["after"]["E1"]
        );
        doc.edit(&[json!({"op":"set_cell","sheet":"before","cell":"A1","input":"8"})])
            .unwrap();
        let live = doc.sheet_sparklines("before").unwrap();
        assert_eq!(
            live["sparklines"]["E1"]["samples"][2]["value"].as_f64(),
            Some(-8.0)
        );
        assert!(
            doc.edit(&[json!({"op":"set_cell","sheet":"before","cell":"E1","input":"89"})])
                .is_err()
        );
        assert!(
            doc.edit(&[
                json!({"op":"set_cell","sheet":"before","cell":"D1","input":"=SEQUENCE(1,2)"})
            ])
            .is_err()
        );
        assert!(
            doc.edit(&[change(json!([
                {"cell":"H1","range":"A1:D1","kind":"line"},
                {"cell":"B2","range":"A1:D1","kind":"line"}
            ]))])
            .is_err()
        );
        assert_eq!(doc.sheet_sparklines("before").unwrap(), live);
        assert!(
            doc.export_delimited(crate::docs::Delimiter::Csv, None)
                .is_err()
        );
    }

    #[test]
    fn sorting_and_compaction_reserve_destinations_but_can_change_sources() {
        let mut doc = seeded();
        doc.edit(&[change(
            json!([{"cell":"E1","range":"A1:A2","kind":"column"}]),
        )])
        .unwrap();
        let snapshot = doc.sheet_sparklines("before").unwrap();
        let args = json!({"sheet":"before","range":"A1:E2","keys":[{"column":"A","order":"asc"}]});
        assert!(
            doc.preview_sort_range(args.clone())
                .unwrap_err()
                .contains("sparkline destination E1")
        );
        let mut sort = args;
        sort["op"] = json!("sort_range");
        assert!(
            doc.edit(&[sort])
                .unwrap_err()
                .contains("sparkline destination E1")
        );
        let compact = json!({"op":"distinct_rows","sheet":"before","range":"A1:E2","keys":["A"]});
        assert!(
            doc.edit(&[compact])
                .unwrap_err()
                .contains("sparkline destination E1")
        );
        assert_eq!(doc.sheet_sparklines("before").unwrap(), snapshot);
        doc.edit(&[json!({"op":"sort_range","sheet":"before","range":"A1:A2","keys":[{"column":"A","order":"asc"}]})]).unwrap();
        let charts = doc.sheet_sparklines("before").unwrap();
        let samples = charts["sparklines"]["E1"]["samples"].as_array().unwrap();
        assert_eq!(
            samples
                .iter()
                .map(|s| s["value"].as_f64())
                .collect::<Vec<_>>(),
            [Some(1.0), Some(4.0)]
        );
        assert!(
            charts["color_policy"]
                .as_str()
                .unwrap()
                .contains("normalized")
        );
    }

    #[test]
    fn reopens_editable_xlsx_and_rejects_invalid_ranges() {
        let mut doc = seeded();
        assert!(
            doc.edit(&[change(json!([{"cell":"E1","range":"A1:B2","kind":"line"}]))])
                .is_err()
        );
        assert!(
            doc.edit(&[change(json!([{"cell":"A1","range":"A1:D1","kind":"line"}]))])
                .is_err()
        );
        assert!(
            doc.edit(&[change(
                json!([{"cell":"E1","range":"A1:A129","kind":"line"}])
            )])
            .is_err()
        );
        doc.edit(&[change(
            json!([{"cell":"E1","range":"A1:D1","kind":"win_loss"}]),
        )])
        .unwrap();
        let bytes = doc.export_xlsx().unwrap();
        let mut reopened = Document::from_xlsx(&bytes).unwrap();
        let report = reopened.sheet_sparklines("sheet-1").unwrap();
        assert_eq!(
            report["sparklines"],
            doc.sheet_sparklines("before").unwrap()["sparklines"]
        );
        reopened.edit(&[json!({"op":"sparkline","sheet":"sheet-1","edit":{"action":"remove","cells":["E1"]}})]).unwrap();
        assert_eq!(
            reopened.sheet_sparklines("sheet-1").unwrap()["sparklines"],
            json!({})
        );
        assert_eq!(
            reopened.sheet_range("sheet-1", "C1").unwrap()["rows"][0][0]["value"].as_f64(),
            Some(-4.0)
        );
    }
}
