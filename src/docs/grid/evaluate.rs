use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{
    Address, Cell, Error, GRID_MAX_CELLS, GRID_MAX_INPUT_BYTES, Range, Scalar, Sheet,
    formula::{self, Expr, Operator},
};

mod criteria;
mod lookup;
mod product;
mod ranges;
pub(super) mod subtotal;

const MAX_WORK: usize = 2_000_000;
const MAX_DEPTH: usize = 128;
const MAX_SPILL_PASSES: usize = 32;

#[derive(Default)]
pub(super) struct Work {
    used: usize,
    exhausted: bool,
}

impl Work {
    fn pay(&mut self, amount: usize) -> Result<(), Error> {
        self.used = self.used.saturating_add(amount);
        if self.used > MAX_WORK {
            self.exhausted = true;
            return Err(Error::Calc);
        }
        Ok(())
    }
}

enum Entry {
    Literal(Scalar),
    Formula(Expr),
}

#[derive(Clone, Debug)]
struct Sequence {
    rows: u32,
    cols: u32,
    start: f64,
    step: f64,
}

impl Sequence {
    fn range(&self, addr: Address) -> Result<Range, Error> {
        let end = addr
            .shifted(self.rows - 1, self.cols - 1)
            .ok_or(Error::Spill)?;
        Ok(Range::new(addr, end))
    }

    fn value(&self, index: usize) -> Scalar {
        Scalar::Number(self.start + self.step * index as f64)
    }
}

#[derive(Clone)]
enum Operand {
    Scalar(Scalar),
    Range(usize, Range),
    Sequence(Sequence),
}

type Site = (usize, Address);

type Outcome = Result<Operand, Error>;

#[derive(Default, PartialEq, Eq)]
struct Spills {
    children: BTreeMap<Site, Site>,
    blocked: BTreeSet<Site>,
}

#[derive(Clone)]
enum Cached {
    Pending,
    Ready(Outcome),
}

struct Evaluation<'a> {
    entries: &'a BTreeMap<Site, Entry>,
    sheets: &'a [Sheet],
    filtered: &'a [BTreeSet<u32>],
    spills: &'a Spills,
    reserved: &'a [Vec<Range>],
    names: &'a HashMap<String, usize>,
    frozen_cycles: &'a mut HashSet<Site>,
    memo: HashMap<Site, Cached>,
    footprints: HashMap<Site, Result<Range, Error>>,
    stack: Vec<Site>,
    via_spill: usize,
    work: &'a mut Work,
    calculated_cells: Option<&'a BTreeMap<Address, Cell>>,
}

