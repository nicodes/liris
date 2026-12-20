use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Address, CellStyle, Document, GRID_MAX_TOTAL_INPUT_BYTES, Range, Sheet, formula, validate_input,
};

const MAX_FILL_CELLS: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FillDown {
    pub(crate) sheet: String,
    pub(crate) range: String,
    #[serde(default)]
    pub(crate) overwrite: bool,
}

struct FillCell {
    address: Address,
    source: Address,
    input: Option<String>,
    style: Option<CellStyle>,
}

struct FillPlan {
    source: Range,
    target: Range,
    changes: Vec<FillCell>,
    occupied: Vec<Address>,
}

impl FillPlan {
    fn write(&self, document: &mut Document, sheet: &str, work: &mut usize) -> Result<(), String> {
        let docs = document.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let checks = docs.list_checks(index, self.target, work)?;
        let sheet = &mut docs.sheets[index];
        for change in &self.changes {
            save_cell(&mut sheet.cells, change.address, change.input.clone());
            save_cell(&mut sheet.styles, change.address, change.style.clone());
        }
        checks.require(sheet)?;
        docs.grid_dirty = true;
        Ok(())
    }
}

fn save_cell<T>(
    map: &mut std::collections::BTreeMap<Address, T>,
    address: Address,
    value: Option<T>,
) {
    if let Some(value) = value {
        map.insert(address, value);
    } else {
        map.remove(&address);
    }
}

fn different(sheet: &Sheet, change: &FillCell) -> bool {
    sheet.cells.get(&change.address) != change.input.as_ref()
        || sheet.styles.get(&change.address) != change.style.as_ref()
}

