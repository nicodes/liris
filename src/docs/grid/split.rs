//! Plan text-to-columns edits against the workbook that will receive them.

use super::{
    Address, GRID_MAX_CELLS, GRID_MAX_COLUMNS, Input, Range, Scalar, delimited, validate_input,
};
use crate::Document;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SplitColumn {
    pub sheet: String,
    pub range: String,
    pub separator: char,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
}

#[derive(Serialize)]
struct SplitPlan {
    source: String,
    destination: String,
    rows: Vec<Vec<String>>,
}

impl SplitPlan {
    fn write(self, doc: &mut Document, id: &str, work: &mut usize) -> Result<(), String> {
        let (start, _) = self
            .destination
            .split_once(':')
            .unwrap_or((&self.destination, ""));
        let columns = self.rows.iter().map(Vec::len).max().unwrap_or(1);
        let rows = self
            .rows
            .into_iter()
            .map(|row| {
                let mut inputs: Vec<_> = row
                    .into_iter()
                    .map(|value| Input::Text(delimited::literal_input(value, true)))
                    .collect();
                inputs.resize_with(columns, || Input::Text(String::new()));
                inputs
            })
            .collect();
        doc.set_range(id, start, rows, work)
    }
}

impl Document {
    fn plan_split(&self, spec: &SplitColumn) -> Result<SplitPlan, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(&spec.sheet)?;
        let sheet = &docs.sheets[index];
        let source = Range::parse(&spec.range)?;
        if source.cols() != 1 {
            return Err("Select a single column to split".into());
        }
        if spec.separator == '"' || (spec.separator.is_control() && spec.separator != '\t') {
            return Err(
                "Use a printable separator or a tab. Double quotes delimit quoted fields.".into(),
            );
        }
        sheet.require_unreserved_pivot_range(source)?;
        let start = spec
            .destination
            .as_deref()
            .map(Address::parse)
            .transpose()?
            .unwrap_or(source.start);
        let max_fields = (GRID_MAX_COLUMNS - start.col()) as usize;
        let all_cells = docs.calculated_grid()?;
        let cells = &all_cells[index];
        let mut rows = Vec::new();
        let mut width = 1;
        for address in source.cells() {
            let raw = match cells.get(&address) {
                None => "",
                Some(cell)
                    if cell.spill_from.is_some()
                        || cell
                            .input
                            .as_deref()
                            .is_some_and(|input| input.starts_with('=')) =>
                {
                    return Err(format!("Cannot split formula or spill cell {address}"));
                }
                Some(cell) => match &cell.value {
                    Scalar::Text(text) => text,
                    _ => cell
                        .input
                        .as_deref()
                        .ok_or_else(|| format!("Cell {address} has no stored text"))?,
                },
            };
            let fields = delimited::split_record(raw, spec.separator, max_fields)
                .map_err(|error| format!("Cannot split {address}: {error}"))?;
            for field in &fields {
                validate_input(&delimited::literal_input(field.clone(), true))?;
            }
            width = width.max(fields.len());
            if (rows.len() + 1) * width > GRID_MAX_CELLS {
                return Err(format!(
                    "Split output exceeds the {GRID_MAX_CELLS} cell limit"
                ));
            }
            rows.push(fields);
        }
        let end = start
            .shifted((rows.len() - 1) as u32, (width - 1) as u32)
            .ok_or("Split output exceeds the sheet bounds")?;
        let destination = Range::new(start, end);
        destination.check_size()?;
        sheet.require_unreserved_pivot_range(destination)?;
        sheet.require_clear_table_headers(destination)?;
        for address in destination.cells() {
            if source.contains(address) {
                if start != source.start {
                    return Err("Choose a destination outside the source column or use its first cell to split in place.".into());
                }
                continue;
            }
            if cells.contains_key(&address) || sheet.cells.contains_key(&address) {
                return Err(format!(
                    "Split destination {address} is occupied. Choose an empty destination."
                ));
            }
        }
        Ok(SplitPlan {
            source: source.canonical(),
            destination: destination.canonical(),
            rows,
        })
    }

    pub(crate) fn split_column(
        &mut self,
        spec: SplitColumn,
        work: &mut usize,
    ) -> Result<(), String> {
        self.docs_mut()?
            .calculate_grid_intermediate(work, "Column split")?;
        self.plan_split(&spec)?.write(self, &spec.sheet, work)
    }

    /// Preview a spreadsheet split with the same validation used at commit.
    pub fn preview_column_split(
        &self,
        sheet: &str,
        range: &str,
        separator: char,
        destination: Option<String>,
    ) -> Result<serde_json::Value, String> {
        let spec = SplitColumn {
            sheet: sheet.into(),
            range: range.into(),
            separator,
            destination,
        };
        let plan = self.plan_split(&spec)?;
        let json = serde_json::to_value(&plan).map_err(|error| error.to_string())?;
        let mut trial = self.clone();
        plan.write(&mut trial, sheet, &mut 0)?;
        trial.docs_mut()?.calculate_grid()?;
        Ok(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"s"}),
            json!({"op":"set_range","sheet":"s","start":"A1","values":[
                [r#""Lyon, FR",001,,=1+1,"And ""or""","#],
                ["東京, false ,007"],
                [null],
            ]}),
        ])
        .unwrap();
        doc
    }

    #[test]
    fn split_preserves_quotes_empty_fields_and_literal_types() {
        let mut doc = sample();
        let before = doc.inspect();
        let preview = doc
            .preview_column_split("s", "A1:A3", ',', Some("C1".into()))
            .unwrap();
        assert_eq!(preview["destination"], "C1:H3");
        assert_eq!(
            preview["rows"],
            json!([
                ["Lyon, FR", "001", "", "=1+1", "And \"or\"", ""],
                ["東京", " false ", "007"],
                [""],
            ])
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"split_column","sheet":"s","range":"A1:A3","separator":",","destination":"C1"})]).unwrap();
        let range = doc.sheet_range("s", "A1:H3").unwrap();
        assert_eq!(
            range["rows"][0][0]["value"],
            before["docs"]["sheets"][0]["cells"]["A1"]["value"]
        );
        assert_eq!(range["rows"][0][3]["value"], "001");
        assert!(range["rows"][0][4].is_null());
        assert_eq!(range["rows"][0][5]["value"], "=1+1");
        assert_eq!(range["rows"][1][2]["value"], "東京");
        assert_eq!(range["rows"][1][3]["value"], " false ");
        assert!(
            range["rows"][2]
                .as_array()
                .unwrap()
                .iter()
                .all(serde_json::Value::is_null)
        );
    }

    #[test]
    fn split_guard_rejects_occupied_spilled_malformed_and_protected_ranges_atomically() {
        let mut doc = sample();
        doc.edit(&[
            json!({"op":"set_cell","sheet":"s","cell":"A4","input":"\"open"}),
            json!({"op":"set_cell","sheet":"s","cell":"I1","input":"=SEQUENCE(1,2)"}),
            json!({"op":"set_cell","sheet":"s","cell":"D8","input":"locked"}),
            json!({"op":"add_table","sheet":"s","id":"tab","range":"D8:E9"}),
            json!({"op":"set_list_validation","sheet":"s","range":"N1","values":["safe"],"policy":"stop"}),
        ]).unwrap();
        let before = doc.inspect();
        for (range, destination, message) in [
            ("A1:A4", "B1", "unclosed quoted field"),
            ("A1", "D8", "table"),
            ("A1", "J1", "occupied"),
            ("J1", "B1", "spill"),
            ("I1", "B1", "formula"),
            ("A1", "N1", "validation"),
            ("A1", "IV1", "column bounds"),
        ] {
            let problem = doc
                .preview_column_split("s", range, ',', Some(destination.into()))
                .unwrap_err();
            assert!(problem.to_lowercase().contains(message), "{problem}");
            let edit = json!({"op":"split_column","sheet":"s","range":range,"separator":",","destination":destination});
            assert!(doc.edit(&[edit]).is_err(), "{range} to {destination}");
            assert_eq!(doc.inspect(), before);
        }
        let edit = json!({"op":"split_column","sheet":"s","range":"A1","separator":",","destination":"B1"});
        assert!(
            doc.edit(&[
                json!({"op":"set_cell","sheet":"s","cell":"B1","input":"new occupant"}),
                edit
            ])
            .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn quoted_newlines_and_unicode_separator_are_unambiguous() {
        assert_eq!(
            delimited::split_record("\"α\nβ\"•東京••001", '•', 4).unwrap(),
            ["α\nβ", "東京", "", "001"],
        );
        assert!(delimited::split_record("α\nβ•東京", '•', 2).is_err());
        assert!(delimited::split_record("\"α\" β•東京", '•', 2).is_err());
    }
}
