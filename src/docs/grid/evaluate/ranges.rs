//! Bounded rectangular range or established spill used by aggregate functions.
use super::{
    Address, Error, Evaluation, Expr, GRID_MAX_CELLS, MAX_DEPTH, Operand, Range, Scalar, Sequence,
};

pub(super) enum RangeInput {
    Cells(usize, Range),
    Spill(Sequence),
}

impl RangeInput {
    pub(super) fn dimensions(&self) -> (usize, usize) {
        match self {
            Self::Cells(_, range) => (range.area() / range.cols(), range.cols()),
            Self::Spill(sequence) => (sequence.rows as usize, sequence.cols as usize),
        }
    }

    pub(super) fn read(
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
    pub(super) fn range_input(
        &mut self,
        expr: &Expr,
        sheet: usize,
        depth: usize,
    ) -> Result<RangeInput, Error> {
        self.work.pay(1)?;
        if depth >= MAX_DEPTH {
            return Err(Error::Calc);
        }
        match expr {
            Expr::Cell(cell) => Ok(RangeInput::Cells(sheet, Range::new(*cell, *cell))),
            Expr::Range(range) if range.area() <= GRID_MAX_CELLS => {
                Ok(RangeInput::Cells(sheet, *range))
            }
            Expr::Range(_) => Err(Error::Calc),
            Expr::Qualified(name, child) => {
                let sheet = *self.names.get(name).ok_or(Error::Reference)?;
                self.range_input(child, sheet, depth + 1)
            }
            Expr::Spill(_) => match self.expr(expr, sheet, depth + 1)? {
                Operand::Sequence(sequence) => Ok(RangeInput::Spill(sequence)),
                _ => Err(Error::Reference),
            },
            Expr::Error(error) => Err(*error),
            _ => Err(Error::Value),
        }
    }
}
