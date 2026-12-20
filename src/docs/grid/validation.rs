use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Value, json};

use super::{
    Address, CalculatedCells, Document, GRID_MAX_CELLS, Range, Scalar, Sheet, evaluate,
    validate_input,
};
use crate::{docs::Docs, present};

pub(super) const MAX_RULES: usize = 64;
const MAX_VALUES: usize = 64;
pub(super) const MAX_LIST_LENGTH: usize = 255;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Policy {
    #[default]
    Stop,
    Warn,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListRule {
    #[serde(
        serialize_with = "serialize_range",
        deserialize_with = "deserialize_range"
    )]
    pub(super) range: Range,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) values: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) source: Option<ListSource>,
    pub(super) allow_blank: bool,
    pub(super) policy: Policy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetListValidation {
    sheet: String,
    #[serde(deserialize_with = "deserialize_range")]
    range: Range,
    #[serde(default, deserialize_with = "present")]
    values: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    source: Option<ListSource>,
    #[serde(default = "allow_blank")]
    allow_blank: bool,
    #[serde(default)]
    policy: Policy,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListSource {
    pub(super) sheet: String,
    #[serde(
        serialize_with = "serialize_range",
        deserialize_with = "deserialize_range"
    )]
    pub(super) range: Range,
}

impl ListSource {
    fn validate(&self) -> Result<(), String> {
        self.range.check_size()?;
        if self.range.start.row() != self.range.end.row() && self.range.cols() != 1 {
            return Err("A list validation source must be a single row or column".into());
        }
        Ok(())
    }
}

fn allow_blank() -> bool {
    true
}

fn serialize_range<S: Serializer>(range: &Range, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&range.canonical())
}

fn deserialize_range<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Range, D::Error> {
    Range::parse(&String::deserialize(deserializer)?).map_err(de::Error::custom)
}

impl ListRule {
    fn validate(&self) -> Result<(), String> {
        self.range.check_size()?;
        let values = match (&self.values, &self.source) {
            (Some(values), None) => values,
            (None, Some(source)) => return source.validate(),
            _ => {
                return Err(
                    "Provide either literal values or a source range for list validation".into(),
                );
            }
        };
        let mut distinct = HashSet::new();
        if values.is_empty()
            || values.len() > MAX_VALUES
            || values.iter().any(|value| {
                value.trim().is_empty()
                    || value.contains([',', '"'])
                    || value
                        .chars()
                        .any(|ch| ch.is_control() || matches!(ch, '\u{fffe}' | '\u{ffff}'))
                    || !distinct.insert(value.to_ascii_lowercase())
            })
        {
            return Err(format!(
                "A list validation rule requires 1 to {MAX_VALUES} distinct, nonblank choices without commas, quotes or control characters"
            ));
        }
        let size = values
            .iter()
            .map(|value| value.encode_utf16().count())
            .sum::<usize>()
            + values.len()
            - 1;
        if size > MAX_LIST_LENGTH {
            return Err(format!(
                "List choices and separators exceed {MAX_LIST_LENGTH} UTF-16 units"
            ));
        }
        Ok(())
    }

    fn choices(&self, sheets: &[Sheet], calculated: Option<&[CalculatedCells]>) -> Vec<ListChoice> {
        if let Some(values) = &self.values {
            return values
                .iter()
                .map(|value| ListChoice::text(value.clone()))
                .collect();
        }
        let Some(source) = &self.source else {
            return Vec::new();
        };
        let cells = calculated.and_then(|grid| {
            sheets
                .iter()
                .position(|sheet| sheet.id == source.sheet)
                .and_then(|index| grid.get(index))
        });
        let Some(cells) = cells else {
            return Vec::new();
        };
        source
            .range
            .cells()
            .filter_map(|address| {
                let cell = cells.get(&address)?;
                if let Some(error) = cell.error {
                    return Some(ListChoice::text(error.text().to_owned()));
                }
                let value = scalar_text(&cell.value)?;
                Some(if matches!(&cell.value, Scalar::Text(_)) {
                    ListChoice::text(value)
                } else {
                    ListChoice {
                        input: value.clone(),
                        value,
                    }
                })
            })
            .filter(|choice| validate_input(&choice.input).is_ok())
            .collect()
    }

    fn check(&self, sheets: &[Sheet], calculated: Option<&[CalculatedCells]>) -> ChoiceCheck {
        ChoiceCheck {
            values: self
                .choices(sheets, calculated)
                .into_iter()
                .map(|choice| choice.value.to_ascii_lowercase())
                .collect(),
            allow_blank: self.allow_blank,
        }
    }
}

fn scalar_text(value: &Scalar) -> Option<String> {
    match value {
        Scalar::Number(number) => Some(number.to_string()),
        Scalar::Text(text) if !text.is_empty() => Some(text.to_string()),
        Scalar::Bool(value) => Some(if *value { "TRUE" } else { "FALSE" }.into()),
        Scalar::Text(_) | Scalar::Empty => None,
    }
}

#[derive(Serialize)]
struct ListChoice {
    value: String,
    input: String,
}

