//! Conditional formatting projected over calculated cells.
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Address, Cell, Document, Range, Scalar, Sheet, evaluate,
    format::is_rgb,
    formula::{self, Expr, Operator},
};

pub(super) const MAX_RULES: usize = 64;
const MAX_COVERAGE: usize = 65_536;
const MAX_FORMULA_COVERAGE: usize = 2_000_000;
pub(super) const MAX_FORMULA_BYTES: usize = 256;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) comparison: Option<Comparison>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) threshold: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) formula: Option<String>,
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
        match (&self.formula, self.comparison, self.threshold, self.upper) {
            (Some(source), None, None, None) => validate_formula(source, range)?,
            (None, Some(comparison), Some(threshold), upper) => {
                if comparison.needs_upper() != upper.is_some()
                    || !threshold.is_finite()
                    || upper.is_some_and(|end| !end.is_finite() || end < threshold)
                {
                    return Err("highlight comparison requires a finite threshold and an ordered upper bound only for Between comparisons".into());
                }
            }
            _ => return Err("Supply a highlight formula or a comparison and threshold".into()),
        }
        self.colors.validate()
    }
}

fn validate_formula(input: &str, range: Range) -> Result<(), String> {
    let source = input
        .strip_prefix('=')
        .ok_or("highlight formulas must begin with =")?;
    if input.trim() != input
        || input.len() > MAX_FORMULA_BYTES
        || input
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{fffe}' | '\u{ffff}'))
    {
        return Err(format!(
            "highlight formulas must be one line of at most {MAX_FORMULA_BYTES} bytes"
        ));
    }
    fn supported(expr: &Expr) -> bool {
        match expr {
            Expr::Scalar(_) | Expr::Cell(_) => true,
            Expr::Unary(_, arg) => supported(arg),
            Expr::Binary(op, left, right) => {
                *op != Operator::Concat && supported(left) && supported(right)
            }
            Expr::Call(name, args)
                if name == "IF" && (2..=3).contains(&args.len())
                    || name == "IFERROR" && args.len() == 2 =>
            {
                args.iter().all(supported)
            }
            _ => false,
        }
    }
    if !supported(&formula::parse(source)?) {
        return Err("highlight formulas support same-sheet cell references, literals, scalar arithmetic and comparisons, IF and IFERROR".into());
    }
    shifted_formula(input, range.start, range.end)?;
    Ok(())
}

fn shifted_formula(input: &str, anchor: Address, target: Address) -> Result<String, String> {
    formula::translate_references(
        input,
        (target.row() - anchor.row()) as i32,
        (target.col() - anchor.col()) as i32,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddHighlightRule {
    sheet: String,
    rule: Rule,
    #[serde(default)]
    replace_priority: Option<usize>,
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
    require_capacity(sheets, None, None)
}

fn require_capacity(
    sheets: &[Sheet],
    added: Option<&Rule>,
    replaced: Option<(usize, usize)>,
) -> Result<(), String> {
    let mut coverage = 0;
    let mut formula_coverage = 0;
    let rules = sheets.iter().enumerate().flat_map(|(sheet, entry)| {
        entry
            .highlight_rules
            .iter()
            .enumerate()
            .filter_map(move |(index, rule)| (replaced != Some((sheet, index))).then_some(rule))
    });
    for rule in rules.chain(added) {
        let area = Range::parse(&rule.range)?.area();
        coverage += area;
        if coverage > MAX_COVERAGE {
            return Err(format!(
                "highlight rule coverage exceeds {MAX_COVERAGE} cells across the workbook"
            ));
        }
        if let Some(formula) = &rule.formula {
            formula_coverage += area * formula.len();
            if formula_coverage > MAX_FORMULA_COVERAGE {
                return Err("highlight formula coverage exceeds the workbook work limit".into());
            }
        }
    }
    Ok(())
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
) -> Result<BTreeMap<Address, Colors>, String> {
    let mut work = evaluate::Work::default();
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
            let matches = if let Some(formula) = &rule.formula {
                let shifted = shifted_formula(formula, area.start, address)?;
                evaluate::highlight_matches(&shifted[1..], cells, &mut work)?
            } else if let (Some(comparison), Some(threshold)) = (rule.comparison, rule.threshold) {
                let cell = cells.get(&address);
                cell.is_none_or(|cell| cell.error.is_none())
                    && comparison.test(cell.map(|cell| &cell.value), threshold, rule.upper)
            } else {
                false
            };
            if !matches {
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
    Ok(result)
}

impl Document {
    pub(crate) fn add_highlight_rule(&mut self, edit: AddHighlightRule) -> Result<(), String> {
        let AddHighlightRule {
            sheet,
            mut rule,
            replace_priority,
        } = edit;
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
        let index = docs.sheet_index(&sheet)?;
        let replace = replace_priority
            .map(|priority| {
                priority
                    .checked_sub(1)
                    .filter(|&index_in_sheet| {
                        index_in_sheet < docs.sheets[index].highlight_rules.len()
                    })
                    .ok_or("highlight rule priority is invalid")
            })
            .transpose()?;
        require_capacity(
            &docs.sheets,
            Some(&rule),
            replace.map(|priority| (index, priority)),
        )?;
        let rules = &mut docs.sheets[index].highlight_rules;
        if let Some(priority) = replace {
            rules[priority] = rule;
            return Ok(());
        }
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

    /// Reads configured highlight rules in priority order.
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

    #[test]
    fn expression_highlights_shift_anchors_and_refresh_from_calculated_cells() {
        let mut document = Document::new_docs().unwrap();
        document.edit(&[
            json!({"op":"add_sheet","id":"budget","name":"Budget"}),
            json!({"op":"set_range","sheet":"budget","start":"A1","values":[[12,12,0],["due",null,null]]}),
            json!({"op":"add_highlight_rule","sheet":"budget","rule":{
                "range":"B2:C3","formula":"=IF($A2=\"due\",B$1=$A$1,FALSE)",
                "colors":{"fill":"#FF0000"},"stop_if_true":true
            }}),
        ]).unwrap();
        assert_eq!(
            document.sheet_range("budget", "B2:C3").unwrap()["highlights"],
            json!({"B2":{"fill":"#FF0000"}})
        );
        assert!(document.sheet_range("budget", "B2").unwrap()["rows"][0][0].is_null());
        assert!(document.sheet_range("budget", "C2:C3").unwrap()["highlights"].is_null());
        document
            .edit(&[
                json!({"op":"set_cell","sheet":"budget","cell":"A2","input":"paid"}),
                json!({"op":"set_cell","sheet":"budget","cell":"A3","input":"due"}),
                json!({"op":"set_cell","sheet":"budget","cell":"B1","input":"=1/0"}),
                json!({"op":"set_cell","sheet":"budget","cell":"C1","input":"=$A$1"}),
            ])
            .unwrap();
        assert_eq!(
            document.sheet_range("budget", "B2:C3").unwrap()["highlights"],
            json!({"C3":{"fill":"#FF0000"}})
        );
        document
            .edit(&[
                json!({"op":"add_highlight_rule","sheet":"budget","replace_priority":1,
                    "rule":{"range":"B2:C3","formula":"=$A2=\"paid\"","colors":{"fill":"#00FF00"}}
                }),
            ])
            .unwrap();
        assert_eq!(
            document.sheet_highlight_rules("budget", None).unwrap()["rules"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            document.sheet_range("budget", "B2:C3").unwrap()["highlights"],
            json!({"B2":{"fill":"#00FF00"},"C2":{"fill":"#00FF00"}})
        );
    }
}
