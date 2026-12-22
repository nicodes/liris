use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    sync::Arc,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Value, json};

use super::{Docs, Document};
use crate::valid_layer_id;

mod chart;
mod table;
pub(crate) use chart::ChartEdit;
pub use chart::{
    GRID_MAX_CHART_CATEGORIES, GRID_MAX_CHART_LABEL_CHARS, GRID_MAX_CHART_SERIES,
    GRID_MAX_CHART_TITLE_BYTES, GRID_MAX_CHARTS,
};
pub(crate) use table::TableEdit;
pub use table::{
    GRID_MAX_TABLE_HEADER_BYTES, GRID_MAX_TABLE_NAME_BYTES, GRID_MAX_TABLES, GRID_TABLE_STYLES,
};
mod delimited;
mod distinct;
mod group_subtotals;
mod outline;
mod row_edit;
pub(crate) use group_subtotals::GroupSubtotals;
mod sort;
pub(crate) use distinct::DistinctRows;
mod split;
use delimited::CsvSeparator;
pub(crate) use delimited::SheetImport;
pub use delimited::{DELIMITED_IMPORT_MAX_BYTES, Delimiter};
pub(crate) use sort::SortRange;
pub(crate) use split::SplitColumn;
mod evaluate;
mod fill;
mod filter;
pub(crate) use fill::FillDown;
mod format;
mod formula;
mod freeze;
mod sparklines;
mod views;
pub(crate) use filter::SetRangeFilter;
use format::CellStyle;
pub(crate) use format::FormatRange;
pub use format::{GRID_MAX_DECIMALS, GRID_MAX_STYLED_CELLS};
pub(crate) use freeze::SetFreezePanes;
pub(crate) use sparklines::SparklineEdit;
pub(crate) use views::SheetViewEdit;
mod pivot;
pub use pivot::GRID_MAX_PIVOTS;
pub(crate) use pivot::PivotEdit;
mod merge;
pub use merge::{MergeFormat, MergeRecipientQuery};
mod highlight;
mod macros;
mod ods;
pub(crate) use highlight::AddHighlightRule;
mod validation;
pub(crate) use validation::SetListValidation;
mod xlsx;
pub(crate) use macros::WorkbookMacros;
pub use macros::XLSM_VBA_MAX_BYTES;
pub use ods::MIME as ODS_MEDIA_TYPE;
pub use xlsx::XLSX_IMPORT_MAX_BYTES;

pub const GRID_MAX_COLUMNS: u32 = 256;
pub const GRID_MAX_ROWS: u32 = 65_536;
pub const GRID_MAX_CELLS: usize = 16_384;
pub const GRID_MAX_INPUT_BYTES: usize = 4096;
pub const GRID_MAX_SHEETS: usize = 16;
const MAX_SHEET_NAME_BYTES: usize = 256;
pub const GRID_MAX_TOTAL_INPUT_BYTES: usize = 1024 * 1024;
const MAX_CALCULATED_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Address(u32);

impl Address {
    fn new(row: u32, col: u32) -> Self {
        Self(row * GRID_MAX_COLUMNS + col)
    }

    fn row(self) -> u32 {
        self.0 / GRID_MAX_COLUMNS
    }

    fn col(self) -> u32 {
        self.0 % GRID_MAX_COLUMNS
    }

    fn parse(value: &str) -> Result<Self, String> {
        let error = || format!("invalid grid address {value:?}; expected A1 through IV65536");
        let value = value.strip_prefix('$').unwrap_or(value);
        let letters = value.bytes().take_while(u8::is_ascii_alphabetic).count();
        if !(1..=2).contains(&letters) {
            return Err(error());
        }
        let (column, row) = value.split_at(letters);
        let col = column.bytes().fold(0, |n, ch| {
            n * 26 + u32::from(ch.to_ascii_uppercase() - b'A' + 1)
        });
        let row = row.strip_prefix('$').unwrap_or(row);
        if row.is_empty() || row.len() > 5 || !row.bytes().all(|ch| ch.is_ascii_digit()) {
            return Err(error());
        }
        let row = row.parse::<u32>().map_err(|_| error())?;
        if !(1..=GRID_MAX_ROWS).contains(&row) || !(1..=GRID_MAX_COLUMNS).contains(&col) {
            return Err(error());
        }
        Ok(Self::new(row - 1, col - 1))
    }

    fn shifted(self, rows: u32, cols: u32) -> Option<Self> {
        let row = self.row().checked_add(rows)?;
        let col = self.col().checked_add(cols)?;
        (row < GRID_MAX_ROWS && col < GRID_MAX_COLUMNS).then(|| Self::new(row, col))
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let col = self.col() + 1;
        if col > 26 {
            write!(f, "{}", char::from(b'A' + ((col - 1) / 26 - 1) as u8))?;
        }
        write!(
            f,
            "{}{}",
            char::from(b'A' + ((col - 1) % 26) as u8),
            self.row() + 1
        )
    }
}

