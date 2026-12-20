//! Bounded, typed criteria aggregates over rectangular references.
use std::cmp::Ordering;

use super::{
    Address, Error, Evaluation, Expr, MAX_DEPTH, Operand, Range, Scalar, Sequence, Work, finite,
};
use crate::docs::grid::GRID_MAX_CELLS;

enum Input {
    Cells(usize, Range),
    Spill(Sequence),
}

impl Input {
    fn dimensions(&self) -> (usize, usize) {
        match self {
            Self::Cells(_, range) => (range.area() / range.cols(), range.cols()),
            Self::Spill(sequence) => (sequence.rows as usize, sequence.cols as usize),
        }
    }

    fn read(
        &self,
        evaluation: &mut Evaluation<'_>,
        index: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        match self {
            Self::Cells(sheet, range) => {
                let cells = range.cols();
                let cell = Address::new(
                    range.start.row() + (index / cells) as u32,
                    range.start.col() + (index % cells) as u32,
                );
                evaluation.read_cell((*sheet, cell), depth + 1)
            }
            Self::Spill(sequence) => Ok(sequence.value(index)),
        }
    }
}

impl Evaluation<'_> {
    fn criteria_input(&mut self, expr: &Expr, sheet: usize, depth: usize) -> Result<Input, Error> {
        self.work.pay(1)?;
        if depth >= MAX_DEPTH {
            return Err(Error::Calc);
        }
        match expr {
            Expr::Cell(cell) => Ok(Input::Cells(sheet, Range::new(*cell, *cell))),
            Expr::Range(range) if range.area() <= GRID_MAX_CELLS => Ok(Input::Cells(sheet, *range)),
            Expr::Range(_) => Err(Error::Calc),
            Expr::Qualified(name, child) => {
                let sheet = *self.names.get(name).ok_or(Error::Reference)?;
                self.criteria_input(child, sheet, depth + 1)
            }
            Expr::Spill(_) => match self.expr(expr, sheet, depth + 1)? {
                Operand::Sequence(sequence) => Ok(Input::Spill(sequence)),
                _ => Err(Error::Reference),
            },
            Expr::Error(error) => Err(*error),
            _ => Err(Error::Value),
        }
    }

    pub(super) fn criteria_total(
        &mut self,
        name: &str,
        args: &[Expr],
        sheet: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        let (criteria, total, count) = match name {
            "COUNTIF" if args.len() == 2 => (args, None, true),
            "COUNTIFS" if args.len() >= 2 && args.len().is_multiple_of(2) => (args, None, true),
            "SUMIF" if (2..=3).contains(&args.len()) => (&args[..2], args.get(2), false),
            "SUMIFS" if args.len() >= 3 && !args.len().is_multiple_of(2) => {
                (&args[1..], args.first(), false)
            }
            _ => return Err(Error::Value),
        };
        let mut pairs = Vec::with_capacity(criteria.len() / 2);
        for pair in criteria.chunks_exact(2) {
            let input = self.criteria_input(&pair[0], sheet, depth)?;
            let value = self.expr(&pair[1], sheet, depth);
            let condition = match value {
                Ok(Operand::Scalar(value)) => Criterion::scalar(value, self.work)?,
                Ok(Operand::Sequence(sequence)) if sequence.rows == 1 && sequence.cols == 1 => {
                    Criterion::scalar(sequence.value(0), self.work)?
                }
                Ok(_) => return Err(Error::Value),
                Err(error) if fatal(error) => return Err(error),
                Err(error) => Criterion {
                    comparison: Comparison::Equal,
                    target: Target::Error(error),
                },
            };
            pairs.push((input, condition));
        }
        let (rows, cols) = pairs[0].0.dimensions();
        let total_input = total
            .map(|expr| self.criteria_input(expr, sheet, depth))
            .transpose()?;
        if pairs
            .iter()
            .any(|(input, _)| input.dimensions() != (rows, cols))
            || total_input
                .as_ref()
                .is_some_and(|input| input.dimensions() != (rows, cols))
        {
            return Err(Error::Value);
        }
        let total_input = total_input.as_ref().unwrap_or(&pairs[0].0);
        let area = rows * cols;
        self.work.pay(area.saturating_mul(pairs.len()))?;
        let mut result = 0.0;
        for index in 0..area {
            let mut matched = true;
            // Visit every criterion cell. Circular dependencies must not be
            // hidden by an earlier nonmatching criterion.
            for (input, criterion) in &pairs {
                let value = input.read(self, index, depth);
                matched &= criterion.matches(value, self.work)?;
            }
            if matched {
                if count {
                    result += 1.0;
                } else if let Scalar::Number(number) = total_input.read(self, index, depth)? {
                    result += number;
                }
            }
        }
        finite(result)
    }
}

