use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Address, Document, Range, Sheet, valid_layer_id};
use crate::present;

mod report;
#[cfg(test)]
mod tests;

pub const GRID_MAX_PIVOTS: usize = 16;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Function {
    #[default]
    Sum,
    Count,
    Average,
    Min,
    Max,
    Product,
    CountNumbers,
    DistinctCount,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Sort {
    #[default]
    LabelAsc,
    LabelDesc,
    Source,
    TotalAsc,
    TotalDesc,
}

impl Sort {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Totals {
    #[default]
    On,
    Off,
    Rows,
    Columns,
}

impl Totals {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn rows(self) -> bool {
        matches!(self, Self::On | Self::Rows)
    }

    fn columns(self) -> bool {
        matches!(self, Self::On | Self::Columns)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pivot {
    id: String,
    range: String,
    at: Address,
    rows: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    columns: Option<String>,
    values: String,
    function: Function,
    #[serde(default, skip_serializing_if = "Sort::is_default")]
    row_sort: Sort,
    #[serde(default, skip_serializing_if = "Sort::is_default")]
    column_sort: Sort,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    row_items: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    column_items: Vec<String>,
    #[serde(default, skip_serializing_if = "Totals::is_default")]
    grand_totals: Totals,
    output_range: String,
    snapshot_digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PivotEdit {
    sheet: String,
    id: String,
    #[serde(default, deserialize_with = "present")]
    range: Option<String>,
    #[serde(default, deserialize_with = "present")]
    at: Option<Address>,
    #[serde(default, deserialize_with = "present")]
    rows: Option<String>,
    #[serde(default, deserialize_with = "present")]
    columns: Option<String>,
    #[serde(default, deserialize_with = "present")]
    values: Option<String>,
    #[serde(default, deserialize_with = "present")]
    function: Option<Function>,
    #[serde(default, deserialize_with = "present")]
    row_sort: Option<Sort>,
    #[serde(default, deserialize_with = "present")]
    column_sort: Option<Sort>,
    #[serde(default, deserialize_with = "present")]
    row_items: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    column_items: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    grand_totals: Option<Totals>,
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Pivot>, D::Error> {
    struct Pivots;
    impl<'de> de::Visitor<'de> for Pivots {
        type Value = Vec<Pivot>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "at most {GRID_MAX_PIVOTS} pivot reports")
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut pivots = Vec::new();
            while pivots.len() < GRID_MAX_PIVOTS {
                match seq.next_element()? {
                    Some(pivot) => pivots.push(pivot),
                    None => return Ok(pivots),
                }
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("document exceeds the pivot report limit"));
            }
            Ok(pivots)
        }
    }
    deserializer.deserialize_seq(Pivots)
}

pub(super) fn overlaps(a: Range, b: Range) -> bool {
    a.start.row() <= b.end.row()
        && b.start.row() <= a.end.row()
        && a.start.col() <= b.end.col()
        && b.start.col() <= a.end.col()
}

impl Pivot {
    pub(super) fn view(&self) -> Value {
        let mut output = json!({
            "id":self.id,"range":self.range,"at":self.at,"rows":self.rows,"values":self.values,
            "function":self.function,"output_range":self.output_range
        });
        if let Some(columns) = &self.columns {
            output["columns"] = json!(columns);
        }
        if !self.row_sort.is_default() {
            output["row_sort"] = json!(self.row_sort);
        }
        if !self.column_sort.is_default() {
            output["column_sort"] = json!(self.column_sort);
        }
        if !self.row_items.is_empty() {
            output["row_items"] = json!(self.row_items);
        }
        if !self.column_items.is_empty() {
            output["column_items"] = json!(self.column_items);
        }
        if !self.grand_totals.is_default() {
            output["grand_totals"] = json!(self.grand_totals);
        }
        output
    }

    fn source(&self) -> Result<Range, String> {
        if self.id.len() > 255 || !valid_layer_id(&self.id) {
            return Err("invalid pivot ID".into());
        }
        for field in [
            Some(self.rows.as_str()),
            self.columns.as_deref(),
            Some(self.values.as_str()),
        ]
        .into_iter()
        .flatten()
        {
            if field.trim().is_empty() || field.len() > super::GRID_MAX_INPUT_BYTES {
                return Err(
                    "pivot field names must be nonblank and within the grid text limit".into(),
                );
            }
        }
        if self.columns.is_none()
            && (!self.column_sort.is_default() || !self.column_items.is_empty())
        {
            return Err("column sort or items require a column field".into());
        }
        for items in [&self.row_items, &self.column_items] {
            if items.len() > super::GRID_MAX_CELLS
                || items
                    .iter()
                    .any(|item| item.is_empty() || item.len() > super::GRID_MAX_INPUT_BYTES)
                || items.iter().map(String::len).sum::<usize>() > super::GRID_MAX_TOTAL_INPUT_BYTES
            {
                return Err("pivot item filter exceeds the grid budget or contains an empty label. Use (blank) for blank cells".into());
            }
        }
        let source = Range::parse(&self.range)?;
        if source.start.row() == source.end.row() {
            return Err("pivot source needs a header and at least one data row".into());
        }
        Ok(source)
    }

    pub(super) fn footprint(&self) -> Result<Range, String> {
        let output = Range::parse(&self.output_range)?;
        let minimum_rows =
            1 + u32::from(self.columns.is_some()) + u32::from(self.grand_totals.columns());
        let minimum_cols = if self.columns.is_some() {
            1 + usize::from(self.grand_totals.rows())
        } else {
            2
        };
        if output.start != self.at
            || output.canonical() != self.output_range
            || output.end.row() - output.start.row() + 1 < minimum_rows
            || output.cols() < minimum_cols
            || (self.columns.is_none() && output.cols() != 2)
        {
            return Err("invalid stored pivot footprint".into());
        }
        Ok(output)
    }

    fn checksum<'a>(
        &self,
        sheet: &str,
        inputs: impl Iterator<Item = (Address, &'a str)>,
    ) -> String {
        let mut hash = Sha256::new();
        hash.update(b"liris/pivot/snapshot/1");
        hash.update((sheet.len() as u64).to_le_bytes());
        hash.update(sheet);
        let settings = self.view().to_string();
        hash.update((settings.len() as u64).to_le_bytes());
        hash.update(settings);
        for (address, input) in inputs {
            hash.update(address.0.to_le_bytes());
            hash.update((input.len() as u64).to_le_bytes());
            hash.update(input);
        }
        format!("{:x}", hash.finalize())
    }

    fn check_snapshot(&self, sheet: &Sheet, output: Range) -> Result<(), String> {
        let fixed = |row, col, value: &str| {
            output
                .start
                .shifted(row, col)
                .and_then(|address| sheet.cells.get(&address))
                .is_some_and(|cell| cell == value)
        };
        let rows_label = u32::from(self.columns.is_some());
        let totals_row = output.end.row() - output.start.row();
        let totals_column = output.end.col() - output.start.col();
        if !fixed(rows_label, 0, "Row Labels")
            || (self.grand_totals.columns() && !fixed(totals_row, 0, "Grand Total"))
            || (self.columns.is_some() && totals_column > 0 && !fixed(0, 1, "Column Labels"))
            || (self.columns.is_some()
                && self.grand_totals.rows()
                && !fixed(1, totals_column, "Grand Total"))
        {
            return Err(format!(
                "pivot {:?} snapshot has invalid report labels",
                self.id
            ));
        }
        let cells = sheet
            .cells
            .range(output.start..=output.end)
            .filter(|(address, _)| output.contains(**address))
            .map(|(&address, input)| (address, input.as_str()));
        if cells.clone().any(|(_, input)| {
            input.starts_with('=')
                && !matches!(
                    input,
                    "=#DIV/0!"
                        | "=#VALUE!"
                        | "=#REF!"
                        | "=#NAME?"
                        | "=#NUM!"
                        | "=#N/A"
                        | "=#SPILL!"
                        | "=#CALC!"
                        | "=#CIRC!"
                )
        }) {
            return Err(format!(
                "pivot {:?} snapshot contains a live formula",
                self.id
            ));
        }
        if self.checksum(&sheet.id, cells) != self.snapshot_digest {
            return Err(format!(
                "pivot {:?} snapshot cells do not match saved ownership",
                self.id
            ));
        }
        Ok(())
    }
}

pub(super) fn validate(sheets: &[Sheet]) -> Result<(), String> {
    if sheets.iter().map(|s| s.pivots.len()).sum::<usize>() > GRID_MAX_PIVOTS {
        return Err("document exceeds the pivot report limit".into());
    }
    for sheet in sheets {
        let tables = sheet
            .tables
            .iter()
            .map(|table| Range::parse(&table.range))
            .collect::<Result<Vec<_>, _>>()?;
        let mut prior = Vec::new();
        for pivot in &sheet.pivots {
            let source = pivot.source()?;
            let output = pivot.footprint()?;
            if source.canonical() != pivot.range || overlaps(source, output) {
                return Err("invalid stored pivot source or overlap with its output".into());
            }
            if prior
                .iter()
                .any(|&(id, bounds)| id == pivot.id || overlaps(output, bounds))
            {
                return Err("duplicate pivot ID or overlapping pivot reports".into());
            }
            if tables.iter().any(|&table| overlaps(output, table)) {
                return Err("pivot output overlaps a named table".into());
            }
            pivot.check_snapshot(sheet, output)?;
            prior.push((pivot.id.as_str(), output));
        }
    }
    Ok(())
}

impl Sheet {
    pub(super) fn require_unreserved_pivot_range(&self, range: Range) -> Result<(), String> {
        for pivot in &self.pivots {
            if overlaps(pivot.footprint()?, range) {
                return Err(format!(
                    "range overlaps pivot {:?} output; refresh or remove the pivot instead",
                    pivot.id
                ));
            }
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn edit_pivot(
        &mut self,
        edit: PivotEdit,
        add: bool,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        let prior = docs.sheets[index]
            .pivots
            .iter()
            .position(|pivot| pivot.id == edit.id);
        let mut pivot = if add {
            if prior.is_some() {
                return Err("duplicate pivot ID".into());
            }
            if docs
                .sheets
                .iter()
                .map(|sheet| sheet.pivots.len())
                .sum::<usize>()
                >= GRID_MAX_PIVOTS
            {
                return Err("document exceeds the pivot report limit".into());
            }
            Pivot {
                id: edit.id,
                range: String::new(),
                at: edit.at.ok_or("add_pivot requires an output anchor")?,
                rows: String::new(),
                columns: None,
                values: String::new(),
                function: Function::default(),
                row_sort: Sort::default(),
                column_sort: Sort::default(),
                row_items: Vec::new(),
                column_items: Vec::new(),
                grand_totals: Totals::default(),
                output_range: String::new(),
                snapshot_digest: String::new(),
            }
        } else {
            if edit.range.is_none()
                && edit.at.is_none()
                && edit.rows.is_none()
                && edit.columns.is_none()
                && edit.values.is_none()
                && edit.function.is_none()
                && edit.row_sort.is_none()
                && edit.column_sort.is_none()
                && edit.row_items.is_none()
                && edit.column_items.is_none()
                && edit.grand_totals.is_none()
            {
                return Err("set_pivot requires at least one option".into());
            }
            docs.sheets[index].pivots[prior.ok_or("unknown pivot ID")?].clone()
        };
        if let Some(range) = edit.range {
            pivot.range = Range::parse(&range)?.canonical();
        }
        if let Some(at) = edit.at {
            pivot.at = at;
        }
        if let Some(rows) = edit.rows {
            if pivot.rows.to_lowercase() != rows.to_lowercase() {
                pivot.row_sort = Sort::default();
                pivot.row_items.clear();
            }
            pivot.rows = rows;
        }
        if let Some(columns) = edit.columns {
            let columns = (!columns.is_empty()).then_some(columns);
            if pivot.columns.as_ref().map(|value| value.to_lowercase())
                != columns.as_ref().map(|value| value.to_lowercase())
            {
                pivot.column_sort = Sort::default();
                pivot.column_items.clear();
            }
            pivot.columns = columns;
        }
        if let Some(values) = edit.values {
            pivot.values = values;
        }
        if let Some(function) = edit.function {
            pivot.function = function;
        }
        if let Some(sort) = edit.row_sort {
            pivot.row_sort = sort;
        }
        if let Some(sort) = edit.column_sort {
            pivot.column_sort = sort;
        }
        if let Some(items) = edit.row_items {
            pivot.row_items = items;
        }
        if let Some(items) = edit.column_items {
            pivot.column_items = items;
        }
        if let Some(totals) = edit.grand_totals {
            pivot.grand_totals = totals;
        }
        self.materialize_pivot(index, prior, pivot, recalculations)
    }

    pub(crate) fn refresh_pivot(
        &mut self,
        sheet: &str,
        id: &str,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let (prior, pivot) = docs.sheets[index]
            .pivots
            .iter()
            .enumerate()
            .find(|(_, pivot)| pivot.id == id)
            .ok_or("unknown pivot ID")?;
        let pivot = pivot.clone();
        self.materialize_pivot(index, Some(prior), pivot, recalculations)
    }

    fn materialize_pivot(
        &mut self,
        index: usize,
        prior: Option<usize>,
        mut pivot: Pivot,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let source = pivot.source()?;
        let docs = self.docs_mut()?;
        docs.calculate_grid_intermediate(recalculations, "pivot refresh")?;
        let calculated = &docs.calculated_grid()?[index];
        let sheet = &docs.sheets[index];
        let report::Rendered {
            footprint, inputs, ..
        } = report::render(&mut pivot, source, calculated, None)?;
        if overlaps(footprint, source) {
            return Err("pivot output overlaps its source".into());
        }
        for table in &sheet.tables {
            if overlaps(footprint, Range::parse(&table.range)?) {
                return Err("pivot output overlaps a named table".into());
            }
        }
        for (i, other) in sheet.pivots.iter().enumerate() {
            if Some(i) != prior && overlaps(footprint, other.footprint()?) {
                return Err("pivot output overlaps another pivot report".into());
            }
        }
        let old = if let Some(prior) = prior {
            let record = &sheet.pivots[prior];
            let old = record.footprint()?;
            record.check_snapshot(sheet, old)?;
            Some(old)
        } else {
            None
        };
        for address in footprint.cells() {
            if !old.is_some_and(|old| old.contains(address))
                && (calculated.contains_key(&address) || sheet.cells.contains_key(&address))
            {
                return Err(format!("pivot output would overwrite cell {address}"));
            }
        }
        pivot.output_range = footprint.canonical();
        pivot.snapshot_digest = pivot.checksum(
            &sheet.id,
            inputs.iter().map(|(&addr, value)| (addr, value.as_str())),
        );
        let sheet = &mut docs.sheets[index];
        if let Some(old) = old {
            sheet.cells.retain(|&address, _| !old.contains(address));
        }
        sheet.cells.extend(inputs);
        if let Some(prior) = prior {
            sheet.pivots[prior] = pivot;
        } else {
            sheet.pivots.push(pivot);
        }
        docs.grid_dirty = true;
        Ok(())
    }

    pub(crate) fn remove_pivot(&mut self, sheet: &str, id: &str) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let sheet = &mut docs.sheets[index];
        let index = sheet
            .pivots
            .iter()
            .position(|pivot| pivot.id == id)
            .ok_or("unknown pivot ID")?;
        let pivot = &sheet.pivots[index];
        let output = pivot.footprint()?;
        pivot.check_snapshot(sheet, output)?;
        sheet.cells.retain(|&address, _| !output.contains(address));
        sheet.pivots.remove(index);
        docs.grid_dirty = true;
        Ok(())
    }

    /// Reads a saved pivot definition and materialized output, without refreshing its source.
    pub fn sheet_pivot(&self, sheet: &str, id: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(sheet)?;
        let pivot = docs.sheets[index]
            .pivots
            .iter()
            .find(|pivot| pivot.id == id)
            .ok_or("unknown pivot ID")?;
        let mut output = self.sheet_range(sheet, &pivot.output_range)?;
        Ok(json!({"sheet":sheet,"pivot":pivot.view(),"rows":output["rows"].take()}))
    }
}

struct Details<'a> {
    source: Range,
    cells: &'a super::CalculatedCells,
    records: Vec<u32>,
    sheet_index: usize,
}

impl Details<'_> {
    fn row(&self, row: u32) -> impl Iterator<Item = Option<&super::Cell>> {
        (self.source.start.col()..=self.source.end.col())
            .map(move |column| self.cells.get(&Address::new(row, column)))
    }
}

impl Document {
    fn pivot_details(
        &self,
        sheet: &str,
        id: &str,
        address: Address,
    ) -> Result<Details<'_>, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let sheet_index = docs.sheet_index(sheet)?;
        let sheet = &docs.sheets[sheet_index];
        let saved = sheet
            .pivots
            .iter()
            .find(|pivot| pivot.id == id)
            .ok_or("unknown pivot ID")?;
        let footprint = saved.footprint()?;
        if !footprint.contains(address) {
            return Err("choose a value cell in the pivot report".into());
        }
        let cells = &docs.calculated_grid()?[sheet_index];
        let source = saved.source()?;
        let mut pivot = saved.clone();
        let stale = "The pivot report is out of date. Refresh it before showing details.";
        let report::Rendered {
            footprint,
            inputs,
            records,
        } = report::render(&mut pivot, source, cells, Some(address)).map_err(|_| stale)?;
        if footprint.canonical() != saved.output_range
            || pivot.checksum(
                &sheet.id,
                inputs
                    .iter()
                    .map(|(&address, value)| (address, value.as_str())),
            ) != saved.snapshot_digest
        {
            return Err(stale.into());
        }
        if records.is_empty() {
            return Err("choose a pivot value or grand total with source records".into());
        }
        Ok(Details {
            source,
            cells,
            records,
            sheet_index,
        })
    }

    /// Returns the calculated source records behind a materialized pivot value.
    pub fn sheet_pivot_details(
        &self,
        sheet: &str,
        id: &str,
        address: &str,
    ) -> Result<Value, String> {
        let address = Address::parse(address)?;
        let details = self.pivot_details(sheet, id, address)?;
        let values = |row| {
            details
                .row(row)
                .map(|cell| {
                    cell.map(|cell| {
                        if let Some(error) = cell.error {
                            json!({"error":error})
                        } else {
                            json!({"value":cell.value})
                        }
                    })
                })
                .collect::<Vec<_>>()
        };
        let rows = details
            .records
            .iter()
            .map(|&row| json!({"row":row + 1,"cells":values(row)}))
            .collect::<Vec<_>>();
        Ok(json!({
            "sheet":sheet,"pivot":id,"cell":address,"source":details.source.canonical(),
            "headers":values(details.source.start.row()),"records":rows
        }))
    }

    pub(crate) fn show_pivot_details(
        &mut self,
        sheet: &str,
        id: &str,
        address: &str,
        into: String,
        name: Option<String>,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        self.docs_mut()?
            .calculate_grid_intermediate(recalculations, "show pivot details")?;
        let details = self.pivot_details(sheet, id, Address::parse(address)?)?;
        let sheet_index = details.sheet_index;
        let inputs = std::iter::once(details.source.start.row())
            .chain(details.records.iter().copied())
            .enumerate()
            .flat_map(|(row, source_row)| {
                details
                    .row(source_row)
                    .enumerate()
                    .filter_map(move |(column, cell)| {
                        let input = report::static_input(cell?)?;
                        Some((Address::new(row as u32, column as u32), input))
                    })
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        for input in inputs.values() {
            super::validate_input(input)?;
        }
        self.add_sheet(into, name)?;
        let docs = self.docs_mut()?;
        docs.sheets.last_mut().expect("sheet added").cells = inputs;
        docs.sheets[sheet_index..].rotate_right(1);
        Ok(())
    }
}
