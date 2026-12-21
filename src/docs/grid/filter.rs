use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::{
    Address, CalculatedCells, Document, GRID_MAX_CELLS, GRID_MAX_ROWS, Range, Scalar, Sheet,
};

const MAX_COLUMNS: usize = 16;
pub(super) const MAX_VALUES: usize = 32;
const MAX_VALUE_BYTES: usize = 256;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RangeFilter {
    pub(super) range: String,
    #[serde(default)]
    pub(super) criteria: Vec<Criterion>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Criterion {
    pub(super) column: String,
    pub(super) condition: Condition,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Condition {
    Text {
        #[serde(default)]
        values: Vec<String>,
        #[serde(default)]
        blanks: bool,
    },
    Number {
        operator: Operator,
        value: f64,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Operator {
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
}

impl Operator {
    fn matches(self, number: f64, threshold: f64) -> bool {
        match self {
            Self::Equal => number == threshold,
            Self::NotEqual => number != threshold,
            Self::LessThan => number < threshold,
            Self::LessThanOrEqual => number <= threshold,
            Self::GreaterThan => number > threshold,
            Self::GreaterThanOrEqual => number >= threshold,
        }
    }
}

pub(super) fn column_name(column: u32) -> String {
    let mut name = Address::new(0, column).to_string();
    name.pop();
    name
}

pub(super) fn column_index(name: &str) -> Result<u32, String> {
    if name.is_empty() || name.len() > 2 || !name.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Err("Filter columns must use worksheet letters such as B or AA".into());
    }
    Ok(Address::parse(&format!("{name}1"))?.col())
}

impl RangeFilter {
    pub(super) fn bounds(&self) -> Result<Range, String> {
        let bounds = Range::parse(&self.range)?;
        if bounds.start.row() == bounds.end.row() {
            return Err("The filter range needs a header row and at least one data row".into());
        }
        Ok(bounds)
    }

    pub(super) fn normalize(&mut self) -> Result<(), String> {
        let bounds = self.bounds()?;
        self.range = bounds.canonical();
        if self.criteria.len() > MAX_COLUMNS {
            return Err(format!(
                "A filter supports up to {MAX_COLUMNS} criteria columns"
            ));
        }
        let mut columns = BTreeSet::new();
        for criterion in &mut self.criteria {
            let column = column_index(&criterion.column)?;
            if !(bounds.start.col()..=bounds.end.col()).contains(&column) || !columns.insert(column)
            {
                return Err("Use distinct filter columns within the range".into());
            }
            criterion.column = column_name(column);
            match &mut criterion.condition {
                Condition::Text { values, blanks } => {
                    if values.len() > MAX_VALUES
                        || (values.is_empty() && !*blanks)
                        || values.iter().any(|text| {
                            text.is_empty()
                                || text.len() > MAX_VALUE_BYTES
                                || text.chars().any(char::is_control)
                                || text.contains(['\u{fffe}', '\u{ffff}'])
                        })
                    {
                        return Err(format!(
                            "Text criteria need up to {MAX_VALUES} nonempty single-line values ({MAX_VALUE_BYTES} bytes each), or Include blanks"
                        ));
                    }
                    values.sort_by_cached_key(|value| value.to_lowercase());
                    values.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
                }
                Condition::Number { value, .. } if !value.is_finite() => {
                    return Err("Numeric filter criteria must be finite".into());
                }
                Condition::Number { .. } => {}
            }
        }
        self.criteria
            .sort_by_key(|criterion| (criterion.column.len(), criterion.column.clone()));
        Ok(())
    }

    pub(super) fn validate_sheet(&self, sheet: &Sheet) -> Result<(), String> {
        self.clone().normalize()?;
        let filter = self.bounds()?;
        for table in &sheet.tables {
            let table = Range::parse(&table.range)?;
            if filter.start.row() < table.end.row() && table.start.row() <= filter.end.row() {
                return Err("Filter data rows cannot intersect table rows".into());
            }
        }
        if !sheet.pivots.is_empty() {
            return Err("Worksheet filters and pivot reports cannot occupy the same sheet".into());
        }
        Ok(())
    }

    fn excluded_rows(&self, cells: &CalculatedCells) -> Result<BTreeSet<u32>, String> {
        let bounds = self.bounds()?;
        let columns = self
            .criteria
            .iter()
            .map(|criterion| {
                let values = match &criterion.condition {
                    Condition::Text { values, .. } => {
                        values.iter().map(|text| text.to_lowercase()).collect()
                    }
                    Condition::Number { .. } => HashSet::new(),
                };
                Ok((
                    column_index(&criterion.column)?,
                    &criterion.condition,
                    values,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut hidden = BTreeSet::new();
        if columns.is_empty() {
            return Ok(hidden);
        }
        for row in bounds.start.row() + 1..=bounds.end.row() {
            if columns.iter().any(|(column, condition, values)| {
                let cell = cells.get(&Address::new(row, *column));
                if cell.is_some_and(|cell| cell.error.is_some()) {
                    return true;
                }
                let value = cell.map_or(&Scalar::Empty, |cell| &cell.value);
                let matches = match (condition, value) {
                    (Condition::Text { blanks, .. }, Scalar::Empty) => *blanks,
                    (Condition::Text { blanks, .. }, Scalar::Text(text)) if text.is_empty() => {
                        *blanks
                    }
                    (Condition::Text { .. }, Scalar::Text(text)) => {
                        values.contains(&text.to_lowercase())
                    }
                    (Condition::Number { operator, value }, Scalar::Number(number)) => {
                        number.is_finite() && operator.matches(*number, *value)
                    }
                    _ => false,
                };
                !matches
            }) {
                hidden.insert(row + 1);
            }
        }
        Ok(hidden)
    }
}

impl Sheet {
    pub(super) fn validate_filter(&self) -> Result<(), String> {
        if self.manually_hidden_rows.len() > GRID_MAX_CELLS
            || self
                .manually_hidden_rows
                .iter()
                .any(|row| !(1..=GRID_MAX_ROWS).contains(row))
        {
            return Err("Invalid or excessive hidden worksheet rows".into());
        }
        if let Some(filter) = &self.range_filter {
            filter.validate_sheet(self)?;
        }
        Ok(())
    }

    pub(super) fn filtered_rows(&self, cells: &CalculatedCells) -> Result<BTreeSet<u32>, String> {
        self.range_filter
            .as_ref()
            .map(|filter| filter.excluded_rows(cells))
            .transpose()
            .map(Option::unwrap_or_default)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetRangeFilter {
    sheet: String,
    #[serde(deserialize_with = "read_definition")]
    filter: Option<RangeFilter>,
}

fn read_definition<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<RangeFilter>, D::Error> {
    Option::deserialize(deserializer)
}

impl Document {
    /// Reports the saved criteria and original one-based row numbers in a worksheet.
    pub fn sheet_range_filter(&self, sheet: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let index = docs.sheet_index(sheet)?;
        let sheet = &docs.sheets[index];
        let hidden = sheet.filtered_rows(&docs.calculated_grid()?[index])?;
        let matching = sheet
            .range_filter
            .as_ref()
            .map(|filter| -> Result<Vec<u32>, String> {
                let range = filter.bounds()?;
                Ok((range.start.row() + 2..=range.end.row() + 1)
                    .filter(|row| {
                        !hidden.contains(row) && !sheet.manually_hidden_rows.contains(row)
                    })
                    .collect())
            })
            .transpose()?;
        Ok(json!({
            "sheet": sheet.id, "name": sheet.name, "filter": sheet.range_filter,
            "filtered_rows": hidden, "manually_hidden_rows": sheet.manually_hidden_rows,
            "visible_data_rows": matching,
        }))
    }

    pub(crate) fn set_range_filter(&mut self, mut edit: SetRangeFilter) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        let sheet = &mut docs.sheets[index];
        if let Some(filter) = &mut edit.filter {
            filter.normalize()?;
            filter.validate_sheet(sheet)?;
        }
        if sheet.range_filter == edit.filter {
            return Err("The requested worksheet filter is already saved".into());
        }
        sheet.range_filter = edit.filter;
        docs.grid_dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"inventory","name":"Inventory"}),
            json!({"op":"set_range","sheet":"inventory","start":"A1","values":[
                ["ID","Site","Qty"],["A","North","=E1"],["B","South",4],["C","north",7],
                ["D","North","'11"],["E","North","=1/0"],["F",null,12],
            ]}),
            json!({"op":"set_cell","sheet":"inventory","cell":"E1","input":"2"}),
        ])
        .unwrap();
        doc
    }

    fn filter() -> Value {
        json!({"op":"set_range_filter","sheet":"inventory","filter":{"range":"A1:C7","criteria":[
            {"column":"B","condition":{"kind":"text","values":["North"]}},
            {"column":"C","condition":{"kind":"number","operator":"greater_than","value":3}},
        ]}})
    }

    fn report(doc: &Document) -> Value {
        doc.sheet_range_filter("inventory").unwrap()
    }

    #[test]
    fn workbook_filter_round_trips_and_tracks_a_dependent_formula() {
        let mut doc = fixture();
        doc.edit(&[filter()]).unwrap();
        assert_eq!(report(&doc)["visible_data_rows"], json!([4]));
        assert_eq!(report(&doc)["filtered_rows"], json!([2, 3, 5, 6, 7]));
        let mut reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        let sheet = "sheet-1";
        let roundtrip = reopened.sheet_range_filter(sheet).unwrap();
        assert_eq!(roundtrip["filter"], report(&doc)["filter"]);
        assert_eq!(roundtrip["filtered_rows"], report(&doc)["filtered_rows"]);
        assert_eq!(
            reopened.sheet_range(sheet, "A1:C7").unwrap()["rows"],
            doc.sheet_range("inventory", "A1:C7").unwrap()["rows"]
        );
        reopened
            .edit(&[json!({"op":"set_cell","sheet":sheet,"cell":"E1","input":"5"})])
            .unwrap();
        let revised = reopened.sheet_range_filter(sheet).unwrap();
        assert_eq!(revised["visible_data_rows"], json!([2, 4]));
        assert_eq!(revised["filtered_rows"], json!([3, 5, 6, 7]));
    }

    #[test]
    fn independent_hidden_rows_survive_until_overlapping_export_is_refused() {
        let mut doc = fixture();
        doc.docs.as_mut().unwrap().sheets[0].manually_hidden_rows = BTreeSet::from([4, 9]);
        doc.edit(&[filter()]).unwrap();
        assert_eq!(report(&doc)["visible_data_rows"], json!([]));
        let mut reopened = Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap();
        assert_eq!(
            reopened.sheet_range_filter("sheet-1").unwrap()["manually_hidden_rows"],
            json!([4, 9])
        );
        reopened
            .edit(&[json!({"op":"set_cell","sheet":"sheet-1","cell":"C4","input":"1"})])
            .unwrap();
        assert!(
            reopened
                .export_xlsx()
                .unwrap_err()
                .contains("manually hidden rows also fail")
        );
        reopened
            .edit(&[json!({"op":"set_range_filter","sheet":"sheet-1","filter":null})])
            .unwrap();
        let unfiltered = Document::from_xlsx(&reopened.export_xlsx().unwrap()).unwrap();
        assert_eq!(
            unfiltered.sheet_range_filter("sheet-1").unwrap()["manually_hidden_rows"],
            json!([4, 9])
        );
    }

    #[test]
    fn invalid_filter_is_atomic_and_blank_choice_is_explicit() {
        let mut doc = fixture();
        let mut invalid = filter();
        invalid["filter"]["criteria"][1]["column"] = json!("B");
        assert!(doc.edit(&[invalid]).is_err());
        assert!(report(&doc)["filter"].is_null());
        let mut blanks = filter();
        blanks["filter"]["criteria"][0]["condition"] =
            json!({"kind":"text","values":[],"blanks":true});
        doc.edit(&[blanks]).unwrap();
        assert_eq!(report(&doc)["visible_data_rows"], json!([7]));
    }
}