fn fatal(error: Error) -> bool {
    matches!(error, Error::Calc | Error::Circular)
}

#[derive(Clone, Copy)]
enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl Comparison {
    fn split(text: &str) -> (Self, &str, bool) {
        for (prefix, operator) in [
            ("<>", Self::NotEqual),
            ("<=", Self::LessEqual),
            (">=", Self::GreaterEqual),
            ("=", Self::Equal),
            ("<", Self::Less),
            (">", Self::Greater),
        ] {
            if let Some(body) = text.strip_prefix(prefix) {
                return (operator, body, true);
            }
        }
        (Self::Equal, text, false)
    }

    fn equality(self) -> bool {
        matches!(self, Self::Equal | Self::NotEqual)
    }

    fn matches(self, order: Option<Ordering>) -> bool {
        match self {
            Self::Equal => order == Some(Ordering::Equal),
            Self::NotEqual => order != Some(Ordering::Equal),
            Self::Less => order == Some(Ordering::Less),
            Self::LessEqual => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            Self::Greater => order == Some(Ordering::Greater),
            Self::GreaterEqual => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        }
    }
}

enum Target {
    Number(f64),
    Boolean(bool),
    Error(Error),
    Empty,
    Missing,
    Text(String),
    Wildcard(Vec<Token>),
}

struct Criterion {
    comparison: Comparison,
    target: Target,
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn error_code(text: &str) -> Option<Error> {
    [
        Error::Division,
        Error::Value,
        Error::Reference,
        Error::Name,
        Error::Number,
        Error::Spill,
    ]
    .into_iter()
    .find(|error| text.eq_ignore_ascii_case(error.text()))
}

impl Criterion {
    fn scalar(value: Scalar, work: &mut Work) -> Result<Self, Error> {
        let (comparison, target) = match value {
            // An empty reference used as the criterion is zero, unlike "".
            Scalar::Empty => (Comparison::Equal, Target::Number(0.0)),
            Scalar::Number(number) => (Comparison::Equal, Target::Number(number)),
            Scalar::Bool(flag) => (Comparison::Equal, Target::Boolean(flag)),
            Scalar::Text(text) => {
                work.pay(text.len())?;
                let (operator, body, explicit) = Comparison::split(&text);
                let target = if body.is_empty() {
                    if explicit {
                        Target::Missing
                    } else {
                        Target::Empty
                    }
                } else if let Some(error) = error_code(body) {
                    Target::Error(error)
                } else if let Some(number) = number(body) {
                    Target::Number(number)
                } else if body.eq_ignore_ascii_case("true") {
                    Target::Boolean(true)
                } else if body.eq_ignore_ascii_case("false") {
                    Target::Boolean(false)
                } else if operator.equality() && body.contains(['*', '?', '~']) {
                    Target::Wildcard(tokens(body))
                } else {
                    Target::Text(body.to_lowercase())
                };
                (operator, target)
            }
        };
        Ok(Self { comparison, target })
    }

