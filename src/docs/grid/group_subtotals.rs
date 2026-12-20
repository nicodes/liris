use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Address, CellStyle, Document, Range, Scalar,
    evaluate::subtotal::mode,
    filter::column_index,
    outline::OutlineRow,
    row_edit::{protect_layout, protect_spills},
    validate_input,
};

const MAX_REPORT_CELLS: usize = 4096;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GroupSubtotals {
    sheet: String,
    range: String,
    id: String,
    name: String,
    group_by: String,
    columns: Vec<String>,
    #[serde(default)]
    header: bool,
    mode: u32,
}

struct Group {
    name: String,
    first: u32,
    last: u32,
    detail: Range,
    summary: u32,
}

struct Report {
    groups: Vec<Group>,
    grand: u32,
    value_columns: Vec<u32>,
}

impl GroupSubtotals {
    fn destination_columns(&self, source: Range) -> Result<(u32, Vec<u32>), String> {
        let group = column_index(&self.group_by)?;
        if !source.contains(Address::new(source.start.row(), group)) {
            return Err("The grouping column is outside the source range".into());
        }
        let mut unique = BTreeSet::new();
        for value in &self.columns {
            let column = column_index(value)?;
            if !source.contains(Address::new(source.start.row(), column))
                || column == group
                || !unique.insert(column)
            {
                return Err(
                    "Choose distinct subtotal columns in the range, apart from the grouping column"
                        .into(),
                );
            }
        }
        if unique.is_empty() || unique.len() > 8 {
            return Err("Choose one to eight subtotal columns".into());
        }
        Ok((group, unique.into_iter().collect()))
    }
}

fn text(scalar: &Scalar) -> String {
    match scalar {
        Scalar::Number(number) => number.to_string(),
        Scalar::Text(text) => text.to_string(),
        Scalar::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.into(),
        Scalar::Empty => String::new(),
    }
}

fn literal(value: String) -> String {
    if value.is_empty() {
        return value;
    }
    super::delimited::literal_input(value, true)
}

fn link(sheet: &str, address: Address) -> String {
    let address = address.to_string();
    let split = address
        .find(|ch: char| ch.is_ascii_digit())
        .expect("A1 address");
    let reference = format!(
        "'{}'!${}${}",
        sheet.replace('\'', "''"),
        &address[..split],
        &address[split..]
    );
    format!("=IF(ISBLANK({reference}),\"\",{reference})")
}

fn subtotal_formula(code: u32, column: u32, first: u32, last: u32) -> String {
    let start = Address::new(first, column);
    let end = Address::new(last, column);
    format!("=SUBTOTAL({code},{start}:{end})")
}