impl Evaluation<'_> {
    fn raw(&mut self, addr: Site, depth: usize) -> Outcome {
        self.work.pay(1)?;
        if self.frozen_cycles.contains(&addr) {
            return Err(Error::Circular);
        }
        if let Some(cached) = self.memo.get(&addr) {
            return match cached {
                Cached::Ready(value) => value.clone(),
                Cached::Pending => {
                    if self.via_spill > 0
                        && let Some(index) = self.stack.iter().position(|&active| active == addr)
                    {
                        self.frozen_cycles
                            .extend(self.stack[index..].iter().copied());
                    }
                    Err(Error::Circular)
                }
            };
        }
        let Some(entry) = self.entries.get(&addr) else {
            return Ok(Operand::Scalar(Scalar::Empty));
        };
        if depth >= MAX_DEPTH {
            return Err(Error::Calc);
        }
        self.memo.insert(addr, Cached::Pending);
        self.stack.push(addr);
        let value = match entry {
            Entry::Literal(value) => Ok(Operand::Scalar(value.clone())),
            Entry::Formula(expr) => {
                self.expr(expr, addr.0, depth + 1)
                    .and_then(|value| match value {
                        Operand::Scalar(Scalar::Empty) => Ok(Operand::Scalar(Scalar::Number(0.0))),
                        Operand::Range(..) => Err(Error::Value),
                        _ => Ok(value),
                    })
            }
        };
        self.stack.pop();
        self.memo.insert(addr, Cached::Ready(value.clone()));
        value
    }

    fn potential_range(&mut self, addr: Site, sequence: &Sequence) -> Result<Range, Error> {
        if let Some(result) = self.footprints.get(&addr) {
            return *result;
        }
        let range = sequence.range(addr.1)?;
        self.work.pay(range.area())?;
        let result = if self.reserved[addr.0]
            .iter()
            .any(|&pivot| super::pivot::overlaps(pivot, range))
            || range
                .cells()
                .any(|cell| cell != addr.1 && self.entries.contains_key(&(addr.0, cell)))
        {
            Err(Error::Spill)
        } else {
            Ok(range)
        };
        self.footprints.insert(addr, result);
        result
    }

    fn spill_allowed(&mut self, addr: Site, sequence: &Sequence) -> Result<Range, Error> {
        if self.spills.blocked.contains(&addr) {
            return Err(Error::Spill);
        }
        self.potential_range(addr, sequence)
    }

    fn read_cell(&mut self, addr: Site, depth: usize) -> Result<Scalar, Error> {
        if let Some(cells) = self.calculated_cells {
            return match cells.get(&addr.1) {
                Some(cell) => cell.error.map_or_else(|| Ok(cell.value.clone()), Err),
                None => Ok(Scalar::Empty),
            };
        }
        if self.entries.contains_key(&addr) {
            return match self.raw(addr, depth + 1)? {
                Operand::Scalar(scalar) => Ok(scalar),
                Operand::Sequence(sequence) => {
                    self.spill_allowed(addr, &sequence)?;
                    Ok(sequence.value(0))
                }
                Operand::Range(..) => Err(Error::Value),
            };
        }
        let Some(&anchor) = self.spills.children.get(&addr) else {
            return Ok(Scalar::Empty);
        };
        self.via_spill += 1;
        let outcome = self.raw(anchor, depth + 1);
        self.via_spill -= 1;
        match outcome? {
            Operand::Sequence(sequence) => {
                let range = self.spill_allowed(anchor, &sequence)?;
                if range.contains(addr.1) {
                    let index = (addr.1.row() - anchor.1.row()) as usize * sequence.cols as usize
                        + (addr.1.col() - anchor.1.col()) as usize;
                    Ok(sequence.value(index))
                } else {
                    Ok(Scalar::Empty)
                }
            }
            _ => Ok(Scalar::Empty),
        }
    }

    fn expr(&mut self, expr: &Expr, sheet: usize, depth: usize) -> Outcome {
        self.work.pay(1)?;
        if depth >= MAX_DEPTH {
            return Err(Error::Calc);
        }
        Ok(match expr {
            Expr::Scalar(scalar) => Operand::Scalar(scalar.clone()),
            Expr::Error(error) => return Err(*error),
            Expr::Cell(addr) => Operand::Scalar(self.read_cell((sheet, *addr), depth + 1)?),
            Expr::Range(range) => Operand::Range(sheet, *range),
            Expr::Qualified(name, reference) => {
                let sheet = *self.names.get(name).ok_or(Error::Reference)?;
                return self.expr(reference, sheet, depth + 1);
            }
            Expr::Spill(addr) => {
                let addr = (sheet, *addr);
                let Ok(Operand::Sequence(seq)) = self.raw(addr, depth + 1) else {
                    return Err(Error::Reference);
                };
                if self.spill_allowed(addr, &seq).is_err() {
                    return Err(Error::Reference);
                }
                Operand::Sequence(seq)
            }
            Expr::Unary(op, expr) => {
                let scalar = self.expr(expr, sheet, depth + 1)?.into_scalar()?;
                Operand::Scalar(unary(*op, scalar, self.work)?)
            }
            Expr::Binary(op, left, right) => {
                let left = self.expr(left, sheet, depth + 1)?.into_scalar()?;
                let right = self.expr(right, sheet, depth + 1)?.into_scalar()?;
                Operand::Scalar(binary(*op, left, right, self.work)?)
            }
            Expr::Call(name, args) => return self.call(name, args, sheet, depth + 1),
        })
    }

    fn call(&mut self, name: &str, args: &[Expr], sheet: usize, depth: usize) -> Outcome {
        match name {
            "IF" if (2..=3).contains(&args.len()) => {
                let condition = self.expr(&args[0], sheet, depth)?.into_scalar()?;
                self.work.pay(condition.conversion_cost())?;
                let condition = condition.boolean()?;
                if let Some(choice) = args.get(if condition { 1 } else { 2 }) {
                    self.expr(choice, sheet, depth)
                } else {
                    Ok(Operand::Scalar(Scalar::Bool(false)))
                }
            }
            "IFERROR" if args.len() == 2 => self
                .expr(&args[0], sheet, depth)
                .or_else(|_| self.expr(&args[1], sheet, depth)),
            "SEQUENCE" if (1..=4).contains(&args.len()) => {
                let mut params = [1.0; 4];
                for (param, expr) in params.iter_mut().zip(args) {
                    let scalar = self.expr(expr, sheet, depth)?.into_scalar()?;
                    self.work.pay(scalar.conversion_cost())?;
                    *param = scalar.number()?;
                }
                let [rows, cols, start, step] = params;
                if rows < 0.0 || cols < 0.0 {
                    return Err(Error::Value);
                }
                if rows.floor() == 0.0 || cols.floor() == 0.0 {
                    return Err(Error::Calc);
                }
                if rows.floor() * cols.floor() > GRID_MAX_CELLS as f64 {
                    return Err(Error::Spill);
                }
                let (rows, cols) = (rows as u32, cols as u32);
                if !(start + step * f64::from(rows * cols - 1)).is_finite() {
                    return Err(Error::Number);
                }
                Ok(Operand::Sequence(Sequence {
                    rows,
                    cols,
                    start,
                    step,
                }))
            }
            "XLOOKUP" | "INDEX" | "MATCH" => {
                self.lookup(name, args, sheet, depth).map(Operand::Scalar)
            }
            "COUNTIF" | "COUNTIFS" | "SUMIF" | "SUMIFS" => self
                .criteria_total(name, args, sheet, depth)
                .map(Operand::Scalar),
            "SUBTOTAL" => self.subtotal(args, sheet, depth).map(Operand::Scalar),
            "ISBLANK" if args.len() == 1 => Ok(Operand::Scalar(Scalar::Bool(matches!(
                self.expr(&args[0], sheet, depth)
                    .and_then(Operand::into_scalar),
                Ok(Scalar::Empty)
            )))),
            "ISBLANK" => Err(Error::Value),
            "SUMPRODUCT" => self.sumproduct(args, sheet, depth).map(Operand::Scalar),
            "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT" => self
                .aggregate(name, args, sheet, depth)
                .map(Operand::Scalar),
            "IF" | "IFERROR" | "SEQUENCE" => Err(Error::Value),
            _ => Err(Error::Name),
        }
    }

    fn aggregate(
        &mut self,
        name: &str,
        args: &[Expr],
        sheet: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        let mut accumulator = Aggregate::new(name);
        for arg in args {
            let value = self.expr(arg, sheet, depth);
            match value {
                Ok(Operand::Range(sheet, range)) => {
                    if range.area() > GRID_MAX_CELLS {
                        return Err(Error::Calc);
                    }
                    self.work.pay(range.area())?;
                    for addr in range.cells() {
                        accumulator.record(self.read_cell((sheet, addr), depth + 1), false)?;
                    }
                }
                Ok(Operand::Sequence(sequence)) => {
                    let len = (sequence.rows * sequence.cols) as usize;
                    self.work.pay(len)?;
                    for index in 0..len {
                        accumulator.record(Ok(sequence.value(index)), false)?;
                    }
                }
                Ok(Operand::Scalar(value)) => {
                    let coerce = !is_cell_reference(arg);
                    if coerce {
                        self.work.pay(value.conversion_cost())?;
                    }
                    accumulator.record(Ok(value), coerce)?;
                }
                Err(error) => accumulator.record(Err(error), true)?,
            }
        }
        accumulator.finish()
    }
}

