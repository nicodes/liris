//! Numeric conditional formatting projected over calculated cells.
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Address, Cell, Document, Range, Scalar, Sheet, format::is_rgb};

pub(super) const MAX_RULES: usize = 64;
const MAX_COVERAGE: usize = 65_536;
const DEFAULT_FILL: &str = "#FFC7CE";
const DEFAULT_COLOR: &str = "#9C0006";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Comparison {
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
    Equal,
    NotEqual,
    Between,
    NotBetween,
}

impl Comparison {
    pub(super) fn needs_upper(self) -> bool {
        matches!(self, Self::Between | Self::NotBetween)
    }

    fn test(self, value: Option<&Scalar>, threshold: f64, upper: Option<f64>) -> bool {
        let compare = |bound: f64| match value {
            Some(Scalar::Number(number)) => number.partial_cmp(&bound),
            Some(Scalar::Text(_) | Scalar::Bool(_)) => Some(Ordering::Greater),
            Some(Scalar::Empty) | None => 0.0_f64.partial_cmp(&bound),
        };
        let Some(first) = compare(threshold) else {
            return false;
        };
        let between =
            || first != Ordering::Less && upper.and_then(compare) != Some(Ordering::Greater);
        match self {
            Self::GreaterThan => first == Ordering::Greater,
            Self::GreaterThanOrEqual => first != Ordering::Less,
            Self::LessThan => first == Ordering::Less,
            Self::LessThanOrEqual => first != Ordering::Greater,
            Self::Equal => first == Ordering::Equal,
            Self::NotEqual => first != Ordering::Equal,
            Self::Between => between(),
            Self::NotBetween => !between(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Colors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) color: Option<String>,
}

impl Colors {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.fill.is_none() && self.color.is_none()
            || [&self.fill, &self.color]
                .into_iter()
                .flatten()
                .any(|color| !is_rgb(color))
        {
            return Err("highlight rules need a fill or text color in #RRGGBB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    pub(super) range: String,
    pub(super) comparison: Comparison,
    pub(super) threshold: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) upper: Option<f64>,
    #[serde(default)]
    pub(super) colors: Colors,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) stop_if_true: bool,
}

impl Rule {
    pub(super) fn validate(&self) -> Result<(), String> {
        let range = Range::parse(&self.range)?;
        if range.canonical() != self.range {
            return Err("stored highlight ranges must use canonical A1 form".into());
        }
        if self.comparison.needs_upper() != self.upper.is_some()
            || !self.threshold.is_finite()
            || self
                .upper
                .is_some_and(|end| !end.is_finite() || end < self.threshold)
        {
            return Err("highlight comparison requires a finite threshold and an ordered upper bound only for Between comparisons".into());
        }
        self.colors.validate()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddHighlightRule {
    sheet: String,
    rule: Rule,
}

pub(super) fn validate_sheets(sheets: &[Sheet]) -> Result<(), String> {
    for sheet in sheets {
        if sheet.highlight_rules.len() > MAX_RULES {
            return Err(format!(
                "a sheet supports at most {MAX_RULES} highlight rules"
            ));
        }
        for rule in &sheet.highlight_rules {
            rule.validate()?;
        }
    }
    require_capacity(sheets, 0)
}

fn require_capacity(sheets: &[Sheet], added: usize) -> Result<(), String> {
    sheets
        .iter()
        .flat_map(|sheet| &sheet.highlight_rules)
        .try_fold(added, |total, rule| {
            let total = total + Range::parse(&rule.range)?.area();
            if total > MAX_COVERAGE {
                return Err(format!(
                    "highlight rule coverage exceeds {MAX_COVERAGE} cells across the workbook"
                ));
            }
            Ok(total)
        })
        .map(|_| ())
}

fn intersection(a: Range, b: Range) -> Option<Range> {
    let top = a.start.row().max(b.start.row());
    let left = a.start.col().max(b.start.col());
    let bottom = a.end.row().min(b.end.row());
    let right = a.end.col().min(b.end.col());
    (top <= bottom && left <= right)
        .then(|| Range::new(Address::new(top, left), Address::new(bottom, right)))
}

pub(super) fn project(
    rules: &[Rule],
    cells: &BTreeMap<Address, Cell>,
    selection: Option<Range>,
) -> BTreeMap<Address, Colors> {
    let mut result = BTreeMap::<Address, Colors>::new();
    let mut stopped = BTreeSet::new();
    for rule in rules {
        let Ok(area) = Range::parse(&rule.range) else {
            continue;
        };
        let target = match selection {
            Some(range) => intersection(area, range),
            None => Some(area),
        };
        for address in target.into_iter().flat_map(Range::cells) {
            if stopped.contains(&address) {
                continue;
            }
            let cell = cells.get(&address);
            if cell.is_some_and(|cell| cell.error.is_some())
                || !rule
                    .comparison
                    .test(cell.map(|cell| &cell.value), rule.threshold, rule.upper)
            {
                continue;
            }
            let colors = result.entry(address).or_default();
            if colors.fill.is_none() {
                colors.fill.clone_from(&rule.colors.fill);
            }
            if colors.color.is_none() {
                colors.color.clone_from(&rule.colors.color);
            }
            if rule.stop_if_true || (colors.fill.is_some() && colors.color.is_some()) {
                stopped.insert(address);
            }
        }
    }
    result
}

impl Document {
    pub(crate) fn add_highlight_rule(&mut self, edit: AddHighlightRule) -> Result<(), String> {
        let AddHighlightRule { sheet, mut rule } = edit;
        let area = Range::parse(&rule.range)?;
        rule.range = area.canonical();
        if rule.colors.fill.is_none() && rule.colors.color.is_none() {
            rule.colors = Colors {
                fill: Some(DEFAULT_FILL.into()),
                color: Some(DEFAULT_COLOR.into()),
            };
        }
        for color in [&mut rule.colors.fill, &mut rule.colors.color]
            .into_iter()
            .flatten()
        {
            color.make_ascii_uppercase();
        }
        rule.validate()?;
        let docs = self.docs_mut()?;
        require_capacity(&docs.sheets, area.area())?;
        let index = docs.sheet_index(&sheet)?;
        let rules = &mut docs.sheets[index].highlight_rules;
        if rules.len() == MAX_RULES {
            return Err(format!(
                "a sheet supports at most {MAX_RULES} highlight rules"
            ));
        }
        rules.insert(0, rule);
        Ok(())
    }

    pub(crate) fn clear_highlight_rules(&mut self, sheet: &str, range: &str) -> Result<(), String> {
        let selected = Range::parse(range)?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(sheet)?;
        docs.sheets[index].highlight_rules.retain(|rule| {
            Range::parse(&rule.range).is_ok_and(|area| intersection(area, selected).is_none())
        });
        Ok(())
    }

    /// Reads configured numeric highlight rules in priority order.
    pub fn sheet_highlight_rules(&self, sheet: &str, range: Option<&str>) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("document has no Docs sheets")?;
        let index = docs.sheet_index(sheet)?;
        let selection = range.map(Range::parse).transpose()?;
        let rules = docs.sheets[index]
            .highlight_rules
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                let area = Range::parse(&rule.range).ok()?;
                selection
                    .is_none_or(|range| intersection(range, area).is_some())
                    .then_some(json!({
                        "priority":index + 1, "rule":rule,
                    }))
            })
            .collect::<Vec<_>>();
        Ok(json!({"sheet":sheet,"range":selection.map(Range::canonical),"rules":rules}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_uses_numeric_calculations_and_preserves_literals_and_styles() {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"table","name":"Numbers"}),
            json!({"op":"set_range","sheet":"table","start":"A1","values":[[3],[5],["=A2+1"],["'9"],[true],["=1/0"]]}),
            json!({"op":"format_range","sheet":"table","range":"A3","fill":"#0000FF","bold":true}),
            json!({"op":"add_highlight_rule","sheet":"table","rule":{"range":"A1:A7","comparison":"greater_than","threshold":5}}),
            json!({"op":"add_highlight_rule","sheet":"table","rule":{"range":"A1:A3","comparison":"between","threshold":5,"upper":6,"colors":{"color":"#112233"}}}),
        ]).unwrap();
        let view = doc.sheet_range("table", "A1:A7").unwrap();
        assert_eq!(
            view["highlights"],
            json!({
                "A2":{"color":"#112233"},
                "A3":{"color":"#112233","fill":"#FFC7CE"},
                "A4":{"color":"#9C0006","fill":"#FFC7CE"},
                "A5":{"color":"#9C0006","fill":"#FFC7CE"}
            })
        );
        assert_eq!(view["styles"]["A3"]["fill"], "#0000FF");
        assert_eq!(view["rows"][2][0]["input"], "=A2+1");
        let rules = doc.sheet_highlight_rules("table", Some("A3")).unwrap();
        assert_eq!(rules["rules"][1]["priority"], 2);
        doc.edit(&[json!({"op":"set_cell","sheet":"table","cell":"A2","input":"2"})])
            .unwrap();
        let updated = doc.sheet_range("table", "A1:A7").unwrap();
        assert!(updated["highlights"].get("A3").is_none());
        assert!(updated["highlights"].get("A4").is_some());
        doc.edit(&[json!({"op":"clear_highlight_rules","sheet":"table","range":"A7"})])
            .unwrap();
        assert_eq!(
            doc.sheet_highlight_rules("table", None).unwrap()["rules"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            doc.sheet_range("table", "A3").unwrap()["styles"]["A3"]["fill"],
            "#0000FF"
        );
    }
}