impl Serialize for Address {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Address {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let address = Self::parse(&text).map_err(de::Error::custom)?;
        if address.to_string() != text {
            return Err(de::Error::custom(
                "stored cell addresses must use canonical A1 form",
            ));
        }
        Ok(address)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    start: Address,
    end: Address,
}

impl Range {
    fn new(a: Address, b: Address) -> Self {
        Self {
            start: Address::new(a.row().min(b.row()), a.col().min(b.col())),
            end: Address::new(a.row().max(b.row()), a.col().max(b.col())),
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        let (start, end) = value.split_once(':').unwrap_or((value, value));
        let range = Self::new(Address::parse(start)?, Address::parse(end)?);
        range.check_size()?;
        Ok(range)
    }

    fn cols(self) -> usize {
        (self.end.col() - self.start.col() + 1) as usize
    }

    fn area(self) -> usize {
        self.cols() * (self.end.row() - self.start.row() + 1) as usize
    }

    fn check_size(self) -> Result<(), String> {
        if self.area() > GRID_MAX_CELLS {
            return Err(format!(
                "grid range exceeds the {GRID_MAX_CELLS} cell limit"
            ));
        }
        Ok(())
    }

    fn cells(self) -> impl Iterator<Item = Address> {
        (self.start.row()..=self.end.row()).flat_map(move |row| {
            (self.start.col()..=self.end.col()).map(move |col| Address::new(row, col))
        })
    }

    fn contains(self, addr: Address) -> bool {
        (self.start.row()..=self.end.row()).contains(&addr.row())
            && (self.start.col()..=self.end.col()).contains(&addr.col())
    }

    fn canonical(self) -> String {
        if self.start == self.end {
            self.start.to_string()
        } else {
            format!("{}:{}", self.start, self.end)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
enum Scalar {
    Number(f64),
    #[serde(serialize_with = "serialize_text")]
    Text(Arc<str>),
    Bool(bool),
    Empty,
}

fn serialize_text<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
enum Error {
    #[serde(rename = "#DIV/0!")]
    Division,
    #[serde(rename = "#VALUE!")]
    Value,
    #[serde(rename = "#REF!")]
    Reference,
    #[serde(rename = "#NAME?")]
    Name,
    #[serde(rename = "#NUM!")]
    Number,
    #[serde(rename = "#N/A")]
    NotAvailable,
    #[serde(rename = "#SPILL!")]
    Spill,
    #[serde(rename = "#CALC!")]
    Calc,
    #[serde(rename = "#CIRC!")]
    Circular,
}

impl Error {
    fn text(self) -> &'static str {
        match self {
            Error::Division => "#DIV/0!",
            Error::Value => "#VALUE!",
            Error::Reference => "#REF!",
            Error::Name => "#NAME?",
            Error::Number => "#NUM!",
            Error::NotAvailable => "#N/A",
            Error::Spill => "#SPILL!",
            Error::Calc => "#CALC!",
            Error::Circular => "#CIRC!",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct Cell {
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<String>,
    value: Scalar,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Error>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spill_from: Option<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spill_range: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sheet {
    id: String,
    name: String,
    cells: BTreeMap<Address, String>,
    #[serde(
        default,
        deserialize_with = "format::deserialize_styles",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    styles: BTreeMap<Address, CellStyle>,
    #[serde(default, skip_serializing_if = "CsvSeparator::is_comma")]
    csv_separator: CsvSeparator,
    #[serde(
        default,
        deserialize_with = "chart::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    charts: Vec<chart::Chart>,
    #[serde(
        default,
        deserialize_with = "table::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    tables: Vec<table::Table>,
    #[serde(
        default,
        deserialize_with = "pivot::deserialize",
        skip_serializing_if = "Vec::is_empty"
    )]
    pivots: Vec<pivot::Pivot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    list_validation: Vec<validation::ListRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    highlight_rules: Vec<highlight::Rule>,
    #[serde(default, skip_serializing_if = "freeze::FreezePanes::is_clear")]
    freeze_panes: freeze::FreezePanes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    freeze_import_warning: Option<freeze::FreezeImportWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    range_filter: Option<filter::RangeFilter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    views: Vec<views::View>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sparklines: BTreeMap<Address, sparklines::Sparkline>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    xlsx_source_merges: bool,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    manually_hidden_rows: std::collections::BTreeSet<u32>,
    #[serde(default, skip_serializing_if = "outline::Outline::is_empty")]
    outline: outline::Outline,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Input {
    Text(String),
    Number(serde_json::Number),
    Bool(bool),
    Empty(()),
}

impl Input {
    fn text(self) -> String {
        match self {
            Self::Text(value) => value,
            Self::Number(value) => value.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Empty(()) => String::new(),
        }
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > MAX_SHEET_NAME_BYTES
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "sheet name must be nonblank and at most {MAX_SHEET_NAME_BYTES} UTF-8 bytes"
        ));
    }
    Ok(())
}

fn validate_input(input: &str) -> Result<(), String> {
    if input.len() > GRID_MAX_INPUT_BYTES {
        return Err(format!(
            "cell input exceeds {GRID_MAX_INPUT_BYTES} UTF-8 bytes"
        ));
    }
    if let Some(formula) = input.strip_prefix('=') {
        formula::parse(formula)?;
    }
    Ok(())
}

fn rewrite_sheet_references(
    sheets: &mut [Sheet],
    old: &str,
    new: Option<&str>,
) -> Result<(), String> {
    let old = old.trim().to_lowercase();
    for sheet in sheets {
        for input in sheet.cells.values_mut() {
            if let Some(rewritten) = formula::rewrite_sheet(input, &old, new)? {
                validate_input(&rewritten)?;
                *input = rewritten;
            }
        }
    }
    Ok(())
}

fn validate_sheets(sheets: &[Sheet]) -> Result<(), String> {
    if sheets.len() > GRID_MAX_SHEETS {
        return Err(format!(
            "document exceeds the {GRID_MAX_SHEETS} sheet limit"
        ));
    }
    views::validate_all(sheets)?;
    sparklines::validate(sheets)?;
    chart::validate(sheets)?;
    table::validate(sheets)?;
    pivot::validate(sheets)?;
    highlight::validate_sheets(sheets)?;
    validation::validate_sources(sheets)?;
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut input_count = 0;
    let mut style_count = 0;
    let mut input_bytes = 0;
    for sheet in sheets {
        if !valid_layer_id(&sheet.id) || !ids.insert(sheet.id.as_str()) {
            return Err(format!("invalid or duplicate sheet ID {:?}", sheet.id));
        }
        validate_name(&sheet.name)?;
        sheet.freeze_panes.validate()?;
        sheet.outline.validate()?;
        sheet.validate_filter()?;
        if !names.insert(sheet.name.trim().to_lowercase()) {
            return Err(format!("duplicate sheet name {:?}", sheet.name));
        }
        validation::validate_rules(&sheet.list_validation)?;
        input_count += sheet.cells.len();
        style_count += sheet.styles.len();
        if style_count > GRID_MAX_STYLED_CELLS {
            return Err(format!(
                "document exceeds the {GRID_MAX_STYLED_CELLS} styled cell limit"
            ));
        }
        for style in sheet.styles.values() {
            style.validate()?;
            if *style == CellStyle::default() {
                return Err("stored grid styles must be nondefault".into());
            }
        }
        for input in sheet.cells.values() {
            if input.is_empty() || input.len() > GRID_MAX_INPUT_BYTES {
                return Err(
                    "stored grid cell inputs must be nonempty and within the input limit".into(),
                );
            }
            input_bytes += input.len();
        }
    }
    if input_count > GRID_MAX_CELLS {
        return Err(format!(
            "document exceeds the {GRID_MAX_CELLS} populated grid cell limit"
        ));
    }
    if input_bytes > GRID_MAX_TOTAL_INPUT_BYTES {
        return Err("document exceeds the 1 MiB grid input limit".into());
    }
    Ok(())
}

type CalculatedCells = BTreeMap<Address, Cell>;

#[derive(Clone, Debug, Default)]
pub(super) struct GridCache(Arc<std::sync::OnceLock<Result<Vec<CalculatedCells>, String>>>);

fn calculate(sheets: &[Sheet]) -> Result<Vec<CalculatedCells>, String> {
    validate_sheets(sheets)?;
    let mut result = evaluate::calculate(sheets, &[])?;
    let watches_filter = sheets.iter().any(|sheet| sheet.range_filter.is_some())
        && sheets
            .iter()
            .flat_map(|sheet| sheet.cells.values())
            .any(|input| {
                input.starts_with('=')
                    && input
                        .as_bytes()
                        .windows(8)
                        .any(|name| name.eq_ignore_ascii_case(b"SUBTOTAL"))
            });
    if watches_filter {
        let mut previous = vec![std::collections::BTreeSet::new(); sheets.len()];
        let mut stable = false;
        for _ in 0..4 {
            let filtered = sheets
                .iter()
                .zip(&result)
                .map(|(sheet, cells)| sheet.filtered_rows(cells))
                .collect::<Result<Vec<_>, _>>()?;
            if previous == filtered {
                stable = true;
                break;
            }
            result = evaluate::calculate(sheets, &filtered)?;
            previous = filtered;
        }
        if !stable {
            return Err("Worksheet filter and subtotal visibility did not settle".into());
        }
    }
    for (sheet, cells) in sheets.iter().zip(&result) {
        sparklines::validate_calculated(sheet, cells)?;
    }
    let text_bytes: usize = result
        .iter()
        .flat_map(|cells| cells.values())
        .map(|cell| match &cell.value {
            Scalar::Text(text) => text.len(),
            _ => 0,
        })
        .sum();
    if text_bytes > MAX_CALCULATED_TEXT_BYTES {
        return Err("document exceeds the 1 MiB calculated grid text limit".into());
    }
    Ok(result)
}

pub(super) fn deserialize_sheets<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Sheet>, D::Error> {
    let sheets = Vec::<Sheet>::deserialize(deserializer)?;
    validate_sheets(&sheets).map_err(de::Error::custom)?;
    for sheet in &sheets {
        for input in sheet.cells.values() {
            validate_input(input).map_err(de::Error::custom)?;
        }
    }
    Ok(sheets)
}

impl Docs {
    pub(crate) fn calculate_grid(&mut self) -> Result<(), String> {
        if self.grid_dirty {
            self.grid_cache = GridCache(Arc::new(std::sync::OnceLock::from(Ok(calculate(
                &self.sheets,
            )?))));
            self.grid_dirty = false;
        }
        Ok(())
    }

    fn calculate_grid_intermediate(
        &mut self,
        count: &mut usize,
        reason: &str,
    ) -> Result<(), String> {
        const LIMIT: usize = 16;
        if self.grid_dirty {
            if *count >= LIMIT {
                return Err(format!(
                    "{reason} exceeds {LIMIT} intermediate grid recalculations per batch"
                ));
            }
            *count += 1;
            self.calculate_grid()?;
        }
        Ok(())
    }

    fn calculated_grid(&self) -> Result<&[CalculatedCells], String> {
        self.grid_cache
            .0
            .get_or_init(|| calculate(&self.sheets))
            .as_deref()
            .map_err(Clone::clone)
    }

    pub(crate) fn grid_inspection(&self) -> Option<Value> {
        if self.sheets.is_empty() {
            return None;
        }
        let calculated = self.calculated_grid();
        Some(Value::Array(
            self.sheets
                .iter()
                .enumerate()
                .map(|(index, sheet)| {
                    let fallback;
                    let (cells, error) = match &calculated {
                        Ok(cells) => (&cells[index], None),
                        Err(error) => {
                            fallback = sheet
                                .cells
                                .iter()
                                .map(|(&address, input)| {
                                    let formula = input.starts_with('=');
                                    let value = if formula {
                                        Scalar::Empty
                                    } else {
                                        evaluate::literal(input)
                                    };
                                    (
                                        address,
                                        Cell {
                                            input: Some(input.clone()),
                                            value,
                                            error: formula.then_some(Error::Calc),
                                            spill_from: None,
                                            spill_range: None,
                                        },
                                    )
                                })
                                .collect();
                            (&fallback, Some(error))
                        }
                    };
                    let views = cells
                        .iter()
                        .map(|(&address, cell)| (address, sheet.view_cell(address, cell)))
                        .collect::<BTreeMap<_, _>>();
                    let mut info = json!({
                        "id": sheet.id,
                        "name": sheet.name,
                        "csv_separator": sheet.csv_separator,
                        "cells": views,
                    });
                    if !sheet.freeze_panes.is_clear() {
                        info["freeze_panes"] = json!(sheet.freeze_panes);
                    }
                    if let Some(warning) = sheet.freeze_import_warning {
                        info["freeze_import_warning"] = json!(warning.detail());
                    }
                    if let Some(filter) = &sheet.range_filter {
                        info["range_filter"] = json!(filter);
                        if error.is_none() {
                            info["filtered_rows"] =
                                json!(sheet.filtered_rows(cells).unwrap_or_default());
                        }
                    }
                    if !sheet.sparklines.is_empty() && error.is_none() {
                        match sheet.sparkline_view(cells, &sheet.sparklines) {
                            Ok(charts) => info["sparklines"] = charts,
                            Err(error) => info["sparkline_error"] = json!(error),
                        }
                    }
                    if !sheet.views.is_empty() {
                        info["views"] = json!(sheet.views);
                    }
                    if !sheet.outline.is_empty() {
                        info["outline"] = json!(sheet.outline);
                    }
                    if !sheet.manually_hidden_rows.is_empty() {
                        info["manually_hidden_rows"] = json!(sheet.manually_hidden_rows);
                    }
                    if let Some(error) = error {
                        info["error"] = json!(error);
                    }
                    if !sheet.styles.is_empty() {
                        info["styles"] = json!(sheet.styles);
                    }
                    if !sheet.charts.is_empty() {
                        info["charts"] = json!(sheet.charts);
                    }
                    if !sheet.tables.is_empty() {
                        info["tables"] = json!(sheet.tables);
                    }
                    if !sheet.pivots.is_empty() {
                        info["pivots"] = json!(
                            sheet
                                .pivots
                                .iter()
                                .map(pivot::Pivot::view)
                                .collect::<Vec<_>>()
                        );
                    }
                    if !sheet.highlight_rules.is_empty() {
                        info["highlight_rules"] = json!(sheet.highlight_rules);
                        match highlight::project(&sheet.highlight_rules, cells, None) {
                            Ok(colors) => info["highlights"] = json!(colors),
                            Err(error) => info["highlight_error"] = json!(error),
                        }
                    }
                    if !sheet.list_validation.is_empty() {
                        info["list_validation"] = json!(sheet.list_validation);
                        info["list_validation_invalid"] = json!(sheet.invalid_list_cells(
                            None,
                            &self.sheets,
                            calculated.as_ref().ok().copied()
                        ));
                    }
                    info
                })
                .collect(),
        ))
    }

    fn sheet_index(&self, id: &str) -> Result<usize, String> {
        self.sheets
            .iter()
            .position(|sheet| sheet.id == id)
            .ok_or_else(|| format!("unknown sheet {id:?}"))
    }

    fn check_name_available(&self, name: &str, ignore_id: &str) -> Result<(), String> {
        validate_name(name)?;
        let key = name.trim().to_lowercase();
        if self
            .sheets
            .iter()
            .any(|s| s.id != ignore_id && s.name.trim().to_lowercase() == key)
        {
            return Err(format!("duplicate sheet name {name:?}"));
        }
        Ok(())
    }

    fn push_sheet(&mut self, sheet: Sheet) -> Result<(), String> {
        self.require_unbound_workbook()?;
        if !valid_layer_id(&sheet.id) {
            return Err(format!("invalid sheet ID {:?}", sheet.id));
        }
        if self.sheets.len() == GRID_MAX_SHEETS {
            return Err(format!(
                "document exceeds the {GRID_MAX_SHEETS} sheet limit"
            ));
        }
        if self.sheets.iter().any(|existing| existing.id == sheet.id) {
            return Err(format!("duplicate sheet ID {:?}", sheet.id));
        }
        self.check_name_available(&sheet.name, &sheet.id)?;
        self.sheets.push(sheet);
        self.grid_dirty = true;
        Ok(())
    }
}

impl Document {
    pub(crate) fn add_sheet(&mut self, id: String, name: Option<String>) -> Result<(), String> {
        self.docs
            .get_or_insert_with(Docs::default)
            .push_sheet(Sheet {
                name: name.unwrap_or_else(|| id.clone()),
                id,
                cells: BTreeMap::new(),
                styles: BTreeMap::new(),
                csv_separator: CsvSeparator::default(),
                charts: Vec::new(),
                tables: Vec::new(),
                pivots: Vec::new(),
                list_validation: Vec::new(),
                highlight_rules: Vec::new(),
                freeze_panes: Default::default(),
                freeze_import_warning: None,
                range_filter: None,
                views: Vec::new(),
                sparklines: BTreeMap::new(),
                xlsx_source_merges: false,
                manually_hidden_rows: Default::default(),
                outline: Default::default(),
            })
    }

    pub(crate) fn rename_sheet(&mut self, id: &str, name: String) -> Result<(), String> {
        let docs = self.docs_mut()?;
        docs.require_unbound_workbook()?;
        let index = docs.sheet_index(id)?;
        docs.check_name_available(&name, id)?;
        let mut sheets = docs.sheets.clone();
        rewrite_sheet_references(&mut sheets, &docs.sheets[index].name, Some(&name))?;
        sheets[index].name = name;
        validate_sheets(&sheets)?;
        docs.sheets = sheets;
        docs.grid_dirty = true;
        Ok(())
    }

    pub(crate) fn remove_sheet(&mut self, id: &str) -> Result<(), String> {
        let docs = self.docs_mut()?;
        docs.require_unbound_workbook()?;
        let index = docs.sheet_index(id)?;
        let mut sheets = docs.sheets.clone();
        let removed = sheets.remove(index);
        rewrite_sheet_references(&mut sheets, &removed.name, None)?;
        validate_sheets(&sheets)?;
        docs.sheets = sheets;
        docs.grid_dirty = true;
        Ok(())
    }

    pub(crate) fn set_cell(
        &mut self,
        sheet: &str,
        cell: &str,
        input: String,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let address = Address::parse(cell)?;
        validate_input(&input)?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let range = Range::new(address, address);
        let checks = docs.list_checks(index, range, recalculations)?;
        let sheet = &mut docs.sheets[index];
        sheet.require_unreserved_pivot_range(range)?;
        set_input(&mut sheet.cells, address, input);
        sheet.sync_table_headers(range)?;
        checks.require(sheet)?;
        docs.grid_dirty = true;
        Ok(())
    }

    pub(crate) fn set_range(
        &mut self,
        sheet: &str,
        start: &str,
        values: Vec<Vec<Input>>,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let start = Address::parse(start)?;
        let columns = values.first().map_or(0, Vec::len);
        if columns == 0
            || values.len() > GRID_MAX_CELLS
            || columns > GRID_MAX_CELLS
            || values.iter().any(|row| row.len() != columns)
        {
            return Err("set_range requires a nonempty rectangular matrix".into());
        }
        let end = start
            .shifted((values.len() - 1) as u32, (columns - 1) as u32)
            .ok_or("grid matrix exceeds the sheet bounds")?;
        let range = Range::new(start, end);
        range.check_size()?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let checks = docs.list_checks(index, range, recalculations)?;
        let sheet = &mut docs.sheets[index];
        sheet.require_unreserved_pivot_range(range)?;
        for (address, value) in range.cells().zip(values.into_iter().flatten()) {
            let input = value.text();
            validate_input(&input)?;
            set_input(&mut sheet.cells, address, input);
        }
        sheet.sync_table_headers(range)?;
        checks.require(sheet)?;
        docs.grid_dirty = true;
        Ok(())
    }

    pub(crate) fn clear_range(
        &mut self,
        sheet: &str,
        range: &str,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        let range = Range::parse(range)?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let checks = docs.list_checks(index, range, recalculations)?;
        let sheet = &mut docs.sheets[index];
        sheet.require_unreserved_pivot_range(range)?;
        sheet.cells.retain(|&address, _| !range.contains(address));
        sheet.sync_table_headers(range)?;
        checks.require(sheet)?;
        docs.grid_dirty = true;
        Ok(())
    }

    /// Reads a rectangular range of calculated grid cells, with nulls for empty addresses.
    pub fn sheet_range(&self, id: &str, range: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(id)?;
        let range = Range::parse(range)?;
        let calculated = docs.calculated_grid()?;
        let sheet = &docs.sheets[index];
        let cells: Vec<_> = range
            .cells()
            .map(|address| {
                calculated[index]
                    .get(&address)
                    .map(|cell| sheet.view_cell(address, cell))
            })
            .collect();
        let mut output = json!({
            "sheet":id,"range":range.canonical(),"rows":cells.chunks(range.cols()).collect::<Vec<_>>()
        });
        let styles = sheet
            .styles
            .range(range.start..=range.end)
            .filter(|(address, _)| range.contains(**address))
            .collect::<BTreeMap<_, _>>();
        if !styles.is_empty() {
            output["styles"] = json!(styles);
        }
        let highlights =
            highlight::project(&sheet.highlight_rules, &calculated[index], Some(range))?;
        if !highlights.is_empty() {
            output["highlights"] = json!(highlights);
        }
        Ok(output)
    }
}

fn set_input(cells: &mut BTreeMap<Address, String>, address: Address, input: String) {
    if input.is_empty() {
        cells.remove(&address);
    } else {
        cells.insert(address, input);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[json!({"op":"add_sheet","id":"budget","name":"Budget"})])
            .unwrap();
        doc
    }

    fn cell(state: &Value, address: &str) -> Value {
        state["docs"]["sheets"][0]["cells"][address].clone()
    }

    fn number(state: &Value, address: &str, value: f64) {
        assert_eq!(
            cell(state, address)["value"].as_f64(),
            Some(value),
            "{address}"
        );
    }

    #[test]
    fn cross_sheet_ranges_spills_and_cycles_recalculate_together() {
        let mut doc = grid();
        doc.edit(&[
            json!({"op":"add_sheet","id":"source","name":"Mira's Café"}),
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[[
                "=SUM('mira''s café'!$A$1:$A$2)",
                "=SUM('Mira''s Café'!F1#)",
                "='Mira''s Café'!G2",
                "=COUNT('Mira''s Café'!F1#)",
                "='Mira''s Café'!C1",
                "=Unknown!A1",
                r#"="Mira's Café!A1""#
            ]]}),
            json!({"op":"set_range","sheet":"source","start":"A1","values":[
                [2,null,"=Budget!E1",null,null,"=SEQUENCE(Budget!A1,2)"],
                [1,null,null,null,null,null]
            ]}),
        ])
        .unwrap();
        let state = doc.inspect();
        number(&state, "A1", 3.0);
        number(&state, "B1", 21.0);
        number(&state, "C1", 4.0);
        number(&state, "D1", 6.0);
        assert_eq!(cell(&state, "E1")["error"], "#CIRC!");
        assert_eq!(cell(&state, "F1")["error"], "#REF!");
        assert_eq!(cell(&state, "G1")["value"], "Mira's Café!A1");

        doc.edit(&[json!({"op":"rename_sheet","id":"source","name":"Costs"})])
            .unwrap();
        let state = doc.inspect();
        assert_eq!(cell(&state, "A1")["input"], "=SUM(Costs!$A$1:$A$2)");
        assert_eq!(cell(&state, "B1")["input"], "=SUM(Costs!F1#)");
        number(&state, "C1", 4.0);
        doc.edit(&[
            json!({"op":"remove_sheet","id":"source"}),
            json!({"op":"add_sheet","id":"other","name":"Costs"}),
            json!({"op":"set_cell","sheet":"other","cell":"A1","input":"9"}),
        ])
        .unwrap();
        let state = doc.inspect();
        assert_eq!(cell(&state, "A1")["input"], "=SUM(#REF!)");
        assert_eq!(cell(&state, "A1")["error"], "#REF!");
        assert_eq!(cell(&state, "C1")["input"], "=#REF!");
        assert_eq!(cell(&state, "C1")["error"], "#REF!");
        number(&state, "D1", 0.0);
        assert_eq!(cell(&state, "G1")["input"], r#"="Mira's Café!A1""#);
    }

    #[test]
    fn recalculates_forward_spill_children_and_blockers_on_range_edits() {
        let mut doc = grid();
        doc.edit(&[
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[
                ["=SUM(F2#)", "=G4*2", null, null, null, null, 3],
                [3, 2.25, "='a'", "=A2*B2", null, "=SEQUENCE(G1,2,10,2)", null],
                [2, 4.5, null, "=$A3*B$3", null, null, null],
                [null, null, null, "=SUM(D2:D3)", null, null, null],
            ]}),
        ])
        .unwrap_err();
        doc.edit(&[
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[
                ["=SUM(F2#)", "=G4*2", null, null, null, null, 3],
                [3, 2.25, "'001", "=A2*B2", null, "=SEQUENCE(G1,2,10,2)", null],
                [2, 4.5, null, "=$A3*B$3", null, null, null],
                [null, null, null, "=SUM(D2:D3)", null, null, null],
            ]}),
        ])
        .unwrap();
        let state = doc.inspect();
        number(&state, "A1", 90.0);
        number(&state, "B1", 40.0);
        number(&state, "D4", 15.75);
        assert_eq!(cell(&state, "C2")["value"], "001");
        assert_eq!(cell(&state, "F2")["spill_range"], "F2:G4");
        assert_eq!(cell(&state, "G4"), json!({"value":20.0,"spill_from":"F2"}));
        let range = doc.sheet_range("budget", "g4:g5").unwrap();
        assert_eq!(range["range"], "G4:G5");
        assert_eq!(range["rows"][0][0]["value"], 20.0);
        assert!(range["rows"][1][0].is_null());