fn is_cell_reference(expr: &Expr) -> bool {
    match expr {
        Expr::Cell(_) => true,
        Expr::Qualified(_, reference) => matches!(**reference, Expr::Cell(_)),
        _ => false,
    }
}

impl Operand {
    fn into_scalar(self) -> Result<Scalar, Error> {
        match self {
            Self::Scalar(scalar) => Ok(scalar),
            Self::Sequence(sequence) => Ok(sequence.value(0)),
            Self::Range(..) => Err(Error::Value),
        }
    }
}

impl Scalar {
    fn conversion_cost(&self) -> usize {
        if let Self::Text(text) = self {
            text.len()
        } else {
            0
        }
    }

    fn number(&self) -> Result<f64, Error> {
        match self {
            Self::Number(number) => Ok(*number),
            Self::Text(text) => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or(Error::Value),
            Self::Bool(flag) => Ok(f64::from(*flag)),
            Self::Empty => Ok(0.0),
        }
    }

    fn boolean(&self) -> Result<bool, Error> {
        match self {
            Self::Text(text) if text.eq_ignore_ascii_case("TRUE") => Ok(true),
            Self::Text(text) if text.eq_ignore_ascii_case("FALSE") => Ok(false),
            _ => self.number().map(|number| number != 0.0),
        }
    }

