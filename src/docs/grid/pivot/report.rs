use std::collections::{BTreeMap, HashSet};

use super::{Function, Pivot};
use crate::docs::grid::{
    Address, CalculatedCells, Cell, Error, GRID_MAX_INPUT_BYTES, GRID_MAX_TOTAL_INPUT_BYTES, Range,
    Scalar, evaluate,
};

fn error_text(error: Error) -> &'static str {
    match error {
        Error::Division => "#DIV/0!",
        Error::Value => "#VALUE!",
        Error::Reference => "#REF!",
        Error::Name => "#NAME?",
        Error::Number => "#NUM!",
        Error::Spill => "#SPILL!",
        Error::Calc => "#CALC!",
        Error::Circular => "#CIRC!",
    }
}

fn literal(value: &str) -> String {
    if value.starts_with(['=', '\'']) || evaluate::inferred_scalar(value).is_some() {
        format!("'{value}")
    } else {
        value.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Key {
    Number(u64),
    Text(String),
    Bool(bool),
    Error(&'static str),
    Blank,
}

fn key(cell: Option<&Cell>) -> Key {
    if let Some(error) = cell.and_then(|c| c.error) {
        return Key::Error(error_text(error));
    }
    match cell.map(|c| &c.value) {
        Some(Scalar::Number(n)) => {
            let n = if *n == 0.0 { 0.0 } else { *n };
            let bits = n.to_bits();
            Key::Number(if n.is_sign_negative() {
                !bits
            } else {
                bits ^ (1 << 63)
            })
        }
        Some(Scalar::Text(v)) if !v.is_empty() => Key::Text(v.to_lowercase()),
        Some(Scalar::Bool(v)) => Key::Bool(*v),
        _ => Key::Blank,
    }
}

fn grouping_input(key: &Key, cell: Option<&Cell>) -> String {
    match key {
        Key::Blank => "(blank)".to_owned(),
        Key::Error(error) => format!("={error}"),
        Key::Bool(value) => if *value { "TRUE" } else { "FALSE" }.to_owned(),
        _ => match cell.map(|c| &c.value) {
            Some(Scalar::Text(value)) => literal(value),
            Some(Scalar::Number(value)) => number(*value),
            _ => String::new(),
        },
    }
}

fn number(value: f64) -> String {
    if !value.is_finite() {
        "=#NUM!".to_owned()
    } else if value == 0.0 {
        "0".to_owned()
    } else if value.abs() < 1e-15 || value.abs() >= 1e16 {
        format!("{value:e}")
    } else {
        value.to_string()
    }
}

#[derive(Default)]
struct Aggregate {
    number: f64,
    numeric_count: usize,
    count: usize,
    error: Option<Error>,
    unique: HashSet<Key>,
}

impl Aggregate {
    fn push(&mut self, function: Function, cell: Option<&Cell>) {
        let Some(cell) = cell else { return };
        if let Some(error) = cell.error {
            self.error.get_or_insert(error);
            self.count += 1;
            if matches!(function, Function::DistinctCount) {
                self.unique.insert(key(Some(cell)));
            }
            return;
        }
        if matches!(&cell.value, Scalar::Empty)
            || matches!(&cell.value,Scalar::Text(text) if text.is_empty())
        {
            return;
        }
        self.count += 1;
        if matches!(function, Function::DistinctCount) {
            self.unique.insert(key(Some(cell)));
        }
        if let Scalar::Number(value) = cell.value {
            self.number = if self.numeric_count == 0 {
                value
            } else {
                match function {
                    Function::Sum | Function::Average => self.number + value,
                    Function::Min => self.number.min(value),
                    Function::Max => self.number.max(value),
                    Function::Product => self.number * value,
                    Function::Count | Function::CountNumbers | Function::DistinctCount => 0.0,
                }
            };
            self.numeric_count += 1;
        }
    }

    fn input(&self, function: Function) -> String {
        number(match function {
            Function::Count => self.count as f64,
            Function::CountNumbers => self.numeric_count as f64,
            Function::DistinctCount => self.unique.len() as f64,
            _ if self.error.is_some() => {
                return format!("={}", error_text(self.error.expect("checked error")));
            }
            Function::Average if self.numeric_count == 0 => return "=#DIV/0!".to_owned(),
            Function::Average => self.number / self.numeric_count as f64,
            _ => self.number,
        })
    }
}

fn function_title(function: Function) -> &'static str {
    match function {
        Function::Sum => "Sum",
        Function::Count | Function::CountNumbers => "Count",
        Function::Average => "Average",
        Function::Min => "Min",
        Function::Max => "Max",
        Function::Product => "Product",
        Function::DistinctCount => "Distinct Count",
    }
}

fn field(cells: &CalculatedCells, source: Range, name: &mut String) -> Result<u32, String> {
    let folded = name.to_lowercase();
    let mut matches = (source.start.col()..=source.end.col()).filter_map(|column| {
        let cell = cells.get(&Address::new(source.start.row(), column))?;
        match &cell.value {
            Scalar::Text(text) if text.to_lowercase() == folded => Some((column, text)),
            _ => None,
        }
    });
    let (column, title) = matches
        .next()
        .ok_or_else(|| format!("missing text header for pivot field {name:?}"))?;
    if matches.next().is_some() {
        return Err(format!("multiple text headers match pivot field {name:?}"));
    }
    *name = title.to_string();
    Ok(column)
}

#[derive(Default)]
struct Output {
    inputs: BTreeMap<Address, String>,
    bytes: usize,
}

impl Output {
    fn put(&mut self, origin: Address, row: u32, col: u32, value: String) -> Result<(), String> {
        self.bytes += value.len();
        if value.len() > GRID_MAX_INPUT_BYTES || self.bytes > GRID_MAX_TOTAL_INPUT_BYTES {
            return Err("pivot output exceeds the grid text budget".into());
        }
        let address = origin
            .shifted(row, col)
            .ok_or("pivot output exceeds the grid bounds")?;
        self.inputs.insert(address, value);
        Ok(())
    }
}

pub(super) fn render(
    pivot: &mut Pivot,
    source: Range,
    cells: &CalculatedCells,
) -> Result<(Range, BTreeMap<Address, String>), String> {
    let rows = field(cells, source, &mut pivot.rows)?;
    let columns = pivot
        .columns
        .as_mut()
        .map(|name| field(cells, source, name))
        .transpose()?;
    let values = field(cells, source, &mut pivot.values)?;
    let mut row_ids = BTreeMap::new();
    let mut column_ids = BTreeMap::new();
    let mut groups: BTreeMap<_, Aggregate> = BTreeMap::new();
    let mut row_totals: BTreeMap<_, Aggregate> = BTreeMap::new();
    let mut column_totals: BTreeMap<_, Aggregate> = BTreeMap::new();
    let mut total = Aggregate::default();
    for row in source.start.row() + 1..=source.end.row() {
        let address = |col| Address::new(row, col);
        let cell = |col| cells.get(&address(col));
        if !cells
            .range(address(source.start.col())..=address(source.end.col()))
            .any(|(_, cell)| key(Some(cell)) != Key::Blank)
        {
            continue;
        }
        let row_cell = cell(rows);
        let row_key = key(row_cell);
        let next = row_ids.len();
        let (row_id, _) = *row_ids
            .entry(row_key.clone())
            .or_insert_with(|| (next, grouping_input(&row_key, row_cell)));
        let value = cell(values);
        row_totals
            .entry(row_id)
            .or_default()
            .push(pivot.function, value);
        total.push(pivot.function, value);
        if let Some(column) = columns {
            let column_cell = cell(column);
            let column_key = key(column_cell);
            let next = column_ids.len();
            let (column_id, _) = *column_ids
                .entry(column_key.clone())
                .or_insert_with(|| (next, grouping_input(&column_key, column_cell)));
            column_totals
                .entry(column_id)
                .or_default()
                .push(pivot.function, value);
            groups
                .entry((row_id, column_id))
                .or_default()
                .push(pivot.function, value);
        }
    }

    let header_rows = if columns.is_some() { 2 } else { 1 };
    let last_row = header_rows + row_ids.len() as u32;
    let last_column = column_ids.len() as u32 + 1;
    let end = pivot
        .at
        .shifted(last_row, last_column)
        .ok_or("pivot output exceeds the grid bounds")?;
    let footprint = Range::new(pivot.at, end);
    footprint
        .check_size()
        .map_err(|_| "pivot output exceeds the grid range limit")?;
    let mut output = Output::default();
    let at = pivot.at;
    let title = format!("{} of {}", function_title(pivot.function), pivot.values);
    if columns.is_some() {
        output.put(at, 0, 0, title)?;
        output.put(at, 0, 1, "Column Labels".to_owned())?;
        output.put(at, 1, last_column, "Grand Total".to_owned())?;
        for (i, (_, name)) in column_ids.values().enumerate() {
            output.put(at, 1, i as u32 + 1, name.clone())?;
        }
    } else {
        output.put(at, 0, 1, title)?;
    }
    output.put(at, header_rows - 1, 0, "Row Labels".to_owned())?;
    for (i, (row_id, label)) in row_ids.values().enumerate() {
        let row = i as u32 + header_rows;
        output.put(at, row, 0, label.clone())?;
        for (j, (column_id, _)) in column_ids.values().enumerate() {
            if let Some(aggregate) = groups.get(&(*row_id, *column_id)) {
                output.put(at, row, j as u32 + 1, aggregate.input(pivot.function))?;
            }
        }
        output.put(
            at,
            row,
            last_column,
            row_totals[row_id].input(pivot.function),
        )?;
    }
    output.put(at, last_row, 0, "Grand Total".to_owned())?;
    for (i, (column_id, _)) in column_ids.values().enumerate() {
        output.put(
            at,
            last_row,
            i as u32 + 1,
            column_totals[column_id].input(pivot.function),
        )?;
    }
    output.put(at, last_row, last_column, total.input(pivot.function))?;
    Ok((footprint, output.inputs))
}
