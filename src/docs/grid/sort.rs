use std::{cmp::Ordering, collections::BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Address, CalculatedCells, CellStyle, Document, Error, GRID_MAX_TOTAL_INPUT_BYTES, Range,
    Scalar, Sheet, filter::column_index, formula, pivot::overlaps, validate_input,
};

const MAX_SORT_CELLS: usize = 4096;
const MAX_SORT_KEYS: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Asc,
    Desc,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Key {
    column: String,
    order: Direction,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SortRange {
    sheet: String,
    range: String,
    #[serde(default)]
    header: bool,
    keys: Vec<Key>,
}

struct ValueKey {
    value: Scalar,
    folded: String,
}

impl ValueKey {
    fn read(cells: &CalculatedCells, address: Address) -> Result<Self, String> {
        let value = match cells.get(&address) {
            Some(cell) if cell.error.is_some() => {
                return Err(format!("Sort key {address} contains a calculation error"));
            }
            Some(cell) => cell.value.clone(),
            None => Scalar::Empty,
        };
        let folded = match &value {
            Scalar::Text(text) => text.to_lowercase(),
            _ => String::new(),
        };
        Ok(Self { value, folded })
    }

    fn compare(&self, other: &Self, order: Direction) -> Ordering {
        let rank = |value: &Scalar| match value {
            Scalar::Number(_) => 0,
            Scalar::Text(_) => 1,
            Scalar::Bool(_) => 2,
            Scalar::Empty => 3,
        };
        let left = rank(&self.value);
        let right = rank(&other.value);
        if left == 3 || right == 3 {
            return left.cmp(&right);
        }
        let result = match (&self.value, &other.value) {
            (Scalar::Number(a), Scalar::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Scalar::Text(_), Scalar::Text(_)) => self.folded.cmp(&other.folded),
            (Scalar::Bool(a), Scalar::Bool(b)) => a.cmp(b),
            _ => left.cmp(&right),
        };
        match order {
            Direction::Asc => result,
            Direction::Desc => result.reverse(),
        }
    }
}

struct SortRow {
    original: u32,
    keys: Vec<ValueKey>,
}

struct SortCell {
    destination: Address,
    input: Option<String>,
    style: Option<CellStyle>,
    error: Option<Error>,
}

struct SortPlan {
    data: Range,
    columns: Vec<(u32, Direction)>,
    rows: Vec<SortRow>,
    cells: Vec<SortCell>,
}

impl SortPlan {
    fn changes_order(&self) -> bool {
        self.rows
            .iter()
            .enumerate()
            .any(|(offset, row)| row.original != self.data.start.row() + offset as u32)
    }

    fn write(&self, doc: &mut Document, sheet: &str, work: &mut usize) -> Result<(), String> {
        let docs = doc.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let checks = docs.list_checks(index, self.data, work)?;
        let sheet = &mut docs.sheets[index];
        for cell in &self.cells {
            sheet.cells.remove(&cell.destination);
            sheet.styles.remove(&cell.destination);
            if let Some(input) = &cell.input {
                sheet.cells.insert(cell.destination, input.clone());
            }
            if let Some(style) = &cell.style {
                sheet.styles.insert(cell.destination, style.clone());
            }
        }
        checks.require(sheet)?;
        docs.grid_dirty = true;
        docs.calculate_grid_intermediate(work, "Worksheet sort")?;
        let cells = &docs.calculated_grid()?[index];
        for (row, destination) in self
            .rows
            .iter()
            .zip(self.data.start.row()..=self.data.end.row())
        {
            for (&(column, _), key) in self.columns.iter().zip(&row.keys) {
                let address = Address::new(destination, column);
                if ValueKey::read(cells, address)?.value != key.value {
                    return Err(format!(
                        "Sort changes the calculated value of key {address}. Choose keys that keep their values when moved."
                    ));
                }
            }
        }
        for cell in &self.cells {
            if let Some(result) = cells.get(&cell.destination)
                && (result.spill_from.is_some()
                    || result.spill_range.is_some()
                    || result.error.is_some() && result.error != cell.error)
            {
                return Err(format!(
                    "The sorted formula or spill at {} could not be retained safely",
                    cell.destination
                ));
            }
        }
        protect_hidden(&docs.sheets[index], cells, self.data)?;
        Ok(())
    }
}

fn protect_hidden(sheet: &Sheet, cells: &CalculatedCells, range: Range) -> Result<(), String> {
    let filtered = sheet.filtered_rows(cells)?;
    if let Some(row) = (range.start.row() + 1..=range.end.row() + 1)
        .find(|row| filtered.contains(row) || sheet.manually_hidden_rows.contains(row))
    {
        return Err(format!(
            "Worksheet sort includes hidden row {row}. Choose a visible range or clear the filter."
        ));
    }
    Ok(())
}

impl Document {
    fn plan_sort_range(&self, spec: &SortRange) -> Result<SortPlan, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let index = docs.sheet_index(&spec.sheet)?;
        let sheet = &docs.sheets[index];
        let range = Range::parse(&spec.range)?;
        let first = range.start.row() + u32::from(spec.header);
        if first >= range.end.row() || range.area() > MAX_SORT_CELLS {
            return Err(format!(
                "Worksheet sort needs at least two data rows and at most {MAX_SORT_CELLS} selected cells"
            ));
        }
        if sheet.xlsx_source_merges {
            return Err(
                "Worksheet sort cannot operate on a sheet imported with merged cells".into(),
            );
        }
        sheet.require_unreserved_pivot_range(range)?;
        for table in &sheet.tables {
            if overlaps(range, Range::parse(&table.range)?) {
                return Err("Worksheet sort cannot overlap a table".into());
            }
        }
        if spec.keys.is_empty() || spec.keys.len() > MAX_SORT_KEYS {
            return Err(format!("Choose between 1 and {MAX_SORT_KEYS} sort keys"));
        }
        let mut seen = BTreeSet::new();
        let columns = spec
            .keys
            .iter()
            .map(|key| {
                let column = column_index(&key.column)
                    .map_err(|_| "Use worksheet column letters as sort keys")?;
                if !range.contains(Address::new(first, column)) || !seen.insert(column) {
                    return Err("Use unique sort columns inside the worksheet range");
                }
                Ok((column, key.order))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let data = Range::new(Address::new(first, range.start.col()), range.end);
        let calculated = &docs.calculated_grid()?[index];
        protect_hidden(sheet, calculated, range)?;
        let mut rows = (first..=range.end.row())
            .map(|row| {
                let keys = columns
                    .iter()
                    .map(|(column, _)| ValueKey::read(calculated, Address::new(row, *column)))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok::<_, String>(SortRow {
                    original: row,
                    keys,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        rows.sort_by(|left, right| {
            left.keys
                .iter()
                .zip(&right.keys)
                .zip(&columns)
                .map(|((a, b), (_, order))| a.compare(b, *order))
                .find(|&order| order != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        });
        for address in data.cells() {
            if calculated.get(&address).is_some_and(|cell| {
                cell.spill_from.is_some()
                    || cell.spill_range.is_some()
                    || cell.error == Some(Error::Spill)
            }) {
                return Err(format!(
                    "Worksheet sort cannot include an array spill at {address}"
                ));
            }
            if let Some(expr) = sheet
                .cells
                .get(&address)
                .and_then(|input| input.strip_prefix('='))
                && formula::can_spill(&formula::parse(expr)?)
            {
                return Err(format!(
                    "Worksheet sort cannot move an array formula at {address}"
                ));
            }
        }
        let mut cells = Vec::new();
        let mut input_bytes = 0;
        for (destination, row) in (first..=range.end.row()).zip(&rows) {
            if destination == row.original {
                continue;
            }
            for column in range.start.col()..=range.end.col() {
                let source = Address::new(row.original, column);
                let address = Address::new(destination, column);
                let input = sheet
                    .cells
                    .get(&source)
                    .map(|input| {
                        if input.starts_with('=') {
                            formula::translate_references(
                                input,
                                destination as i32 - row.original as i32,
                                0,
                            )
                            .map_err(|error| format!("Cannot move {source} to {address}: {error}"))
                        } else {
                            Ok(input.clone())
                        }
                    })
                    .transpose()?;
                if let Some(input) = &input {
                    validate_input(input)?;
                    input_bytes += input.len();
                    if input_bytes > GRID_MAX_TOTAL_INPUT_BYTES {
                        return Err("Worksheet sort exceeds 1 MiB of moved cell input".into());
                    }
                }
                cells.push(SortCell {
                    destination: address,
                    input,
                    style: sheet.styles.get(&source).cloned(),
                    error: calculated.get(&source).and_then(|cell| cell.error),
                });
            }
        }
        Ok(SortPlan {
            data,
            columns,
            rows,
            cells,
        })
    }

    pub(crate) fn sort_range(&mut self, spec: SortRange, work: &mut usize) -> Result<(), String> {
        self.docs_mut()?
            .calculate_grid_intermediate(work, "Worksheet sort")?;
        let plan = self.plan_sort_range(&spec)?;
        if !plan.changes_order() {
            return Err("The worksheet rows are already in the requested order".into());
        }
        plan.write(self, &spec.sheet, work)
    }

    /// Previews original and destination row numbers for a worksheet sort.
    pub fn preview_sort_range(&self, request: Value) -> Result<Value, String> {
        let spec: SortRange = serde_json::from_value(request).map_err(|error| error.to_string())?;
        let plan = self.plan_sort_range(&spec)?;
        let changed = plan.changes_order();
        if changed {
            plan.write(&mut self.clone(), &spec.sheet, &mut 0)?;
        }
        let order: Vec<_> = plan
            .rows
            .iter()
            .zip(plan.data.start.row()..=plan.data.end.row())
            .map(|(row, destination)| {
                json!({
                    "original_row":row.original+1, "destination_row":destination+1,
                    "values":row.keys.iter().map(|key| &key.value).collect::<Vec<_>>(),
                })
            })
            .collect();
        Ok(json!({
            "sheet":spec.sheet, "range":Range::parse(&spec.range)?.canonical(),
            "header":spec.header, "keys":spec.keys, "rows":order, "can_apply":changed,
            "moved_rows":plan.rows.iter().zip(plan.data.start.row()..=plan.data.end.row())
                .filter(|(row,destination)| row.original!=*destination).count(),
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
                ["ID","Site","Qty","Price","Total"],
                ["a","West",3,5,"=C2*D2"],["b","East",2,8,"=C3*D3"],
                ["c","West",4,2,"=C4*D4"],["d","East",7,3,"=C5*D5"],["e","West",4,1,"=C6*D6"],
            ]}),
            json!({"op":"set_cell","sheet":"stock","cell":"G2","input":"outside"}),
            json!({"op":"set_cell","sheet":"stock","cell":"H2","input":"=E2"}),
            json!({"op":"format_range","sheet":"stock","range":"E5","bold":true}),
        ])
        .unwrap();
        doc
    }

    fn spec(range: &str, keys: Value) -> Value {
        json!({"sheet":"stock","range":range,"header":true,"keys":keys})
    }

    fn change(mut request: Value) -> Value {
        request["op"] = json!("sort_range");
        request
    }

    #[test]
    fn sorting_moves_relative_formulas_styles_and_stable_ties_with_the_row() {
        let mut doc = fixture();
        let request = spec(
            "A1:E6",
            json!([{"column":"B","order":"asc"},{"column":"C","order":"desc"}]),
        );
        let before = doc.inspect();
        let report = doc.preview_sort_range(request.clone()).unwrap();
        let mapping: Vec<_> = report["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["original_row"].clone())
            .collect();
        assert_eq!(json!(mapping), json!([5, 3, 4, 6, 2]));
        assert_eq!(doc.inspect(), before);
        doc.edit(&[change(request)]).unwrap();
        let selected = doc.sheet_range("stock", "A1:E6").unwrap();
        assert_eq!(selected["rows"][1][0]["value"], "d");
        assert_eq!(selected["rows"][3][0]["value"], "c");
        assert_eq!(selected["rows"][4][0]["value"], "e");
        assert_eq!(selected["rows"][1][4]["input"], "=C2*D2");
        assert_eq!(selected["rows"][1][4]["value"], 21.0);
        assert_eq!(selected["styles"]["E2"]["bold"], true);
        let outside = doc.sheet_range("stock", "G2:H2").unwrap();
        assert_eq!(outside["rows"][0][0]["value"], "outside");
        assert_eq!(outside["rows"][0][1]["input"], "=E2");
        assert_eq!(outside["rows"][0][1]["value"], 21.0);
    }

    #[test]
    fn typed_values_sort_with_blank_last_in_each_direction() {
        let values = [
            Scalar::Empty,
            Scalar::Bool(true),
            Scalar::Text("apple".into()),
            Scalar::Text("Apple".into()),
            Scalar::Number(2.0),
            Scalar::Bool(false),
            Scalar::Text("2".into()),
            Scalar::Number(-1.0),
        ];
        for (direction, expected) in [
            (Direction::Asc, [7, 4, 6, 2, 3, 5, 1, 0]),
            (Direction::Desc, [1, 5, 2, 3, 6, 4, 7, 0]),
        ] {
            let mut order: Vec<_> = values
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, value)| {
                    let folded = match &value {
                        Scalar::Text(text) => text.to_lowercase(),
                        _ => String::new(),
                    };
                    (index, ValueKey { value, folded })
                })
                .collect();
            order.sort_by(|a, b| a.1.compare(&b.1, direction));
            assert_eq!(
                order
                    .into_iter()
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn unsupported_sources_and_moving_calculated_keys_are_refused_atomically() {
        let mut doc = fixture();
        let request = spec("A1:E6", json!([{"column":"C","order":"desc"}]));
        doc.docs.as_mut().unwrap().sheets[0].xlsx_source_merges = true;
        assert!(
            doc.preview_sort_range(request.clone())
                .unwrap_err()
                .contains("merged cells")
        );
        doc.docs.as_mut().unwrap().sheets[0].xlsx_source_merges = false;
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .insert(2);
        assert!(
            doc.preview_sort_range(request.clone())
                .unwrap_err()
                .contains("hidden row 2")
        );
        doc.docs.as_mut().unwrap().sheets[0]
            .manually_hidden_rows
            .clear();
        doc.edit(&[json!({"op":"set_cell","sheet":"stock","cell":"C3","input":"=G2"})])
            .unwrap();
        let before = doc.inspect();
        assert!(
            doc.edit(&[change(request)])
                .unwrap_err()
                .contains("calculated value of key")
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"set_cell","sheet":"stock","cell":"D2","input":"=SEQUENCE(2)"})])
            .unwrap();
        let request = spec("A1:E6", json!([{"column":"B","order":"asc"}]));
        assert!(
            doc.preview_sort_range(request)
                .unwrap_err()
                .contains("array spill")
        );
    }
}