    fn text(self) -> String {
        match self {
            Self::Text(text) => text.to_string(),
            Self::Number(number) => number.to_string(),
            Self::Bool(flag) => if flag { "TRUE" } else { "FALSE" }.into(),
            Self::Empty => String::new(),
        }
    }
}

fn unary(op: Operator, value: Scalar, work: &mut Work) -> Result<Scalar, Error> {
    work.pay(value.conversion_cost())?;
    let value = value.number()?;
    Ok(Scalar::Number(match op {
        Operator::Add => value,
        Operator::Subtract => -value,
        Operator::Percent => value / 100.0,
        _ => return Err(Error::Value),
    }))
}

fn binary(op: Operator, left: Scalar, right: Scalar, work: &mut Work) -> Result<Scalar, Error> {
    use std::cmp::Ordering;
    work.pay(left.conversion_cost() + right.conversion_cost())?;

    match op {
        Operator::Equal
        | Operator::NotEqual
        | Operator::Less
        | Operator::LessEqual
        | Operator::Greater
        | Operator::GreaterEqual => {
            let order = compare(&left, &right);
            Ok(Scalar::Bool(match op {
                Operator::Equal => order == Ordering::Equal,
                Operator::NotEqual => order != Ordering::Equal,
                Operator::Less => order == Ordering::Less,
                Operator::LessEqual => order != Ordering::Greater,
                Operator::Greater => order == Ordering::Greater,
                Operator::GreaterEqual => order != Ordering::Less,
                _ => unreachable!(),
            }))
        }
        Operator::Concat => {
            let mut left = left.text();
            let right = right.text();
            if left.len() + right.len() > GRID_MAX_INPUT_BYTES {
                return Err(Error::Value);
            }
            work.pay(left.len() + right.len())?;
            left.push_str(&right);
            Ok(Scalar::Text(left.into()))
        }
        _ => {
            let (a, b) = (left.number()?, right.number()?);
            let value = match op {
                Operator::Add => a + b,
                Operator::Subtract => a - b,
                Operator::Multiply => a * b,
                Operator::Divide if b == 0.0 => return Err(Error::Division),
                Operator::Divide => a / b,
                Operator::Power => a.powf(b),
                _ => return Err(Error::Value),
            };
            finite(value)
        }
    }
}

