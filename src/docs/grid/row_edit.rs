use super::{CalculatedCells, Error, Range, Sheet, formula, pivot::overlaps};

pub(super) fn protect_layout(sheet: &Sheet, range: Range, operation: &str) -> Result<(), String> {
    if sheet.xlsx_source_merges {
        return Err(format!(
            "{operation} cannot operate on a sheet imported with merged cells"
        ));
    }
    sheet.require_unreserved_pivot_range(range)?;
    if sheet
        .outline
        .rows
        .range((range.start.row() + 1)..=(range.end.row() + 1))
        .next()
        .is_some()
    {
        return Err(format!(
            "{operation} cannot move data within a worksheet row outline"
        ));
    }
    for table in &sheet.tables {
        if overlaps(range, Range::parse(&table.range)?) {
            return Err(format!("{operation} cannot overlap a table"));
        }
    }
    Ok(())
}

pub(super) fn protect_hidden(
    sheet: &Sheet,
    cells: &CalculatedCells,
    range: Range,
    operation: &str,
) -> Result<(), String> {
    let filtered = sheet.filtered_rows(cells)?;
    if let Some(row) = (range.start.row() + 1..=range.end.row() + 1)
        .find(|row| filtered.contains(row) || sheet.manually_hidden_rows.contains(row))
    {
        return Err(format!(
            "{operation} includes hidden row {row}. Choose a visible range or clear the filter."
        ));
    }
    Ok(())
}

pub(super) fn protect_spills(
    sheet: &Sheet,
    cells: &CalculatedCells,
    range: Range,
    operation: &str,
) -> Result<(), String> {
    for address in range.cells() {
        if cells.get(&address).is_some_and(|cell| {
            cell.spill_from.is_some()
                || cell.spill_range.is_some()
                || cell.error == Some(Error::Spill)
        }) {
            return Err(format!(
                "{operation} cannot include an array spill at {address}"
            ));
        }
        if let Some(expr) = sheet
            .cells
            .get(&address)
            .and_then(|input| input.strip_prefix('='))
            && formula::can_spill(&formula::parse(expr)?)
        {
            return Err(format!(
                "{operation} cannot move an array formula at {address}"
            ));
        }
    }
    Ok(())
}
