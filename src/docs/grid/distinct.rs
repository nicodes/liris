use std::collections::{BTreeSet, HashMap};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Address, CalculatedCells, Document, Range, Scalar,
    filter::column_index,
    row_edit::{protect_hidden, protect_layout, protect_spills},
};

const MAX_DISTINCT_CELLS: usize = 4096;
const MAX_DISTINCT_KEYS: usize = 4;
const OPERATION: &str = "Remove duplicate rows";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DistinctRows {
    sheet: String,
    range: String,
    #[serde(default)]
    header: bool,
    keys: Vec<String>,
}

struct DistinctRow {
    original: u32,
    first: u32,
    destination: u32,
    keys: Vec<Scalar>,
}

struct DistinctPlan {
    range: Range,
    data: Range,
    columns: Vec<u32>,
    rows: Vec<DistinctRow>,
    remaining: usize,
    changes_cells: bool,
}

fn read_key(cells: &CalculatedCells, address: Address) -> Result<Scalar, String> {
    match cells.get(&address) {
        Some(cell) if cell.error.is_some() => Err(format!(
            "Duplicate key {address} contains a calculation error"
        )),
        Some(cell) => Ok(cell.value.clone()),
        None => Ok(Scalar::Empty),
    }
}

fn comparison_key(value: &Scalar) -> String {
    match value {
        Scalar::Empty => String::new(),
        Scalar::Text(text) => text.to_lowercase(),
        Scalar::Bool(value) => value.to_string(),
        Scalar::Number(value) if *value == 0.0 => "0".into(),
        Scalar::Number(value) if value.abs() >= 1e21 => format!("{value:e}").replace('e', "e+"),
        Scalar::Number(value) if value.abs() < 1e-6 => format!("{value:e}"),
        Scalar::Number(value) => value.to_string(),
    }
}

impl DistinctPlan {
    fn survivors(&self) -> impl Iterator<Item = &DistinctRow> {
        self.rows.iter().filter(|row| row.original == row.first)
    }

    fn write(&self, document: &mut Document, id: &str, work: &mut usize) -> Result<(), String> {
        let docs = document.docs_mut()?;
        let index = docs.sheet_index(id)?;
        let checks = docs.list_checks(index, self.data, work)?;
        let sheet = &mut docs.sheets[index];
        let mut relocated = Vec::new();
        for row in self.survivors() {
            for column in self.data.start.col()..=self.data.end.col() {
                let origin = Address::new(row.original, column);
                let destination = Address::new(row.destination, column);
                relocated.push((
                    destination,
                    sheet.cells.get(&origin).cloned(),
                    sheet.styles.get(&origin).cloned(),
                ));
            }
        }
        sheet
            .cells
            .retain(|&address, _| !self.data.contains(address));
        sheet
            .styles
            .retain(|&address, _| !self.data.contains(address));
        for (destination, input, style) in relocated {
            if let Some(input) = input {
                sheet.cells.insert(destination, input);
            }
            if let Some(style) = style {
                sheet.styles.insert(destination, style);
            }
        }
        checks.require(sheet)?;
        docs.grid_dirty = true;
        docs.calculate_grid_intermediate(work, OPERATION)?;
        let cells = &docs.calculated_grid()?[index];
        let sheet = &docs.sheets[index];
        let last = self.data.start.row() + self.remaining as u32 - 1;
        let kept = Range::new(self.data.start, Address::new(last, self.data.end.col()));
        protect_hidden(sheet, cells, kept, OPERATION)?;
        protect_spills(sheet, cells, self.data, OPERATION)?;
        for row in self.survivors() {
            for (&column, key) in self.columns.iter().zip(&row.keys) {
                let address = Address::new(row.destination, column);
                if &read_key(cells, address)? != key {
                    return Err(format!(
                        "Compaction changes calculated key {address}. Choose keys whose results stay the same when rows move."
                    ));
                }
            }
        }
        Ok(())
    }
}