fn compare(left: &Scalar, right: &Scalar) -> std::cmp::Ordering {
    use Scalar::{Bool, Empty, Number, Text};
    use std::cmp::Ordering;

    match (left, right) {
        (Empty, Number(number)) => 0.0_f64.partial_cmp(number).unwrap(),
        (Empty, Text(text)) => "".cmp(text),
        (Empty, Bool(flag)) => false.cmp(flag),
        (Empty, Empty) => Ordering::Equal,
        (_, Empty) => compare(right, left).reverse(),
        (Number(a), Number(b)) => a.partial_cmp(b).unwrap(),
        (Text(a), Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (Bool(a), Bool(b)) => a.cmp(b),
        (Number(_), _) | (Text(_), Bool(_)) => Ordering::Less,
        _ => Ordering::Greater,
    }
}

fn finite(value: f64) -> Result<Scalar, Error> {
    value
        .is_finite()
        .then_some(Scalar::Number(value))
        .ok_or(Error::Number)
}

struct Aggregate<'a> {
    name: &'a str,
    count: usize,
    value: f64,
}

impl<'a> Aggregate<'a> {
    fn new(name: &'a str) -> Self {
        Self {
            name,
            count: 0,
            value: 0.0,
        }
    }

    fn record(&mut self, value: Result<Scalar, Error>, coerce: bool) -> Result<(), Error> {
        let number = match value {
            Ok(Scalar::Number(number)) => number,
            Ok(Scalar::Empty) => return Ok(()),
            Ok(value) if coerce => match value.number() {
                Ok(number) => number,
                Err(_) if self.name == "COUNT" => return Ok(()),
                Err(error) => return Err(error),
            },
            Ok(_) => return Ok(()),
            Err(_) if self.name == "COUNT" => return Ok(()),
            Err(error) => return Err(error),
        };
        self.value = match self.name {
            "COUNT" => 0.0,
            "MIN" if self.count != 0 => self.value.min(number),
            "MAX" if self.count != 0 => self.value.max(number),
            "MIN" | "MAX" => number,
            _ => self.value + number,
        };
        self.count += 1;
        Ok(())
    }

    fn finish(self) -> Result<Scalar, Error> {
        match self.name {
            "COUNT" => Ok(Scalar::Number(self.count as f64)),
            "AVERAGE" if self.count == 0 => Err(Error::Division),
            "AVERAGE" => finite(self.value / self.count as f64),
            _ => finite(self.value),
        }
    }
}

pub(super) fn literal(input: &str) -> Scalar {
    if let Some(text) = input.strip_prefix('\'') {
        return Scalar::Text(text.into());
    }
    inferred_scalar(input).unwrap_or_else(|| Scalar::Text(input.into()))
}

pub(super) fn inferred_scalar(input: &str) -> Option<Scalar> {
    let trimmed = input.trim();
    if let Ok(number) = trimmed.parse::<f64>()
        && number.is_finite()
    {
        return Some(Scalar::Number(number));
    }
    if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
        return Some(Scalar::Bool(trimmed.eq_ignore_ascii_case("true")));
    }
    None
}

fn collect_spills(evaluation: &mut Evaluation<'_>) -> Result<Spills, String> {
    let mut next = Spills::default();
    for &addr in evaluation.entries.keys() {
        let Ok(Operand::Sequence(sequence)) = evaluation.raw(addr, 0) else {
            continue;
        };
        let Ok(range) = evaluation.potential_range(addr, &sequence) else {
            next.blocked.insert(addr);
            continue;
        };
        if range
            .cells()
            .any(|cell| next.children.contains_key(&(addr.0, cell)))
        {
            next.blocked.insert(addr);
            continue;
        }
        if evaluation.entries.len() + next.children.len() + range.area() - 1 > GRID_MAX_CELLS {
            return Err(format!(
                "document exceeds the {GRID_MAX_CELLS} populated and spilled cell limit"
            ));
        }
        for cell in range.cells().filter(|&cell| cell != addr.1) {
            next.children.insert((addr.0, cell), addr);
        }
    }
    Ok(next)
}

