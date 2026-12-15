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
        let source = Range::parse(&self.range)?;
        if source.start.row() == source.end.row() {
            return Err("pivot source needs a header and at least one data row".into());
        }
        Ok(source)
    }

    pub(super) fn footprint(&self) -> Result<Range, String> {
        let output = Range::parse(&self.output_range)?;
        let minimum_rows = if self.columns.is_some() { 3 } else { 2 };
        if output.start != self.at
            || output.canonical() != self.output_range
            || output.end.row() - output.start.row() + 1 < minimum_rows
            || if self.columns.is_some() {
                output.cols() < 2
            } else {
                output.cols() != 2
            }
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
            || !fixed(totals_row, 0, "Grand Total")
            || (self.columns.is_some()
                && (!fixed(0, 1, "Column Labels") || !fixed(1, totals_column, "Grand Total")))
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
            pivot.rows = rows;
        }
        if let Some(columns) = edit.columns {
            pivot.columns = (!columns.is_empty()).then_some(columns);
        }
        if let Some(values) = edit.values {
            pivot.values = values;
        }
        if let Some(function) = edit.function {
            pivot.function = function;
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
        let (footprint, inputs) = report::render(&mut pivot, source, calculated)?;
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