impl Document {
    fn plan_distinct_rows(&self, spec: &DistinctRows) -> Result<DistinctPlan, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let index = docs.sheet_index(&spec.sheet)?;
        let sheet = &docs.sheets[index];
        let range = Range::parse(&spec.range)?;
        let first = range.start.row() + u32::from(spec.header);
        if first >= range.end.row() || range.area() > MAX_DISTINCT_CELLS {
            return Err(format!(
                "Remove duplicate rows needs at least two data rows and at most {MAX_DISTINCT_CELLS} selected cells"
            ));
        }
        if spec.keys.is_empty() || spec.keys.len() > MAX_DISTINCT_KEYS {
            return Err(format!(
                "Choose between 1 and {MAX_DISTINCT_KEYS} duplicate keys"
            ));
        }
        let mut seen = BTreeSet::new();
        let columns = spec
            .keys
            .iter()
            .map(|name| {
                let column = column_index(name)
                    .map_err(|_| "Use worksheet column letters as duplicate keys")?;
                if !range.contains(Address::new(first, column)) || !seen.insert(column) {
                    return Err("Use unique duplicate key columns inside the worksheet range");
                }
                Ok(column)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let data = Range::new(Address::new(first, range.start.col()), range.end);
        let cells = &docs.calculated_grid()?[index];
        protect_layout(sheet, range, OPERATION)?;
        sheet.protect_sparkline_destinations(data, OPERATION)?;
        protect_hidden(sheet, cells, range, OPERATION)?;
        protect_spills(sheet, cells, data, OPERATION)?;
        let mut remaining = 0;
        let mut known = HashMap::new();
        let mut kept = Vec::new();
        let mut rows = Vec::new();
        for original in first..=range.end.row() {
            let keys = columns
                .iter()
                .map(|&column| read_key(cells, Address::new(original, column)))
                .collect::<Result<Vec<_>, _>>()?;
            let normalized: Vec<_> = keys.iter().map(comparison_key).collect();
            let (first_seen, destination) = *known.entry(normalized).or_insert_with(|| {
                let destination = first + remaining as u32;
                remaining += 1;
                kept.push(original);
                (original, destination)
            });
            rows.push(DistinctRow {
                original,
                first: first_seen,
                destination,
                keys,
            });
        }
        let changes_cells = data.cells().any(|address| {
            let source = kept
                .get((address.row() - first) as usize)
                .map(|&row| Address::new(row, address.col()));
            sheet.cells.get(&address) != source.and_then(|cell| sheet.cells.get(&cell))
                || sheet.styles.get(&address) != source.and_then(|cell| sheet.styles.get(&cell))
        });
        Ok(DistinctPlan {
            range,
            data,
            columns,
            rows,
            remaining,
            changes_cells,
        })
    }

    pub(crate) fn distinct_rows(
        &mut self,
        spec: DistinctRows,
        work: &mut usize,
    ) -> Result<(), String> {
        self.docs_mut()?
            .calculate_grid_intermediate(work, OPERATION)?;
        let plan = self.plan_distinct_rows(&spec)?;
        if !plan.changes_cells {
            return Err("No worksheet cells would change after removing duplicate rows".into());
        }
        plan.write(self, &spec.sheet, work)
    }

    /// Previews which rows survive compaction and which match the first occurrence.
    pub fn preview_distinct_rows(&self, request: Value) -> Result<Value, String> {
        let spec: DistinctRows =
            serde_json::from_value(request).map_err(|error| error.to_string())?;
        let plan = self.plan_distinct_rows(&spec)?;
        let mut formulas = Vec::new();
        if plan.changes_cells {
            let mut candidate = self.clone();
            plan.write(&mut candidate, &spec.sheet, &mut 0)?;
            let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
            let index = docs.sheet_index(&spec.sheet)?;
            let original = &docs.calculated_grid()?[index];
            let after = &candidate
                .docs
                .as_ref()
                .ok_or("This project has no worksheets")?
                .calculated_grid()?[index];
            for row in plan.survivors() {
                for column in plan.data.start.col()..=plan.data.end.col() {
                    let source = Address::new(row.original, column);
                    let destination = Address::new(row.destination, column);
                    if let (Some(before), Some(after)) =
                        (original.get(&source), after.get(&destination))
                        && before
                            .input
                            .as_deref()
                            .is_some_and(|input| input.starts_with('='))
                        && (before.value != after.value || before.error != after.error)
                    {
                        formulas.push(json!({
                            "original_cell":source, "destination_cell":destination, "destination_row":row.destination+1,
                            "formula":before.input, "before":before.value, "before_error":before.error,
                            "after":after.value, "after_error":after.error,
                        }));
                    }
                }
            }
        }
        let rows: Vec<_> = plan
            .rows
            .iter()
            .map(|row| {
                json!({
                    "original_row":row.original+1, "kept":row.original==row.first,
                    "first_row":row.first+1, "destination_row":row.destination+1, "keys":row.keys,
                })
            })
            .collect();
        Ok(json!({
            "sheet":spec.sheet, "range":plan.range.canonical(), "header":spec.header,
            "key_columns":spec.keys, "rows":rows, "kept":plan.remaining,
            "removed":plan.rows.len()-plan.remaining, "can_apply":plan.changes_cells,
            "changed_formulas":formulas,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"stock"}),
            json!({"op":"set_range","sheet":"stock","start":"A1","values":[
                ["Code","Lot","Memo","Total"],
                ["K1",1,"first","=B2+1"],["k1","'1","case and text",null],
                ["K1","=1+0","calculated duplicate",null],
                ["K1",2,"survivor","=B5+1"],["K1","'2","trailing duplicate",null],
            ]}),
            json!({"op":"set_cell","sheet":"stock","cell":"F5","input":"outside"}),
            json!({"op":"format_range","sheet":"stock","range":"C5","bold":true}),
            json!({"op":"format_range","sheet":"stock","range":"C6","italic":true}),
        ])
        .unwrap();
        doc
    }

