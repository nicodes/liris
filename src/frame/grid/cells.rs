use std::ops::Range;

use super::{Child, charge};

#[derive(Clone, Copy, Default)]
pub(super) struct Cell {
    pub(super) start: [usize; 2],
    span: [usize; 2],
}

impl Cell {
    pub(super) fn tracks(self, axis: usize) -> Range<usize> {
        self.start[axis]..self.start[axis] + self.span[axis]
    }

    fn mask(self) -> u128 {
        (u128::MAX >> (128 - self.span[0])) << self.start[0]
    }

    fn free(self, occupied: &[u128], work: &mut usize) -> Result<bool, String> {
        charge(work, self.span[1])?;
        let mask = self.mask();
        Ok(self
            .tracks(1)
            .all(|row| occupied.get(row).is_none_or(|bits| bits & mask == 0)))
    }

    fn reserve(self, occupied: &mut Vec<u128>, work: &mut usize) -> Result<(), String> {
        let rows = self.tracks(1);
        charge(work, self.span[1] + rows.end.saturating_sub(occupied.len()))?;
        if rows.end > occupied.len() {
            occupied.resize(rows.end, 0);
        }
        let mask = self.mask();
        for row in rows {
            occupied[row] |= mask;
        }
        Ok(())
    }
}

pub(super) fn place(
    children: &[Child],
    columns: usize,
    work: &mut usize,
) -> Result<(Vec<Cell>, usize), String> {
    charge(work, children.len())?;
    let mut cells = vec![Cell::default(); children.len()];
    let mut occupied = Vec::new();
    let mut cursor = [0, 0];
    for reserve_anchors in [true, false] {
        for (child, cell) in children.iter().zip(&mut cells) {
            let rule = child.rule;
            let span = [
                usize::from(rule.column_span.unwrap_or(1)).min(columns),
                usize::from(rule.row_span.unwrap_or(1)),
            ];
            let last_column = columns - span[0];
            let column = rule
                .column
                .map(|column| usize::from(column).min(last_column));
            let row = rule.row.map(usize::from);
            if reserve_anchors != (column.is_some() && row.is_some()) {
                continue;
            }
            let start = match (column, row) {
                (Some(column), Some(row)) => [column, row],
                (Some(column), None) => {
                    let mut row = 0;
                    while !(Cell {
                        start: [column, row],
                        span,
                    })
                    .free(&occupied, work)?
                    {
                        row += 1;
                    }
                    [column, row]
                }
                (None, Some(row)) => {
                    let mut chosen = 0;
                    for column in 0..=last_column {
                        if (Cell {
                            start: [column, row],
                            span,
                        })
                        .free(&occupied, work)?
                        {
                            chosen = column;
                            break;
                        }
                    }
                    [chosen, row]
                }
                (None, None) => {
                    loop {
                        if cursor[0] > last_column {
                            cursor = [0, cursor[1] + 1];
                        }
                        if (Cell {
                            start: cursor,
                            span,
                        })
                        .free(&occupied, work)?
                        {
                            break;
                        }
                        cursor[0] += 1;
                    }
                    let start = cursor;
                    cursor[0] += span[0];
                    start
                }
            };
            *cell = Cell { start, span };
            cell.reserve(&mut occupied, work)?;
        }
    }
    Ok((cells, occupied.len()))
}
