use std::{collections::HashSet, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use super::{Address, CalculatedCells, Document, Range, Scalar, Sheet, valid_layer_id};
use crate::present;

mod svg;

pub const GRID_MAX_CHARTS: usize = 16;
pub const GRID_MAX_CHART_SERIES: usize = 8;
pub const GRID_MAX_CHART_CATEGORIES: usize = 128;
pub const GRID_MAX_CHART_TITLE_BYTES: usize = 256;
pub const GRID_MAX_CHART_LABEL_CHARS: usize = 128;
const MAX_HEADER_RECALCULATIONS: usize = 16;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::docs::grid) enum Kind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::docs::grid) enum Direction {
    #[default]
    Columns,
    Rows,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::docs::grid) enum Legend {
    #[default]
    Bottom,
    None,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::grid) struct Chart {
    pub(in crate::docs::grid) id: String,
    pub(in crate::docs::grid) range: String,
    pub(in crate::docs::grid) kind: Kind,
    pub(in crate::docs::grid) by: Direction,
    pub(in crate::docs::grid) title: String,
    pub(in crate::docs::grid) legend: Legend,
    pub(in crate::docs::grid) header_row: bool,
    pub(in crate::docs::grid) header_column: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChartEdit {
    sheet: String,
    id: String,
    #[serde(default, deserialize_with = "present")]
    range: Option<String>,
    #[serde(default, deserialize_with = "present")]
    kind: Option<Kind>,
    #[serde(default, deserialize_with = "present")]
    by: Option<Direction>,
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    legend: Option<Legend>,
    #[serde(default, deserialize_with = "present")]
    header_row: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    header_column: Option<bool>,
}

impl ChartEdit {
    fn empty(&self) -> bool {
        self.range.is_none()
            && self.kind.is_none()
            && self.by.is_none()
            && self.title.is_none()
            && self.legend.is_none()
            && self.header_row.is_none()
            && self.header_column.is_none()
    }
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Chart>, D::Error> {
    struct Charts;
    impl<'de> de::Visitor<'de> for Charts {
        type Value = Vec<Chart>;

        fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("a bounded list of spreadsheet charts")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> Result<Self::Value, A::Error> {
            let mut charts = Vec::new();
            while charts.len() < GRID_MAX_CHARTS {
                let Some(chart) = sequence.next_element()? else {
                    return Ok(charts);
                };
                charts.push(chart);
            }
            if sequence.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom(chart_limit()));
            }
            Ok(charts)
        }
    }
    deserializer.deserialize_seq(Charts)
}

fn chart_limit() -> String {
    format!("document exceeds the {GRID_MAX_CHARTS} chart limit")
}

pub(super) fn validate(sheets: &[Sheet]) -> Result<(), String> {
    if sheets.iter().map(|sheet| sheet.charts.len()).sum::<usize>() > GRID_MAX_CHARTS {
        return Err(chart_limit());
    }
    for sheet in sheets {
        let mut ids = HashSet::new();
        for chart in &sheet.charts {
            if !ids.insert(&chart.id) {
                return Err(format!(
                    "duplicate chart ID {:?} on sheet {:?}",
                    chart.id, sheet.id
                ));
            }
            chart.validate()?;
        }
    }
    Ok(())
}

impl Chart {
    pub(in crate::docs::grid) fn validate(&self) -> Result<(), String> {
        if !valid_layer_id(&self.id) {
            return Err(format!("invalid chart ID {:?}", self.id));
        }
        if self.title.len() > GRID_MAX_CHART_TITLE_BYTES
            || self.title.chars().any(|c| !valid_text_char(c))
        {
            return Err(format!(
                "chart title must be one line of at most {GRID_MAX_CHART_TITLE_BYTES} UTF-8 bytes"
            ));
        }
        let range = Range::parse(&self.range)?;
        if self.range != range.canonical() {
            return Err("stored chart range must use canonical A1 form".into());
        }
        let (series, categories) = self.dimensions(range);
        if series == 0 || categories == 0 {
            return Err("chart headers must leave at least one series and category".into());
        }
        if series > GRID_MAX_CHART_SERIES || categories > GRID_MAX_CHART_CATEGORIES {
            return Err(format!(
                "chart range exceeds {GRID_MAX_CHART_SERIES} series or {GRID_MAX_CHART_CATEGORIES} categories"
            ));
        }
        Ok(())
    }

    fn dimensions(&self, range: Range) -> (usize, usize) {
        let cols = range.cols() - usize::from(self.header_column);
        let rows = range.area() / range.cols() - usize::from(self.header_row);
        match self.by {
            Direction::Columns => (cols, rows),
            Direction::Rows => (rows, cols),
        }
    }

    fn source<T, R>(&self, row: T, col: T, value: impl FnOnce(T, T) -> R) -> R {
        if self.by == Direction::Rows {
            value(col, row)
        } else {
            value(row, col)
        }
    }