impl Document {
    fn write_group_subtotals(&mut self, spec: &GroupSubtotals) -> Result<Report, String> {
        if mode(spec.mode).is_none() {
            return Err(
                "Supported SUBTOTAL modes are 1, 2, 4, 5, 9 and 101, 102, 104, 105, 109".into(),
            );
        }
        if spec.name.encode_utf16().count() > 31
            || spec.name.contains([':', '\\', '/', '?', '*', '[', ']'])
            || spec.name.starts_with('\'')
            || spec.name.ends_with('\'')
        {
            return Err("The subtotal sheet name must be valid for XLSX".into());
        }
        let source = Range::parse(&spec.range)?;
        let (group_column, source_values) = spec.destination_columns(source)?;
        let first = source.start.row() + u32::from(spec.header);
        if first > source.end.row() || source.area() > MAX_REPORT_CELLS {
            return Err(format!(
                "Subtotal reports need data and support up to {MAX_REPORT_CELLS} cells"
            ));
        }
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        docs.require_unbound_workbook()?;
        let index = docs.sheet_index(&spec.sheet)?;
        let sheet = &docs.sheets[index];
        let values = &docs.calculated_grid()?[index];
        protect_layout(sheet, source, "Grouped subtotal")?;
        protect_spills(sheet, values, source, "Grouped subtotal")?;
        if source.cells().any(|address| {
            sheet.cells.get(&address).is_some_and(|input| {
                input.starts_with('=')
                    && input
                        .as_bytes()
                        .windows(8)
                        .any(|name| name.eq_ignore_ascii_case(b"SUBTOTAL"))
            })
        }) {
            return Err("Choose detail rows without existing subtotal formulas".into());
        }
        let mut spans: Vec<(String, u32, u32)> = Vec::new();
        for row in first..=source.end.row() {
            let key = Address::new(row, group_column);
            let value = values
                .get(&key)
                .filter(|cell| cell.error.is_none())
                .map(|cell| text(&cell.value))
                .filter(|text| !text.trim().is_empty())
                .ok_or_else(|| {
                    format!("Grouping key {key} needs a nonblank value without a calculation error")
                })?;
            if let Some(last) = spans.last_mut()
                && last.0 == value
            {
                last.2 = row;
            } else {
                spans.push((value, row, row));
            }
        }
        if source
            .area()
            .saturating_add((spans.len() + 1) * source.cols())
            > MAX_REPORT_CELLS
        {
            return Err(format!(
                "Expanded subtotal report exceeds {MAX_REPORT_CELLS} cells"
            ));
        }

        let sheet_name = sheet.name.clone();
        let mut inputs = Vec::new();
        let mut styles = Vec::new();
        let mut levels = Vec::new();
        let local_column = |column| column - source.start.col();
        let local_group = local_column(group_column);
        let local_values: Vec<_> = source_values.into_iter().map(local_column).collect();
        let mut next = u32::from(spec.header);
        if spec.header {
            for column in source.start.col()..=source.end.col() {
                let address = Address::new(source.start.row(), column);
                let target = Address::new(0, local_column(column));
                if let Some(cell) = values.get(&address) {
                    if cell.error.is_some() {
                        return Err(format!("Header {address} contains a calculation error"));
                    }
                    let input = literal(text(&cell.value));
                    if !input.is_empty() {
                        inputs.push((target, input));
                    }
                }
                if let Some(style) = sheet.styles.get(&address) {
                    styles.push((target, style.clone()));
                }
            }
        }
        let mut groups = Vec::new();
        let summary_style = CellStyle {
            bold: true,
            ..Default::default()
        };
        for (name, start, end) in spans {
            let detail_start = next;
            for original in start..=end {
                for column in source.start.col()..=source.end.col() {
                    let address = Address::new(original, column);
                    let at = Address::new(next, local_column(column));
                    inputs.push((at, link(&sheet_name, address)));
                    if let Some(style) = sheet.styles.get(&address) {
                        styles.push((at, style.clone()));
                    }
                }
                levels.push((
                    next + 1,
                    OutlineRow {
                        level: 2,
                        collapsed: false,
                    },
                ));
                next += 1;
            }
            let detail = Range::new(
                Address::new(detail_start, 0),
                Address::new(next - 1, source.cols() as u32 - 1),
            );
            inputs.push((
                Address::new(next, local_group),
                literal(format!("{name} Total")),
            ));
            for &column in &local_values {
                inputs.push((
                    Address::new(next, column),
                    subtotal_formula(spec.mode, column, detail_start, next - 1),
                ));
            }
            for column in 0..source.cols() as u32 {
                styles.push((Address::new(next, column), summary_style.clone()));
            }
            levels.push((
                next + 1,
                OutlineRow {
                    level: 1,
                    collapsed: false,
                },
            ));
            groups.push(Group {
                name,
                first: start,
                last: end,
                detail,
                summary: next,
            });
            next += 1;
        }
        inputs.push((Address::new(next, local_group), "Grand Total".into()));
        for &column in &local_values {
            inputs.push((
                Address::new(next, column),
                subtotal_formula(spec.mode, column, u32::from(spec.header), next - 1),
            ));
        }
        for (address, input) in &inputs {
            validate_input(input).map_err(|error| format!("Subtotal report {address}: {error}"))?;
        }
        self.add_sheet(spec.id.clone(), Some(spec.name.clone()))?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&spec.id)?;
        let sheet = &mut docs.sheets[index];
        sheet.cells.extend(inputs);
        sheet.styles.extend(styles);
        sheet.outline.rows.extend(levels);
        sheet.outline.summary_below = Some(true);
        docs.calculate_grid()?;
        Ok(Report {
            groups,
            grand: next,
            value_columns: local_values,
        })
    }

    pub(crate) fn group_subtotals(&mut self, spec: GroupSubtotals) -> Result<(), String> {
        self.write_group_subtotals(&spec).map(|_| ())
    }

    /// Reviews a new linked subtotal worksheet without mutating the source.
    pub fn preview_group_subtotals(&self, request: Value) -> Result<Value, String> {
        let spec: GroupSubtotals =
            serde_json::from_value(request).map_err(|error| error.to_string())?;
        let mut candidate = self.clone();
        let report = candidate.write_group_subtotals(&spec)?;
        let docs = candidate
            .docs
            .as_ref()
            .ok_or("This project has no worksheets")?;
        let index = docs.sheet_index(&spec.id)?;
        let cells = &docs.calculated_grid()?[index];
        let totals_at = |row| {
            report
                .value_columns
                .iter()
                .map(|&column| {
                    let address = Address::new(row, column);
                    json!({"cell":address,"result":cells.get(&address)})
                })
                .collect::<Vec<_>>()
        };
        let groups: Vec<_> = report.groups.iter().map(|group| json!({
            "label":group.name,"source_start_row":group.first+1,"source_end_row":group.last+1,
            "detail_range":group.detail.canonical(),"summary_row":group.summary+1,"totals":totals_at(group.summary),
        })).collect();
        Ok(json!({
            "source_sheet":spec.sheet,"source_range":Range::parse(&spec.range)?.canonical(),
            "report_sheet":spec.id,"report_name":spec.name,"mode":spec.mode,
            "groups":groups,"grand_row":report.grand+1,"grand_totals":totals_at(report.grand),
            "grouping":"Consecutive source rows are grouped at creation. Changing group keys does not regroup the report.",
            "visibility":"Original source visibility does not affect linked totals. SUBTOTAL uses visibility on the report sheet.",
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"stock","name":"Zones"}),
            json!({"op":"set_range","sheet":"stock","start":"A1","values":[
                ["Zone","Units"],["East",3],["East",4],["West",8],["West",1],
            ]}),
            json!({"op":"set_cell","sheet":"stock","cell":"E4","input":"outside"}),
        ])
        .unwrap();
        doc
    }

    fn request() -> Value {
        json!({"sheet":"stock","range":"A1:B5","id":"totals","name":"Zone totals",
               "group_by":"A","columns":["B"],"header":true,"mode":9})
    }

    fn create(doc: &mut Document) {
        let mut edit = request();
        edit["op"] = json!("group_subtotals");
        doc.edit(&[edit]).unwrap();
    }

    #[test]
    fn linked_report_keeps_original_cells_and_round_trips_outlines_and_subtotals() {
        let mut doc = seed();
        let before = doc.sheet_range("stock", "A1:E5").unwrap();
        let plan = doc.preview_group_subtotals(request()).unwrap();
        assert_eq!(plan["groups"][0]["totals"][0]["result"]["value"], 7.0);
        assert_eq!(plan["groups"][1]["totals"][0]["result"]["value"], 9.0);
        assert_eq!(plan["grand_totals"][0]["result"]["value"], 16.0);
        assert!(doc.sheet_range("totals", "A1").is_err());
        create(&mut doc);
        assert_eq!(before, doc.sheet_range("stock", "A1:E5").unwrap());
        assert_eq!(
            doc.sheet_range("totals", "B8").unwrap()["rows"][0][0]["input"],
            "=SUBTOTAL(9,B2:B7)"
        );
        doc.edit(&[json!({"op":"set_cell","sheet":"stock","cell":"B2","input":"30"})])
            .unwrap();
        assert_eq!(
            doc.sheet_range("totals", "B8").unwrap()["rows"][0][0]["value"],
            43.0
        );
        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        assert_eq!(
            reopened.sheet_range("sheet-2", "B4").unwrap()["rows"][0][0]["value"],
            34.0
        );
        assert_eq!(
            reopened.inspect()["docs"]["sheets"][1]["outline"]["rows"]["2"]["level"],
            2
        );
        assert_eq!(
            reopened.inspect()["docs"]["sheets"][1]["outline"]["rows"]["4"]["level"],
            1
        );
    }

    #[test]
    fn subtotal_filters_in_both_modes_and_respects_independent_hidden_rows_in_109() {
        let mut doc = seed();
        doc.edit(&[
            json!({"op":"set_cell","sheet":"stock","cell":"D1","input":"=SUBTOTAL(9,B2:B5)"}),
            json!({"op":"set_cell","sheet":"stock","cell":"E1","input":"=SUBTOTAL(109,B2:B5)"}),
            json!({"op":"set_range_filter","sheet":"stock","filter":{"range":"A1:B5","criteria":[
                {"column":"A","condition":{"kind":"text","values":["East"]}},
            ]}}),
        ])
        .unwrap();
        let totals = doc.sheet_range("stock", "D1:E1").unwrap();
        assert_eq!(totals["rows"][0][0]["value"], 7.0);
        assert_eq!(totals["rows"][0][1]["value"], 7.0);
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .insert(3);
        doc.edit(&[json!({"op":"set_cell","sheet":"stock","cell":"A8","input":"refresh"})])
            .unwrap();
        let totals = doc.sheet_range("stock", "D1:E1").unwrap();
        assert_eq!(totals["rows"][0][0]["value"], 7.0);
        assert_eq!(totals["rows"][0][1]["value"], 3.0);
        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        assert_eq!(
            reopened.sheet_range("sheet-1", "D1:E1").unwrap()["rows"],
            totals["rows"]
        );
    }
}