        doc.edit(&[json!({"op":"set_cell","sheet":"budget","cell":"G4","input":"99"})])
            .unwrap();
        let state = doc.inspect();
        assert_eq!(cell(&state, "F2")["error"], "#SPILL!");
        assert_eq!(cell(&state, "A1")["error"], "#REF!");
        number(&state, "B1", 198.0);
        assert!(cell(&state, "F4").is_null());

        doc.edit(&[json!({"op":"clear_range","sheet":"budget","range":"G4:G4"})])
            .unwrap();
        let state = doc.inspect();
        assert_eq!(cell(&state, "G4")["spill_from"], "F2");
        number(&state, "A1", 90.0);
        let saved = serde_json::to_value(&doc).unwrap();
        assert_eq!(
            saved["docs"]["sheets"][0]["cells"]["F2"],
            "=SEQUENCE(G1,2,10,2)"
        );
        assert!(saved["docs"]["sheets"][0]["cells"].get("G4").is_none());
        let reopened: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(reopened.inspect(), state);
    }

    #[test]
    fn matches_scalar_errors_coercions_and_dynamic_dependency_order() {
        let mut doc = grid();
        doc.edit(&[json!({"op":"set_range","sheet":"budget","start":"A1","values":[[
            "=2^3^2", "=-2^2", "=50%+0.25", "=\"a\"\"b\"&TRUE",
            "=A4", "=SUM(TRUE,1)", "=COUNT(\"1\")", "=SUM(1,\"a\")",
            "=AVERAGE(A4:B4)", "=1/0", "=IF(FALSE,K1,5)", "=L1+1",
            "=IFERROR(J1,17)", "=DOES_NOT_EXIST(1)", "=SUM(A4#)",
            "=SEQUENCE(0,2)", "=SEQUENCE(-1,2)", "=SUM(R2#)",
            "=SEQUENCE(T2,1,20,1)", "=SUM(S1#)", "=SUM(U2#)",
        ], [
            null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,
            "=SEQUENCE(2.5,1,3)", null, 3, "=SEQUENCE(U3+2)",
        ]]})]).unwrap();
        let state = doc.inspect();
        for (addr, result) in [
            ("A1", 64.0),
            ("B1", 4.0),
            ("C1", 0.75),
            ("E1", 0.0),
            ("F1", 2.0),
            ("G1", 1.0),
            ("K1", 5.0),
            ("M1", 17.0),
            ("R1", 7.0),
            ("T1", 63.0),
        ] {
            number(&state, addr, result);
        }
        assert_eq!(cell(&state, "D1")["value"], "a\"bTRUE");
        for (addr, error) in [
            ("H1", "#VALUE!"),
            ("I1", "#DIV/0!"),
            ("J1", "#DIV/0!"),
            ("L1", "#CIRC!"),
            ("N1", "#NAME?"),
            ("O1", "#REF!"),
            ("P1", "#CALC!"),
            ("Q1", "#VALUE!"),
            ("U2", "#CIRC!"),
        ] {
            assert_eq!(cell(&state, addr)["error"], error, "{addr}");
        }
    }

    #[test]
    fn spill_ownership_stabilizes_for_arrays_using_later_spill_children() {
        let mut doc = grid();
        doc.edit(&[
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[[
                "=D2", "=SUM(D1#)", null, "=SEQUENCE(H2,1,10,1)", null, null, null,
                "=SEQUENCE(2,1,1,2)"
            ]]}),
        ])
        .unwrap();
        let state = doc.inspect();
        number(&state, "A1", 11.0);
        number(&state, "B1", 33.0);
        number(&state, "D3", 12.0);
        number(&state, "H2", 3.0);
    }

    #[test]
    fn rejects_invalid_ranges_formulas_and_sheet_names_atomically() {
        let mut doc = grid();
        let previous = doc.inspect();
        for invalid in [
            json!({"op":"set_cell","sheet":"budget","cell":"IW1","input":"1"}),
            json!({"op":"set_cell","sheet":"budget","cell":"A1","input":"=A2+"}),
            json!({"op":"set_cell","sheet":"budget","cell":"A1","input":"x".repeat(GRID_MAX_INPUT_BYTES+1)}),
            json!({"op":"set_range","sheet":"budget","start":"IV65536","values":[[1,2]]}),
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[[true],[]]}),
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[[{}]]}),
            json!({"op":"clear_range","sheet":"budget","range":"A1:IV65536"}),
            json!({"op":"add_sheet","id":"another","name":" bUdGeT "}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"set_cell","sheet":"budget","cell":"A1","input":"123"}),
                    invalid.clone()
                ])
                .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), previous);
        }
    }

    #[test]
    fn combined_depth_and_derived_text_are_bounded() {
        let mut doc = grid();
        let rows: Vec<_> = (1..=30)
            .map(|row| {
                vec![if row == 30 {
                    "7".into()
                } else {
                    format!("={}A{}{}", "IF(TRUE,".repeat(30), row + 1, ",0)".repeat(30))
                }]
            })
            .collect();
        doc.edit(&[json!({"op":"set_range","sheet":"budget","start":"A1","values":rows})])
            .unwrap();
        assert_eq!(cell(&doc.inspect(), "A1")["error"], "#CALC!");
        number(&doc.inspect(), "A30", 7.0);

        let previous = doc.inspect();
        let mut rows = vec![vec!["x".repeat(GRID_MAX_INPUT_BYTES)]];
        rows.extend(
            (0..=GRID_MAX_TOTAL_INPUT_BYTES / GRID_MAX_INPUT_BYTES).map(|_| vec!["=C1".into()]),
        );
        assert!(
            doc.edit(&[json!({"op":"set_range","sheet":"budget","start":"C1","values":rows})])
                .unwrap_err()
                .contains("calculated grid text limit")
        );
        assert_eq!(doc.inspect(), previous);
    }

    #[test]
    fn comparisons_distinguish_types_and_coerce_blanks_to_the_other_type() {
        let mut doc = grid();
        doc.edit(&[
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[[
                "=\"1\"=1", "=1=\"1\"", "=1<\"2\"", "=\"A\"=\"a\"",
                "=\"ABC\">\"abc\"", "=A2=0", "=A2=\"\"", "=A2=FALSE"
            ]]}),
        ])
        .unwrap();
        let inspection = doc.inspect();
        for (addr, expected) in [
            ("A1", false),
            ("B1", false),
            ("C1", true),
            ("D1", true),
            ("E1", false),
            ("F1", true),
            ("G1", true),
            ("H1", true),
        ] {
            assert_eq!(cell(&inspection, addr)["value"], expected, "{addr}");
        }
    }

    #[test]
    fn supports_the_full_spill_limit_without_quadratic_child_reads() {
        let mut doc = grid();
        doc.edit(&[
            json!({"op":"set_cell","sheet":"budget","cell":"A1","input":"=SEQUENCE(16384)"}),
        ])
        .unwrap();
        let inspection = doc.inspect();
        assert_eq!(
            inspection["docs"]["sheets"][0]["cells"]
                .as_object()
                .unwrap()
                .len(),
            GRID_MAX_CELLS
        );
        number(&inspection, "A16384", 16384.0);
    }
}