    pub(in crate::docs::grid) fn data(
        &self,
        calculated: &CalculatedCells,
    ) -> Result<ChartData, String> {
        let range = Range::parse(&self.range)?;
        let (series_count, category_count) = self.dimensions(range);
        let cell = |row, col| {
            calculated
                .get(&Address::new(
                    range.start.row() + row,
                    range.start.col() + col,
                ))
                .filter(|cell| cell.error.is_none())
                .map(|cell| &cell.value)
        };
        let source = |row, col| self.source(row, col, cell);
        let (names, categories) = self.source(self.header_row, self.header_column, |a, b| (a, b));
        let offset_cat = u32::from(names);
        let offset_series = u32::from(categories);
        let categories = (0..category_count)
            .map(|i| {
                let value = categories
                    .then(|| source(i as u32 + offset_cat, 0))
                    .flatten();
                label(value, "Category", i)
            })
            .collect();
        let series = (0..series_count)
            .map(|i| {
                let series = i as u32 + offset_series;
                let value = names.then(|| source(0, series)).flatten();
                Series {
                    name: label(value, "Series", i),
                    values: (0..category_count)
                        .map(
                            |category| match source(category as u32 + offset_cat, series) {
                                Some(Scalar::Number(value)) if value.is_finite() => Some(*value),
                                _ => None,
                            },
                        )
                        .collect(),
                }
            })
            .collect();
        Ok(ChartData { categories, series })
    }
}

#[derive(Serialize)]
pub(in crate::docs::grid) struct ChartData {
    pub(in crate::docs::grid) categories: Vec<String>,
    pub(in crate::docs::grid) series: Vec<Series>,
}

#[derive(Serialize)]
pub(in crate::docs::grid) struct Series {
    pub(in crate::docs::grid) name: String,
    pub(in crate::docs::grid) values: Vec<Option<f64>>,
}

fn valid_text_char(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}')
}

fn label(value: Option<&Scalar>, fallback: &str, index: usize) -> String {
    let value = match value {
        Some(Scalar::Number(value)) if value.is_finite() => number(*value),
        Some(Scalar::Bool(value)) => if *value { "TRUE" } else { "FALSE" }.into(),
        Some(Scalar::Text(value)) => value
            .chars()
            .take(GRID_MAX_CHART_LABEL_CHARS)
            .map(|c| if valid_text_char(c) { c } else { ' ' })
            .collect::<String>(),
        _ => String::new(),
    };
    if value.trim().is_empty() {
        format!("{fallback} {}", index + 1)
    } else {
        value
    }
}

fn number(value: f64) -> String {
    let magnitude = value.abs();
    if magnitude == 0.0 {
        "0".into()
    } else if !(0.00001..1e9).contains(&magnitude) {
        format!("{value:e}")
    } else {
        value.to_string()
    }
}

fn infer_headers(range: Range, cells: &CalculatedCells) -> (bool, bool) {
    let row = range.start.row();
    let col = range.start.col();
    let value = |row, col| {
        cells
            .get(&Address::new(row, col))
            .filter(|cell| cell.error.is_none())
            .map(|cell| &cell.value)
            .filter(|v| {
                !matches!(v, Scalar::Empty)
                    && !matches!(v, Scalar::Text(text) if text.trim().is_empty())
            })
    };
    let corner = value(row, col);
    let has_row = row < range.end.row();
    let has_col = col < range.end.col();
    let labels = |values: Vec<&Scalar>| {
        !values.is_empty()
            && (corner.is_none()
                || values
                    .iter()
                    .all(|value| !matches!(value, Scalar::Number(_))))
    };
    let header_row = has_row
        && if has_col {
            labels(
                (col + 1..=range.end.col())
                    .filter_map(|c| value(row, c))
                    .collect(),
            )
        } else {
            corner.is_some_and(|value| !matches!(value, Scalar::Number(_)))
        };
    let header_column = has_col
        && if has_row {
            labels(
                (row + 1..=range.end.row())
                    .filter_map(|r| value(r, col))
                    .collect(),
            )
        } else {
            corner.is_some_and(|value| !matches!(value, Scalar::Number(_)))
        };
    (header_row, header_column)
}