impl ListChoice {
    fn text(value: String) -> Self {
        Self {
            input: format!("'{value}"),
            value,
        }
    }
}

struct ChoiceCheck {
    values: HashSet<String>,
    allow_blank: bool,
}

impl ChoiceCheck {
    fn accepts(&self, input: &str) -> bool {
        if input.starts_with('=') {
            return false;
        }
        scalar_text(&evaluate::literal(input)).map_or(self.allow_blank, |text| {
            self.values.contains(&text.to_ascii_lowercase())
        })
    }
}

fn intersection(a: Range, b: Range) -> Option<Range> {
    let start = Address::new(
        a.start.row().max(b.start.row()),
        a.start.col().max(b.start.col()),
    );
    let end = Address::new(a.end.row().min(b.end.row()), a.end.col().min(b.end.col()));
    (start.row() <= end.row() && start.col() <= end.col()).then_some(Range { start, end })
}

fn subtract(outer: Range, cut: Range) -> Vec<Range> {
    let Some(overlap) = intersection(outer, cut) else {
        return vec![outer];
    };
    let mut result = Vec::with_capacity(4);
    let (top, left, bottom, right) = (
        outer.start.row(),
        outer.start.col(),
        outer.end.row(),
        outer.end.col(),
    );
    let (first_row, first_col, last_row, last_col) = (
        overlap.start.row(),
        overlap.start.col(),
        overlap.end.row(),
        overlap.end.col(),
    );
    let mut add = |top, left, bottom, right| {
        result.push(Range {
            start: Address::new(top, left),
            end: Address::new(bottom, right),
        })
    };
    if top < first_row {
        add(top, left, first_row - 1, right);
    }
    if last_row < bottom {
        add(last_row + 1, left, bottom, right);
    }
    if left < first_col {
        add(first_row, left, last_row, first_col - 1);
    }
    if last_col < right {
        add(first_row, last_col + 1, last_row, right);
    }
    result
}

pub(super) fn validate_rules(rules: &[ListRule]) -> Result<(), String> {
    if rules.len() > MAX_RULES {
        return Err(format!(
            "A sheet supports up to {MAX_RULES} list validation ranges"
        ));
    }
    let mut footprint = 0;
    for (index, rule) in rules.iter().enumerate() {
        footprint += rule.range.area();
        if footprint > GRID_MAX_CELLS {
            return Err(format!(
                "List validation ranges cover more than {GRID_MAX_CELLS} cells"
            ));
        }
        rule.validate()?;
        if rules[..index]
            .iter()
            .any(|prior| intersection(prior.range, rule.range).is_some())
        {
            return Err("List validation ranges cannot overlap".into());
        }
    }
    Ok(())
}

pub(super) fn validate_sources(sheets: &[Sheet]) -> Result<(), String> {
    for sheet in sheets {
        for rule in &sheet.list_validation {
            if let Some(source) = &rule.source {
                if !sheets.iter().any(|sheet| sheet.id == source.sheet) {
                    return Err(format!(
                        "Unknown validation source sheet {:?}",
                        source.sheet
                    ));
                }
                if source.sheet == sheet.id && intersection(rule.range, source.range).is_some() {
                    return Err("The list validation source and destination cannot overlap".into());
                }
            }
        }
    }
    Ok(())
}

impl Sheet {
    fn replace_validation(&mut self, range: Range, rule: Option<ListRule>) -> Result<(), String> {
        let mut rules: Vec<_> = self
            .list_validation
            .iter()
            .flat_map(|rule| {
                subtract(rule.range, range)
                    .into_iter()
                    .map(|range| ListRule {
                        range,
                        ..rule.clone()
                    })
            })
            .chain(rule)
            .collect();
        rules.sort_by_key(|rule| rule.range.start);
        validate_rules(&rules)?;
        self.list_validation = rules;
        Ok(())
    }

    pub(super) fn invalid_list_cells(
        &self,
        range: Option<Range>,
        sheets: &[Sheet],
        calculated: Option<&[CalculatedCells]>,
    ) -> Vec<Address> {
        let mut invalid = Vec::new();
        for rule in &self.list_validation {
            let Some(range) =
                range.map_or(Some(rule.range), |filter| intersection(filter, rule.range))
            else {
                continue;
            };
            let check = rule.check(sheets, calculated);
            if rule.allow_blank {
                invalid.extend(self.cells.range(range.start..=range.end).filter_map(
                    |(&address, input)| {
                        (range.contains(address) && !check.accepts(input)).then_some(address)
                    },
                ));
            } else {
                invalid.extend(range.cells().filter(|address| {
                    !check.accepts(
                        self.cells
                            .get(address)
                            .map(String::as_str)
                            .unwrap_or_default(),
                    )
                }));
            }
        }
        invalid.sort_unstable();
        invalid
    }
}

pub(super) struct ListChecks(Vec<(Range, Range, ChoiceCheck)>);

