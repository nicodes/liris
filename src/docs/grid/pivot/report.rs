use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
};

use super::{Function, Pivot, Sort};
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

pub(super) fn static_input(cell: &Cell) -> Option<String> {
    if let Some(error) = cell.error {
        return Some(format!("={}", error_text(error)));
    }
    match &cell.value {
        Scalar::Empty => None,
        Scalar::Text(value) if value.is_empty() => None,
        Scalar::Text(value) => Some(literal(value)),
        Scalar::Number(value) => Some(number(*value)),
        Scalar::Bool(value) => Some(if *value { "TRUE" } else { "FALSE" }.to_owned()),
    }
}

fn filter_label(cell: Option<&Cell>) -> String {
    if let Some(error) = cell.and_then(|cell| cell.error) {
        return error_text(error).to_lowercase();
    }
    match cell.map(|cell| &cell.value) {
        Some(Scalar::Text(text)) if !text.is_empty() => text.to_lowercase(),
        Some(Scalar::Number(value)) => number(*value),
        Some(Scalar::Bool(value)) => value.to_string(),
        _ => "(blank)".to_owned(),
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

    fn value(&self, function: Function) -> Result<f64, Error> {
        let value = match function {
            Function::Count => self.count as f64,
            Function::CountNumbers => self.numeric_count as f64,
            Function::DistinctCount => self.unique.len() as f64,
            _ if self.error.is_some() => return Err(self.error.expect("checked error")),
            Function::Average if self.numeric_count == 0 => return Err(Error::Division),
            Function::Average => self.number / self.numeric_count as f64,
            _ => self.number,
        };
        value.is_finite().then_some(value).ok_or(Error::Number)
    }

    fn input(&self, function: Function) -> String {
        match self.value(function) {
            Ok(value) => number(value),
            Err(error) => format!("={}", error_text(error)),
        }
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

type Groups = BTreeMap<Key, (usize, String)>;

fn sorted<'a>(
    groups: &'a Groups,
    aggregates: &BTreeMap<usize, Aggregate>,
    function: Function,
    sort: Sort,
) -> Vec<&'a (usize, String)> {
    let mut ordered = groups.iter().collect::<Vec<_>>();
    ordered.sort_by(|(a_key, (a, _)), (b_key, (b, _))| {
        let descending = matches!(sort, Sort::LabelDesc | Sort::TotalDesc);
        let labels = || {
            if descending {
                b_key.cmp(a_key)
            } else {
                a_key.cmp(b_key)
            }
        };
        match sort {
            Sort::Source => a.cmp(b),
            Sort::LabelAsc | Sort::LabelDesc => labels(),
            Sort::TotalAsc | Sort::TotalDesc => {
                match (aggregates[a].value(function), aggregates[b].value(function)) {
                    (Ok(a), Ok(b)) => {
                        if a == b {
                            labels()
                        } else if descending {
                            b.total_cmp(&a)
                        } else {
                            a.total_cmp(&b)
                        }
                    }
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => labels(),
                }
            }
        }
    });
    ordered.into_iter().map(|(_, group)| group).collect()
}

pub(super) struct Rendered {
    pub(super) footprint: Range,
    pub(super) inputs: BTreeMap<Address, String>,
    pub(super) records: Vec<u32>,
}

pub(super) fn render(
    pivot: &mut Pivot,
    source: Range,
    cells: &CalculatedCells,
    detail: Option<Address>,
) -> Result<Rendered, String> {
    let rows = field(cells, source, &mut pivot.rows)?;
    let columns = pivot
        .columns
        .as_mut()
        .map(|name| field(cells, source, name))
        .transpose()?;
    let values = field(cells, source, &mut pivot.values)?;
    let row_filter = pivot
        .row_items
        .iter()
        .map(|item| item.to_lowercase())
        .collect::<HashSet<_>>();
    let column_filter = pivot
        .column_items
        .iter()
        .map(|item| item.to_lowercase())
        .collect::<HashSet<_>>();
    let mut row_ids = BTreeMap::new();
    let mut column_ids = BTreeMap::new();
    let mut groups: BTreeMap<_, Aggregate> = BTreeMap::new();
    let mut row_totals: BTreeMap<_, Aggregate> = BTreeMap::new();
    let mut column_totals: BTreeMap<_, Aggregate> = BTreeMap::new();
    let mut total = Aggregate::default();
    let mut members = Vec::new();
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
        let column_cell = columns.and_then(cell);
        if (!row_filter.is_empty() && !row_filter.contains(&filter_label(row_cell)))
            || (!column_filter.is_empty() && !column_filter.contains(&filter_label(column_cell)))
        {
            continue;
        }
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
        let mut column_id = None;
        if columns.is_some() {
            let column_key = key(column_cell);
            let next = column_ids.len();
            let (id, _) = *column_ids
                .entry(column_key.clone())
                .or_insert_with(|| (next, grouping_input(&column_key, column_cell)));
            column_totals
                .entry(id)
                .or_default()
                .push(pivot.function, value);
            groups
                .entry((row_id, id))
                .or_default()
                .push(pivot.function, value);
            column_id = Some(id);
        }
        if detail.is_some() {
            members.push((row, row_id, column_id));
        }
    }

    let header_rows = if columns.is_some() { 2 } else { 1 };
    let totals_row = header_rows + row_ids.len() as u32;
    let totals_column = column_ids.len() as u32 + 1;
    let show_row_totals = columns.is_none() || pivot.grand_totals.rows();
    let show_column_totals = pivot.grand_totals.columns();
    let last_row = totals_row - u32::from(!show_column_totals);
    let last_column = totals_column - u32::from(!show_row_totals);
    let end = pivot
        .at
        .shifted(last_row, last_column)
        .ok_or("pivot output exceeds the grid bounds")?;
    let footprint = Range::new(pivot.at, end);
    footprint
        .check_size()
        .map_err(|_| "pivot output exceeds the grid range limit")?;

    let rows = sorted(&row_ids, &row_totals, pivot.function, pivot.row_sort);
    let columns_sorted = sorted(
        &column_ids,
        &column_totals,
        pivot.function,
        pivot.column_sort,
    );
    let mut output = Output::default();
    let at = pivot.at;
    let title = format!("{} of {}", function_title(pivot.function), pivot.values);
    if columns.is_some() {
        output.put(at, 0, 0, title)?;
        if last_column > 0 {
            output.put(at, 0, 1, "Column Labels".to_owned())?;
        }
        if show_row_totals {
            output.put(at, 1, totals_column, "Grand Total".to_owned())?;
        }
        for (i, (_, name)) in columns_sorted.iter().enumerate() {
            output.put(at, 1, i as u32 + 1, name.clone())?;
        }
    } else {
        output.put(at, 0, 1, title)?;
    }
    output.put(at, header_rows - 1, 0, "Row Labels".to_owned())?;
    for (i, (row_id, label)) in rows.iter().enumerate() {
        let row = i as u32 + header_rows;
        output.put(at, row, 0, label.clone())?;
        for (j, (column_id, _)) in columns_sorted.iter().enumerate() {
            if let Some(aggregate) = groups.get(&(*row_id, *column_id)) {
                output.put(at, row, j as u32 + 1, aggregate.input(pivot.function))?;
            }
        }
        if show_row_totals {
            output.put(
                at,
                row,
                totals_column,
                row_totals[row_id].input(pivot.function),
            )?;
        }
    }
    if show_column_totals {
        output.put(at, totals_row, 0, "Grand Total".to_owned())?;
        for (i, (column_id, _)) in columns_sorted.iter().enumerate() {
            output.put(
                at,
                totals_row,
                i as u32 + 1,
                column_totals[column_id].input(pivot.function),
            )?;
        }
        if show_row_totals
            && (!rows.is_empty() || (row_filter.is_empty() && column_filter.is_empty()))
        {
            output.put(at, totals_row, totals_column, total.input(pivot.function))?;
        }
    }

    let mut records = Vec::new();
    if let Some(cell) =
        detail.filter(|cell| footprint.contains(*cell) && output.inputs.contains_key(cell))
    {
        let row = cell.row() - at.row();
        let col = cell.col() - at.col();
        if row >= header_rows && col > 0 {
            let group = rows.get((row - header_rows) as usize).map(|entry| entry.0);
            let column_group = columns_sorted.get((col - 1) as usize).map(|entry| entry.0);
            records.extend(
                members
                    .into_iter()
                    .filter_map(|(record, row_id, column_id)| {
                        (group.is_none_or(|id| id == row_id)
                            && column_group.is_none_or(|id| Some(id) == column_id))
                        .then_some(record)
                    }),
            );
        }
    }
    Ok(Rendered {
        footprint,
        inputs: output.inputs,
        records,
    })
}