impl Document {
    pub(crate) fn edit_chart(
        &mut self,
        edit: ChartEdit,
        add: bool,
        recalculations: &mut usize,
    ) -> Result<(), String> {
        if !valid_layer_id(&edit.id) {
            return Err(format!("invalid chart ID {:?}", edit.id));
        }
        if !add && edit.empty() {
            return Err("set_chart requires at least one chart field".into());
        }
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        let current = docs.sheets[index]
            .charts
            .iter()
            .position(|chart| chart.id == edit.id);
        if add && current.is_some() {
            return Err(format!("duplicate chart ID {:?}", edit.id));
        }
        if add
            && docs
                .sheets
                .iter()
                .map(|sheet| sheet.charts.len())
                .sum::<usize>()
                >= GRID_MAX_CHARTS
        {
            return Err(chart_limit());
        }
        let existing =
            current.map(|index_in_sheet| docs.sheets[index].charts[index_in_sheet].clone());
        let prior = existing.as_ref();
        if !add && prior.is_none() {
            return Err(format!("unknown chart ID {:?}", edit.id));
        }
        let range = Range::parse(
            edit.range
                .as_deref()
                .or_else(|| prior.map(|chart| chart.range.as_str()))
                .ok_or("add_chart requires a source range")?,
        )?;
        let canonical = range.canonical();
        let resolved = prior
            .filter(|chart| chart.range == canonical)
            .map(|chart| (chart.header_row, chart.header_column));
        let (header_row, header_column) = match resolved {
            Some(flags) => flags,
            None if edit.header_row.is_some() && edit.header_column.is_some() => (false, false),
            None => {
                // Reject obviously oversized rectangles before calculating or
                // walking header cells. One header in either axis is possible.
                let direction = edit
                    .by
                    .or_else(|| prior.map(|c| c.by))
                    .unwrap_or_else(|| default_direction(range));
                let (cols, rows) = (range.cols(), range.area() / range.cols());
                let (series, categories) = if direction == Direction::Columns {
                    (cols, rows)
                } else {
                    (rows, cols)
                };
                if series > GRID_MAX_CHART_SERIES + 1 || categories > GRID_MAX_CHART_CATEGORIES + 1
                {
                    return Err(format!(
                        "chart range exceeds {GRID_MAX_CHART_SERIES} series or {GRID_MAX_CHART_CATEGORIES} categories"
                    ));
                }
                if docs.grid_dirty {
                    if *recalculations >= MAX_HEADER_RECALCULATIONS {
                        return Err(format!(
                            "chart header inference exceeds {MAX_HEADER_RECALCULATIONS} intermediate grid recalculations per batch"
                        ));
                    }
                    *recalculations += 1;
                    docs.calculate_grid()?;
                }
                infer_headers(range, &docs.calculated_grid()?[index])
            }
        };
        let chart = Chart {
            id: edit.id,
            range: canonical,
            kind: edit
                .kind
                .or_else(|| prior.map(|chart| chart.kind))
                .unwrap_or_default(),
            by: edit
                .by
                .or_else(|| prior.map(|chart| chart.by))
                .unwrap_or_else(|| default_direction(range)),
            title: edit
                .title
                .or_else(|| prior.map(|chart| chart.title.clone()))
                .unwrap_or_default(),
            legend: edit
                .legend
                .or_else(|| prior.map(|chart| chart.legend))
                .unwrap_or_default(),
            header_row: edit.header_row.unwrap_or(header_row),
            header_column: edit.header_column.unwrap_or(header_column),
        };
        chart.validate()?;
        let charts = &mut docs.sheets[index].charts;
        if let Some(index) = current {
            charts[index] = chart;
        } else {
            charts.push(chart);
        }
        Ok(())
    }

    pub(crate) fn remove_chart(&mut self, sheet: &str, id: &str) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        let charts = &mut docs.sheets[index].charts;
        let index = charts
            .iter()
            .position(|chart| chart.id == id)
            .ok_or_else(|| format!("unknown chart ID {id:?}"))?;
        charts.remove(index);
        Ok(())
    }

    fn chart_data(&self, sheet: &str, id: &str) -> Result<(&Chart, ChartData), String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(sheet)?;
        let chart = docs.sheets[index]
            .charts
            .iter()
            .find(|chart| chart.id == id)
            .ok_or_else(|| format!("unknown chart ID {id:?}"))?;
        Ok((chart, chart.data(&docs.calculated_grid()?[index])?))
    }

    /// Reads one chart and the current calculated values of its source cells.
    pub fn sheet_chart(&self, sheet: &str, id: &str) -> Result<Value, String> {
        let (chart, data) = self.chart_data(sheet, id)?;
        Ok(json!({"sheet":sheet,"chart":chart,"categories":data.categories,"series":data.series}))
    }

    /// Exports a standalone SVG using the chart's current calculated values.
    pub fn export_sheet_chart(&self, sheet: &str, id: &str) -> Result<Vec<u8>, String> {
        let (chart, data) = self.chart_data(sheet, id)?;
        Ok(svg::render(chart, &data).into_bytes())
    }
}

fn default_direction(range: Range) -> Direction {
    if range.start.row() == range.end.row() && range.start.col() != range.end.col() {
        Direction::Rows
    } else {
        Direction::Columns
    }
}

#[cfg(test)]
mod tests;