/// Reads current calculated cells without adding a formula cell or recalculating its dependencies.
pub(super) fn highlight_matches(
    source: &str,
    cells: &BTreeMap<Address, Cell>,
    work: &mut Work,
) -> Result<bool, String> {
    let expr = formula::parse(source)?;
    let mut frozen_cycles = HashSet::new();
    let mut evaluation = Evaluation {
        entries: &BTreeMap::new(),
        sheets: &[],
        filtered: &[],
        spills: &Spills::default(),
        reserved: &[],
        names: &HashMap::new(),
        frozen_cycles: &mut frozen_cycles,
        memo: HashMap::new(),
        footprints: HashMap::new(),
        stack: Vec::new(),
        via_spill: 0,
        work,
        calculated_cells: Some(cells),
    };
    let result = evaluation.expr(&expr, 0, 0).and_then(Operand::into_scalar);
    if evaluation.work.exhausted {
        return Err("conditional formulas exceed the display work limit".into());
    }
    Ok(match result {
        Ok(Scalar::Bool(value)) => value,
        Ok(Scalar::Number(value)) => value != 0.0,
        _ => false,
    })
}

pub(super) fn calculate(
    sheets: &[Sheet],
    filtered: &[BTreeSet<u32>],
) -> Result<Vec<BTreeMap<Address, Cell>>, String> {
    let mut work = Work::default();
    let mut entries = BTreeMap::new();
    let mut names = HashMap::new();
    for (index, sheet) in sheets.iter().enumerate() {
        names.insert(sheet.name.trim().to_lowercase(), index);
        for (&addr, input) in &sheet.cells {
            let entry = match input.strip_prefix('=') {
                Some(source) => Entry::Formula(
                    formula::parse(source)
                        .map_err(|error| format!("sheet {:?}, {addr}: {error}", sheet.id))?,
                ),
                None => Entry::Literal(literal(input)),
            };
            entries.insert((index, addr), entry);
        }
    }
    let reserved = sheets
        .iter()
        .map(|sheet| {
            sheet
                .pivots
                .iter()
                .map(super::pivot::Pivot::footprint)
                .collect()
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut spills = Spills::default();
    let mut frozen_cycles = HashSet::new();
    for _ in 0..MAX_SPILL_PASSES {
        let mut evaluation = Evaluation {
            entries: &entries,
            sheets,
            filtered,
            spills: &spills,
            reserved: &reserved,
            names: &names,
            frozen_cycles: &mut frozen_cycles,
            memo: HashMap::new(),
            footprints: HashMap::new(),
            stack: Vec::new(),
            via_spill: 0,
            work: &mut work,
            calculated_cells: None,
        };
        let next = collect_spills(&mut evaluation)?;
        if evaluation.work.exhausted {
            return Err("spreadsheet recalculation exceeds the work limit".into());
        }
        if next == spills {
            let mut cells = vec![BTreeMap::new(); sheets.len()];
            for &addr in entries.keys() {
                let input = &sheets[addr.0].cells[&addr.1];
                let mut cell = Cell {
                    input: Some(input.clone()),
                    value: Scalar::Empty,
                    error: None,
                    spill_from: None,
                    spill_range: None,
                };
                match evaluation.raw(addr, 0) {
                    Ok(Operand::Scalar(scalar)) => cell.value = scalar,
                    Ok(Operand::Sequence(sequence)) if !spills.blocked.contains(&addr) => {
                        cell.value = sequence.value(0);
                        cell.spill_range =
                            Some(sequence.range(addr.1).expect("validated spill").canonical());
                    }
                    Ok(Operand::Sequence(_)) => cell.error = Some(Error::Spill),
                    Ok(Operand::Range(..)) => cell.error = Some(Error::Value),
                    Err(error) => cell.error = Some(error),
                }
                cells[addr.0].insert(addr.1, cell);
            }
            for (&addr, &anchor) in &spills.children {
                let value = evaluation.read_cell(addr, 0);
                let (value, error) = match value {
                    Ok(value) => (value, None),
                    Err(error) => (Scalar::Empty, Some(error)),
                };
                cells[addr.0].insert(
                    addr.1,
                    Cell {
                        input: None,
                        value,
                        error,
                        spill_from: Some(anchor.1),
                        spill_range: None,
                    },
                );
            }
            if evaluation.work.exhausted {
                return Err("spreadsheet recalculation exceeds the work limit".into());
            }
            return Ok(cells);
        }
        spills = next;
    }
    Err("spreadsheet spill dependencies did not settle within the recalculation limit".into())
}