impl Document {
    fn plan_fill_down(&self, spec: &FillDown) -> Result<FillPlan, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let index = docs.sheet_index(&spec.sheet)?;
        let sheet = &docs.sheets[index];
        let range = Range::parse(&spec.range)?;
        if range.start.row() == range.end.row() || range.area() > MAX_FILL_CELLS {
            return Err(format!(
                "Fill Down needs at least two rows and at most {MAX_FILL_CELLS} selected cells"
            ));
        }
        let source = Range::new(
            range.start,
            Address::new(range.start.row(), range.end.col()),
        );
        let target = Range::new(
            Address::new(range.start.row() + 1, range.start.col()),
            range.end,
        );
        sheet.require_unreserved_pivot_range(range)?;
        sheet
            .require_clear_table_headers(range)
            .map_err(|_| "Fill Down cannot include a table header")?;
        let cells = &docs.calculated_grid()?[index];
        let filtered = sheet.filtered_rows(cells)?;
        let mut rows = range.start.row() + 1..=range.end.row() + 1;
        if let Some(row) =
            rows.find(|row| filtered.contains(row) || sheet.manually_hidden_rows.contains(row))
        {
            return Err(format!(
                "Fill Down includes hidden row {row}. Use a visible range or clear the worksheet filter."
            ));
        }
        for address in range.cells() {
            if cells.get(&address).is_some_and(|cell| {
                cell.spill_from.is_some()
                    || cell.spill_range.is_some()
                    || cell.error == Some(super::Error::Spill)
            }) {
                return Err(format!(
                    "Fill Down cannot include an array spill at {address}"
                ));
            }
        }
        for address in source.cells() {
            if let Some(expression) = sheet
                .cells
                .get(&address)
                .and_then(|input| input.strip_prefix('='))
                && formula::can_spill(&formula::parse(expression)?)
            {
                return Err(format!(
                    "Fill Down cannot copy the array formula at {address}"
                ));
            }
        }
        let mut changes = Vec::new();
        let mut occupied = Vec::new();
        let mut input_bytes = 0;
        for address in target.cells() {
            let source = Address::new(source.start.row(), address.col());
            let input = sheet
                .cells
                .get(&source)
                .map(|input| {
                    if input.starts_with('=') {
                        formula::translate_references(
                            input,
                            (address.row() - source.row()) as i32,
                            0,
                        )
                        .map_err(|error| format!("Cannot fill {address} from {source}: {error}"))
                    } else {
                        Ok(input.clone())
                    }
                })
                .transpose()?;
            if let Some(input) = &input {
                validate_input(input)?;
                input_bytes += input.len();
                if input_bytes > GRID_MAX_TOTAL_INPUT_BYTES {
                    return Err("Fill Down generates more than 1 MiB of cell input".into());
                }
            }
            let change = FillCell {
                address,
                source,
                input,
                style: sheet.styles.get(&source).cloned(),
            };
            if different(sheet, &change) {
                if sheet.cells.contains_key(&address) || sheet.styles.contains_key(&address) {
                    occupied.push(address);
                }
                changes.push(change);
            }
        }
        Ok(FillPlan {
            source,
            target,
            changes,
            occupied,
        })
    }

    pub(crate) fn fill_down(&mut self, spec: FillDown, work: &mut usize) -> Result<(), String> {
        self.docs_mut()?
            .calculate_grid_intermediate(work, "Fill Down")?;
        let plan = self.plan_fill_down(&spec)?;
        if plan.changes.is_empty() {
            return Err("The selected cells already match Fill Down".into());
        }
        if !spec.overwrite
            && let Some(address) = plan.occupied.first()
        {
            return Err(format!(
                "Fill Down would overwrite {address}. Review the preview and explicitly allow overwrite."
            ));
        }
        plan.write(self, &spec.sheet, work)
    }

    /// Previews the same bounded worksheet fill used at commit.
    pub fn preview_fill_down(
        &self,
        sheet: &str,
        range: &str,
        overwrite: bool,
    ) -> Result<Value, String> {
        let spec = FillDown {
            sheet: sheet.into(),
            range: range.into(),
            overwrite,
        };
        let plan = self.plan_fill_down(&spec)?;
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let index = docs.sheet_index(sheet)?;
        let before = &docs.sheets[index];
        let original = &docs.calculated_grid()?[index];
        let mut trial = self.clone();
        plan.write(&mut trial, sheet, &mut 0)?;
        trial.docs_mut()?.calculate_grid()?;
        let docs = trial
            .docs
            .as_ref()
            .ok_or("This project has no worksheets")?;
        let after = &docs.calculated_grid()?[index];
        let changes: Vec<_> = plan
            .changes
            .iter()
            .map(|change| {
                let address = change.address;
                json!({
                    "cell": address, "source": change.source,
                    "before": original.get(&address), "after": after.get(&address),
                    "before_style": before.styles.get(&address), "after_style": change.style,
                })
            })
            .collect();
        Ok(json!({
            "sheet": before.id,
            "range": Range::new(plan.source.start, plan.target.end).canonical(),
            "source": plan.source.canonical(), "target": plan.target.canonical(),
            "can_apply": !changes.is_empty() && (overwrite || plan.occupied.is_empty()),
            "overwrite": overwrite, "occupied": plan.occupied, "changes": changes,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"inventory","name":"Inventory"}),
            json!({"op":"add_sheet","id":"rates","name":"Team Rates"}),
            json!({"op":"set_range","sheet":"rates","start":"A2","values":[[2],[4],[6],[8]]}),
            json!({"op":"set_range","sheet":"inventory","start":"A2","values":[
                [1,2,3,"='Team Rates'!A2*$H$1+C$2+$A2","'007",true,null],
                [2,4,5,"occupied",15,false,"remove"],
                [3,6,7,null,null,null,null],
            ]}),
            json!({"op":"set_cell","sheet":"inventory","cell":"H1","input":"10"}),
            json!({"op":"format_range","sheet":"inventory","range":"D2:G2","bold":true}),
        ])
        .unwrap();
        doc
    }

    fn change(range: &str, overwrite: bool) -> Value {
        json!({"op":"fill_down","sheet":"inventory","range":range,"overwrite":overwrite})
    }

    #[test]
    fn fill_down_shifts_qualified_references_and_copies_types_and_style() {
        let mut doc = sample();
        let before = doc.inspect();
        let preview = doc.preview_fill_down("inventory", "D2:G4", false).unwrap();
        assert_eq!(preview["occupied"], json!(["D3", "E3", "F3", "G3"]));
        assert_eq!(preview["can_apply"], false);
        assert_eq!(preview["changes"][0]["before"]["value"], "occupied");
        assert_eq!(
            preview["changes"][0]["after"]["input"],
            "='Team Rates'!A3*$H$1+C$2+$A3"
        );
        assert_eq!(preview["changes"][0]["after"]["value"], 45.0);
        assert_eq!(preview["changes"][0]["after_style"]["bold"], true);
        assert_eq!(doc.inspect(), before);
        assert!(doc.edit(&[change("D2:G4", false)]).is_err());
        assert_eq!(doc.inspect(), before);
        doc.edit(&[change("D2:G4", true)]).unwrap();
        let data = doc.sheet_range("inventory", "D2:G4").unwrap();
        assert_eq!(data["rows"][2][0]["value"], 66.0);
        assert_eq!(data["rows"][2][1]["value"], "007");
        assert_eq!(data["rows"][2][2]["value"], true);
        assert!(data["rows"][2][3].is_null());
        assert_eq!(data["styles"]["G4"]["bold"], true);
        let reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        // XLSX stores a typed boolean without preserving its input spelling.
        let mut expected = data["rows"].clone();
        for row in expected.as_array_mut().unwrap() {
            assert_eq!(row[2]["input"], "true");
            row[2]["input"] = json!("TRUE");
        }
        assert_eq!(
            reopened.sheet_range("sheet-1", "D2:G4").unwrap()["rows"],
            expected
        );
    }

    #[test]
    fn fill_down_refuses_hidden_spill_and_out_of_bounds_rows() {
        let mut doc = sample();
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .insert(3);
        assert!(
            doc.preview_fill_down("inventory", "D2:D4", true)
                .unwrap_err()
                .contains("hidden row 3")
        );
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .clear();
        doc.edit(&[
            json!({"op":"set_cell","sheet":"inventory","cell":"J2","input":"=SEQUENCE(3)"}),
            json!({"op":"set_cell","sheet":"inventory","cell":"K2","input":"=A65536"}),
        ])
        .unwrap();
        let baseline = doc.inspect();
        assert!(
            doc.edit(&[change("J2:J4", true)])
                .unwrap_err()
                .contains("array spill")
        );
        assert!(
            doc.edit(&[change("K2:K3", true)])
                .unwrap_err()
                .contains("leaves the grid bounds")
        );
        assert_eq!(doc.inspect(), baseline);
        doc.edit(&[
            json!({"op":"set_range_filter","sheet":"inventory","filter":{
                "range":"B2:B4","criteria":[{"column":"B","condition":{"kind":"number",
                "operator":"greater_than","value":5}}]
            }}),
        ])
        .unwrap();
        assert!(
            doc.edit(&[change("D2:D4", true)])
                .unwrap_err()
                .contains("hidden row 3")
        );
    }
}