    fn matches(&self, value: Result<Scalar, Error>, work: &mut Work) -> Result<bool, Error> {
        if let Err(error) = &value
            && fatal(*error)
        {
            return Err(*error);
        }
        let order = match (&self.target, value) {
            (Target::Number(wanted), Ok(Scalar::Number(actual))) => actual.partial_cmp(wanted),
            (Target::Number(wanted), Ok(Scalar::Text(actual))) if self.comparison.equality() => {
                work.pay(actual.len())?;
                number(&actual)
                    .filter(|actual| actual == wanted)
                    .map(|_| Ordering::Equal)
            }
            (Target::Boolean(wanted), Ok(Scalar::Bool(actual))) => Some(actual.cmp(wanted)),
            (Target::Error(wanted), Err(actual))
                if self.comparison.equality() && actual == *wanted =>
            {
                Some(Ordering::Equal)
            }
            (Target::Empty | Target::Missing, Ok(Scalar::Empty)) if self.comparison.equality() => {
                Some(Ordering::Equal)
            }
            (Target::Empty, Ok(Scalar::Text(text))) if text.is_empty() => Some(Ordering::Equal),
            (Target::Missing, Ok(Scalar::Text(text)))
                if !self.comparison.equality() && !text.is_empty() =>
            {
                Some(Ordering::Greater)
            }
            (Target::Text(wanted), Ok(Scalar::Text(actual))) => {
                work.pay(actual.len().saturating_add(wanted.len()))?;
                Some(actual.to_lowercase().cmp(wanted))
            }
            (Target::Wildcard(pattern), Ok(Scalar::Text(actual))) => {
                work.pay(actual.len())?;
                wildcard(pattern, &actual, work)?.then_some(Ordering::Equal)
            }
            _ => None,
        };
        Ok(self.comparison.matches(order))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Many,
    One,
    Literal(char),
}

fn tokens(body: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '*' if out.last() != Some(&Token::Many) => out.push(Token::Many),
            '*' => {}
            '?' => out.push(Token::One),
            '~' => out.extend(
                chars
                    .next()
                    .unwrap_or('~')
                    .to_lowercase()
                    .map(Token::Literal),
            ),
            ch => out.extend(ch.to_lowercase().map(Token::Literal)),
        }
    }
    out
}

