use super::{Aggregate, Error, Evaluation, Expr, GRID_MAX_CELLS, Range, Scalar};

pub(in crate::docs::grid) fn mode(code: u32) -> Option<(&'static str, bool)> {
    let include_only_visible = code >= 100;
    let name = match code - if include_only_visible { 100 } else { 0 } {
        1 => "AVERAGE",
        2 => "COUNT",
        4 => "MAX",
        5 => "MIN",
        9 => "SUM",
        _ => return None,
    };
    Some((name, include_only_visible))
}

impl Evaluation<'_> {
    pub(super) fn subtotal(
        &mut self,
        args: &[Expr],
        sheet: usize,
        depth: usize,
    ) -> Result<Scalar, Error> {
        let (code, ranges) = args.split_first().ok_or(Error::Value)?;
        if ranges.is_empty() || ranges.len() > 32 {
            return Err(Error::Value);
        }
        let Scalar::Number(code) = self.expr(code, sheet, depth)?.into_scalar()? else {
            return Err(Error::Value);
        };
        if code.fract() != 0.0 || !(1.0..=109.0).contains(&code) {
            return Err(Error::Value);
        }
        let (name, visible_only) = mode(code as u32).ok_or(Error::Value)?;
        let mut accumulator = Aggregate::new(name);
        for reference in ranges {
            let (source, range) = self.subtotal_reference(reference, sheet)?;
            if range.area() > GRID_MAX_CELLS {
                return Err(Error::Calc);
            }
            self.work.pay(range.area())?;
            for cell in range.cells() {
                let row = cell.row() + 1;
                let hidden = self
                    .filtered
                    .get(source)
                    .is_some_and(|rows| rows.contains(&row))
                    || visible_only
                        && self
                            .sheets
                            .get(source)
                            .is_some_and(|sheet| sheet.manually_hidden_rows.contains(&row));
                if hidden || self.nested_subtotal(source, cell) {
                    continue;
                }
                accumulator.record(self.read_cell((source, cell), depth + 1), false)?;
            }
        }
        accumulator.finish()
    }

    fn subtotal_reference(&self, reference: &Expr, sheet: usize) -> Result<(usize, Range), Error> {
        match reference {
            Expr::Range(range) => Ok((sheet, *range)),
            Expr::Cell(address) => Ok((sheet, Range::new(*address, *address))),
            Expr::Qualified(name, reference) => {
                self.subtotal_reference(reference, *self.names.get(name).ok_or(Error::Reference)?)
            }
            _ => Err(Error::Value),
        }
    }

    fn nested_subtotal(&self, sheet: usize, address: super::Address) -> bool {
        if let Some(super::Entry::Formula(Expr::Call(name, _))) =
            self.entries.get(&(sheet, address))
        {
            return name == "SUBTOTAL";
        }
        // Conditional formulas can read an already calculated worksheet.
        self.calculated_cells.and_then(|cells| cells.get(&address))
            .and_then(|cell| cell.input.as_deref()).and_then(|input| input.strip_prefix('='))
            .is_some_and(|input| matches!(super::formula::parse(input),Ok(Expr::Call(name,_)) if name=="SUBTOTAL"))
    }
}