impl ListChecks {
    pub(super) fn require(&self, sheet: &Sheet) -> Result<(), String> {
        for (destination, changed, check) in &self.0 {
            if let Some(address) = changed.cells().find(|address| {
                !check.accepts(
                    sheet
                        .cells
                        .get(address)
                        .map(String::as_str)
                        .unwrap_or_default(),
                )
            }) {
                return Err(format!(
                    "Cell {address} must match the list validation choices for {}",
                    destination.canonical()
                ));
            }
        }
        Ok(())
    }
}

impl Docs {
    pub(super) fn list_checks(
        &mut self,
        index: usize,
        changed: Range,
        recalculations: &mut usize,
    ) -> Result<ListChecks, String> {
        let needs_source = self.sheets[index].list_validation.iter().any(|rule| {
            rule.policy == Policy::Stop
                && rule.source.is_some()
                && intersection(rule.range, changed).is_some()
        });
        let calculated = if needs_source {
            self.calculate_grid_intermediate(recalculations, "Range-backed list validation")?;
            Some(self.calculated_grid()?)
        } else {
            None
        };
        // Capture choices before applying the destination edit, including any pending source edits.
        Ok(ListChecks(
            self.sheets[index]
                .list_validation
                .iter()
                .filter(|rule| rule.policy == Policy::Stop)
                .filter_map(|rule| {
                    intersection(rule.range, changed)
                        .map(|changed| (rule.range, changed, rule.check(&self.sheets, calculated)))
                })
                .collect(),
        ))
    }
}

impl Document {
    pub(crate) fn set_list_validation(&mut self, edit: SetListValidation) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        if let Some(source) = &edit.source {
            docs.sheet_index(&source.sheet)?;
            if source.sheet == edit.sheet && intersection(edit.range, source.range).is_some() {
                return Err("The list validation source and destination cannot overlap".into());
            }
        }
        docs.sheets[index].replace_validation(
            edit.range,
            Some(ListRule {
                range: edit.range,
                values: edit.values,
                source: edit.source,
                allow_blank: edit.allow_blank,
                policy: edit.policy,
            }),
        )
    }

    pub(crate) fn clear_list_validation(&mut self, sheet: &str, range: &str) -> Result<(), String> {
        let range = Range::parse(range)?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        docs.sheets[index].replace_validation(range, None)
    }

    /// Lists saved rules and the cells that violate them, including required blanks.
    pub fn sheet_list_validation(&self, id: &str, range: Option<&str>) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let sheet = &docs.sheets[docs.sheet_index(id)?];
        let range = range.map(Range::parse).transpose()?;
        let rules: Vec<_> = sheet
            .list_validation
            .iter()
            .filter(|rule| range.is_none_or(|range| intersection(range, rule.range).is_some()))
            .collect();
        Ok(json!({
            "sheet": id,
            "rules": rules,
            "invalid": sheet.invalid_list_cells(range, &docs.sheets, docs.calculated_grid().ok()),
        }))
    }

    /// Checks prospective cell input using the same validation as a write.
    pub fn check_list_validation(
        &self,
        id: &str,
        cell: &str,
        input: &str,
    ) -> Result<Value, String> {
        validate_input(input)?;
        let address = Address::parse(cell)?;
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let sheet = &docs.sheets[docs.sheet_index(id)?];
        let rule = sheet
            .list_validation
            .iter()
            .find(|rule| rule.range.contains(address));
        let calculated = if rule.is_some_and(|rule| rule.source.is_some()) {
            Some(docs.calculated_grid()?)
        } else {
            None
        };
        let valid = rule.is_none_or(|rule| rule.check(&docs.sheets, calculated).accepts(input));
        Ok(json!({"sheet":id,"cell":address,"valid":valid,"rule":rule}))
    }

    /// Retrieves the current ordered choices for an active cell.
    pub fn list_validation_choices(&self, id: &str, cell: &str) -> Result<Value, String> {
        let address = Address::parse(cell)?;
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let sheet = &docs.sheets[docs.sheet_index(id)?];
        let rule = sheet
            .list_validation
            .iter()
            .find(|rule| rule.range.contains(address));
        let choices = if let Some(rule) = rule {
            let calculated = if rule.source.is_some() {
                Some(docs.calculated_grid()?)
            } else {
                None
            };
            rule.choices(&docs.sheets, calculated)
        } else {
            Vec::new()
        };
        Ok(json!({"sheet":id,"cell":address,"rule":rule,"choices":choices}))
    }

    /// Summarizes saved list-validation issues for edit responses.
    pub fn list_validation_issues(&self) -> Vec<Value> {
        let Some(docs) = &self.docs else {
            return Vec::new();
        };
        if docs
            .sheets
            .iter()
            .all(|sheet| sheet.list_validation.is_empty())
        {
            return Vec::new();
        }
        let calculated = docs.calculated_grid().ok();
        docs.sheets
            .iter()
            .filter_map(|sheet| {
                let invalid = sheet.invalid_list_cells(None, &docs.sheets, calculated);
                (!invalid.is_empty()).then(|| {
                    json!({
                        "sheet": sheet.id,
                        "count": invalid.len(),
                        "first_cells": &invalid[..invalid.len().min(20)],
                    })
                })
            })
            .collect()
    }
}