    fn request() -> Value {
        json!({"sheet":"stock","range":"A1:D6","header":true,"keys":["A","B"]})
    }

    fn change(mut request: Value) -> Value {
        request["op"] = json!("distinct_rows");
        request
    }

    #[test]
    fn compaction_keeps_first_occurrence_styles_and_literal_formula_addresses() {
        let mut doc = fixture();
        let before = doc.inspect();
        let preview = doc.preview_distinct_rows(request()).unwrap();
        assert_eq!(preview["kept"], 2);
        assert_eq!(preview["removed"], 3);
        assert_eq!(preview["rows"][1]["first_row"], 2);
        assert_eq!(preview["rows"][2]["first_row"], 2);
        assert_eq!(preview["rows"][3]["destination_row"], 3);
        assert_eq!(preview["changed_formulas"][0]["before"], 3.0);
        assert_eq!(preview["changed_formulas"][0]["after"], 1.0);
        assert_eq!(before, doc.inspect());
        doc.edit(&[change(request())]).unwrap();
        let cells = doc.sheet_range("stock", "A1:F6").unwrap();
        assert_eq!(cells["rows"][2][3]["input"], "=B5+1");
        assert_eq!(cells["rows"][2][2]["value"], "survivor");
        assert_eq!(cells["rows"][4][5]["value"], "outside");
        assert_eq!(cells["styles"]["C3"]["bold"], true);
        assert!(cells["styles"]["C6"].is_null());
        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        assert_eq!(
            reopened.sheet_range("sheet-1", "A1:F6").unwrap()["rows"],
            cells["rows"]
        );
    }

    #[test]
    fn guarded_negative_keys_hidden_ranges_and_noop_stay_atomic() {
        let mut doc = fixture();
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .insert(3);
        assert!(
            doc.preview_distinct_rows(request())
                .unwrap_err()
                .contains("hidden row 3")
        );
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .clear();
        doc.edit(&[json!({"op":"set_cell","sheet":"stock","cell":"B5","input":"=B6"})])
            .unwrap();
        let before = doc.inspect();
        assert!(
            doc.edit(&[change(request())])
                .unwrap_err()
                .contains("changes calculated key")
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"set_cell","sheet":"stock","cell":"B5","input":"=1/0"})])
            .unwrap();
        assert!(
            doc.preview_distinct_rows(request())
                .unwrap_err()
                .contains("calculation error")
        );
        let blank = json!({"sheet":"stock","range":"H1:H5","keys":["H"]});
        assert_eq!(
            doc.preview_distinct_rows(blank.clone()).unwrap()["can_apply"],
            false
        );
        assert!(
            doc.edit(&[change(blank)])
                .unwrap_err()
                .contains("No worksheet cells")
        );
    }

    #[test]
    fn canonical_key_equality_folds_text_and_scalar_values_without_trimming() {
        let cases = [
            (Scalar::Text("TRUE".into()), Scalar::Bool(true), true),
            (Scalar::Text("2".into()), Scalar::Number(2.0), true),
            (Scalar::Text("02".into()), Scalar::Number(2.0), false),
            (Scalar::Text(" 2".into()), Scalar::Number(2.0), false),
            (Scalar::Text("".into()), Scalar::Empty, true),
            (Scalar::Text("0".into()), Scalar::Number(-0.0), true),
            (Scalar::Text("1E+21".into()), Scalar::Number(1e21), true),
        ];
        for (a, b, equal) in cases {
            assert_eq!(comparison_key(&a) == comparison_key(&b), equal);
        }
    }
}