fn wildcard(pattern: &[Token], text: &str, work: &mut Work) -> Result<bool, Error> {
    let chars: Vec<_> = text.chars().flat_map(char::to_lowercase).collect();
    let (mut current, mut cursor) = (0, 0);
    let mut previous_star = None;
    while cursor < chars.len() {
        work.pay(1)?;
        match pattern.get(current) {
            Some(Token::Many) => {
                current += 1;
                previous_star = Some((current, cursor));
            }
            Some(Token::One) => {
                cursor += 1;
                current += 1;
            }
            Some(Token::Literal(ch)) if *ch == chars[cursor] => {
                cursor += 1;
                current += 1;
            }
            _ => {
                let Some((resume, consumed)) = previous_star else {
                    return Ok(false);
                };
                cursor = consumed + 1;
                current = resume;
                previous_star = Some((resume, cursor));
            }
        }
    }
    work.pay(pattern.len() - current)?;
    Ok(pattern[current..].iter().all(|token| *token == Token::Many))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, docs::grid::GRID_MAX_INPUT_BYTES};
    use serde_json::{Value, json};

    fn value(sheet: &Value, cell: &str) -> Value {
        let cell = &sheet["cells"][cell];
        cell.get("error").unwrap_or(&cell["value"]).clone()
    }

    #[test]
    fn mixed_criteria_recalculate_and_round_trip_through_xlsx() {
        let mut doc = Document::new(32, 32).unwrap();
        let rows = json!([
            [null, 5, "Active"],
            [0, 6, "Active"],
            [false, 7, "Inactive"],
            ["=\"0\"", "=1/0", "Inactive"],
            ["=\"\"", 8, "Active"],
            ["café", 9, "Active"],
            ["CAFÉ", "=\"900\"", "Active"],
            ["a*b", 11, "Inactive"],
            ["a?b", 12, "Active"],
            ["a~b", 13, "Active"],
            ["=1/0", 14, "Active"],
            [2, 3, "Inactive"],
            ["=\"2\"", 4, "Active"]
        ]);
        let formulas = [
            ("=COUNTIF(A1:A13,\"\")", json!(2)),
            ("=COUNTIF(A1:A13,\"=\")", json!(1)),
            ("=COUNTIF(A1:A13,\"<>\")", json!(12)),
            ("=COUNTIF(A1:A13,0)", json!(2)),
            ("=COUNTIF(A1:A13,\">\"&0)", json!(1)),
            ("=COUNTIF(A1:A13,FALSE)", json!(1)),
            ("=COUNTIF(A1:A13,\"CAFÉ\")", json!(2)),
            ("=COUNTIF(A1:A13,\"a~*b\")", json!(1)),
            ("=COUNTIF(A1:A13,\"a~?b\")", json!(1)),
            ("=COUNTIF(A1:A13,\"a~~b\")", json!(1)),
            ("=COUNTIFS(A1:A13,\"a?b\",C1:C13,\"active\")", json!(2)),
            (
                "=SUMIFS(B1:B13,A1:A13,\"CAFÉ\",C1:C13,\"active\")",
                json!(9),
            ),
            ("=SUMIF(A1:A13,0,B1:B13)", json!("#DIV/0!")),
            ("=SUMIF(A1:A13,\"2\",B1:B13)", json!(7)),
            ("=COUNTIF(A1:A13,1/0)", json!(1)),
            ("=COUNTIF(A1:A13,\"#div/0!\")", json!(1)),
            ("=COUNTIF(A1:A13,Z100)", json!(2)),
            ("=COUNTIFS(A1:A2,0,C1:D1,\"Active\")", json!("#VALUE!")),
            ("=SUMIF(A1:A2,0,B1)", json!("#VALUE!")),
            ("=SUMIFS(B1:B13,A1:A13)", json!("#VALUE!")),
            ("=COUNTIF(A1:A13,SEQUENCE(2))", json!("#VALUE!")),
        ];
        doc.edit(&[
            json!({"op":"add_sheet","id":"main","name":"Summary"}),
            json!({"op":"set_range","sheet":"main","start":"A1","values":rows}),
            json!({"op":"set_range","sheet":"main","start":"E1","values":
                formulas.iter().map(|(formula,_)|[formula]).collect::<Vec<_>>()}),
        ])
        .unwrap();
        for candidate in [
            &doc,
            &Document::from_xlsx(&doc.export_xlsx().unwrap()).unwrap(),
        ] {
            let inspect = candidate.inspect();
            let sheet = &inspect["docs"]["sheets"][0];
            for (i, (formula, wanted)) in formulas.iter().enumerate() {
                let at = format!("E{}", i + 1);
                let actual = value(sheet, &at);
                if let Some(number) = wanted.as_f64() {
                    assert_eq!(actual.as_f64(), Some(number), "{formula}");
                } else {
                    assert_eq!(&actual, wanted, "{formula}");
                }
                assert_eq!(sheet["cells"][&at]["input"], *formula);
            }
        }
        doc.edit(&[json!({"op":"set_cell","sheet":"main","cell":"A2","input":"4"})])
            .unwrap();
        assert_eq!(
            value(&doc.inspect()["docs"]["sheets"][0], "E4").as_f64(),
            Some(1.0)
        );
    }

    #[test]
    fn qualified_spills_and_singletons_keep_cell_errors_and_circular_bounds() {
        let mut doc = Document::new(32, 32).unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"main","name":"Summary"}),
            json!({"op":"add_sheet","id":"details","name":"Other data"}),
            json!({"op":"set_range","sheet":"details","start":"A1","values":[["=SEQUENCE(3)"],[""]]}),
            json!({"op":"set_range","sheet":"main","start":"E1","values":[
                ["=COUNTIF('Other data'!A1#,\">1\")"],
                ["=SUMIFS('Other data'!A1#,'Other data'!A1#,\">1\")"],
                ["=COUNTIF('Other data'!A2,2)"],
                ["=COUNTIFS('Other data'!A2,777,E4,1)"],
                ["=COUNTIF(SEQUENCE(3),\">1\")"],
                ["=COUNTIF('Other data'!A1:A20000,0)"],
            ]}),
        ]).unwrap();
        let inspect = doc.inspect();
        let sheet = &inspect["docs"]["sheets"][0];
        assert_eq!(value(sheet, "E1").as_f64(), Some(2.0));
        assert_eq!(value(sheet, "E2").as_f64(), Some(5.0));
        assert_eq!(value(sheet, "E3").as_f64(), Some(1.0));
        assert_eq!(value(sheet, "E4"), "#CIRC!");
        assert_eq!(value(sheet, "E5"), "#VALUE!");
        assert_eq!(value(sheet, "E6"), "#CALC!");
    }

    #[test]
    fn wildcard_retry_is_charged_to_the_work_budget() {
        let mut work = Work::default();
        let prefix = "a".repeat(2000);
        let pattern = tokens(&format!("*{prefix}b"));
        let text = "a".repeat(GRID_MAX_INPUT_BYTES);
        assert_eq!(wildcard(&pattern, &text, &mut work), Err(Error::Calc));
        assert!(work.exhausted);
    }
}
