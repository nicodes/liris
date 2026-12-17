use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Value, json};

use super::{Address, Document, GRID_MAX_CELLS, Range, Scalar, Sheet, evaluate, validate_input};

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
    pub(super) values: Vec<String>,
    pub(super) allow_blank: bool,
    pub(super) policy: Policy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetListValidation {
    sheet: String,
    #[serde(deserialize_with = "deserialize_range")]
    range: Range,
    values: Vec<String>,
    #[serde(default = "allow_blank")]
    allow_blank: bool,
    #[serde(default)]
    policy: Policy,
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
        let mut distinct = HashSet::new();
        if self.values.is_empty()
            || self.values.len() > MAX_VALUES
            || self.values.iter().any(|value| {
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
        let size = self
            .values
            .iter()
            .map(|value| value.encode_utf16().count())
            .sum::<usize>()
            + self.values.len()
            - 1;
        if size > MAX_LIST_LENGTH {
            return Err(format!(
                "List choices and separators exceed {MAX_LIST_LENGTH} UTF-16 units"
            ));
        }
        Ok(())
    }

    fn accepts(&self, input: &str) -> bool {
        if input.is_empty() {
            return self.allow_blank;
        }
        if input.starts_with('=') {
            return false;
        }
        let matches = |text: &str| {
            self.values
                .iter()
                .any(|value| value.eq_ignore_ascii_case(text))
        };
        match evaluate::literal(input) {
            Scalar::Number(value) => matches(&value.to_string()),
            Scalar::Text(value) if value.is_empty() => self.allow_blank,
            Scalar::Text(value) => matches(&value),
            Scalar::Bool(value) => matches(if value { "TRUE" } else { "FALSE" }),
            Scalar::Empty => self.allow_blank,
        }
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

    pub(super) fn invalid_list_cells(&self, range: Option<Range>) -> Vec<Address> {
        let mut invalid = Vec::new();
        for rule in &self.list_validation {
            let Some(range) =
                range.map_or(Some(rule.range), |filter| intersection(filter, rule.range))
            else {
                continue;
            };
            if rule.allow_blank {
                invalid.extend(self.cells.range(range.start..=range.end).filter_map(
                    |(&address, input)| {
                        (range.contains(address) && !rule.accepts(input)).then_some(address)
                    },
                ));
            } else {
                invalid.extend(range.cells().filter(|address| {
                    !rule.accepts(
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

    pub(super) fn require_list_inputs(&self, changed: Range) -> Result<(), String> {
        for rule in self
            .list_validation
            .iter()
            .filter(|rule| rule.policy == Policy::Stop)
        {
            let Some(range) = intersection(changed, rule.range) else {
                continue;
            };
            if let Some(address) = range.cells().find(|address| {
                !rule.accepts(
                    self.cells
                        .get(address)
                        .map(String::as_str)
                        .unwrap_or_default(),
                )
            }) {
                return Err(format!(
                    "Cell {address} must match the list validation choices for {}",
                    rule.range.canonical()
                ));
            }
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn set_list_validation(&mut self, edit: SetListValidation) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        docs.sheets[index].replace_validation(
            edit.range,
            Some(ListRule {
                range: edit.range,
                values: edit.values,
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
            "invalid": sheet.invalid_list_cells(range),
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
        let valid = rule.is_none_or(|rule| rule.accepts(input));
        Ok(json!({"sheet":id,"cell":address,"valid":valid,"rule":rule}))
    }

    /// Summarizes saved list-validation issues for edit responses.
    pub fn list_validation_issues(&self) -> Vec<Value> {
        self.docs
            .iter()
            .flat_map(|docs| &docs.sheets)
            .filter_map(|sheet| {
                let invalid = sheet.invalid_list_cells(None);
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
