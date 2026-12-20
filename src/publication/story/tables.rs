use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{typography::StoryAlign, valid_hex_paint};

use super::{Story, StoryBook, key, label};

pub(in crate::publication) const MAX_TABLES: usize = 24;
pub(in crate::publication) const MAX_ROWS: usize = 128;
pub(in crate::publication) const MAX_COLUMNS: usize = 24;
pub(in crate::publication) const MAX_CELLS: usize = 4096;
pub(in crate::publication) const MAX_CELL_CHARS: usize = 1024;
const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::publication) struct Table {
    pub(in crate::publication) id: String,
    pub(in crate::publication) story: String,
    pub(in crate::publication) name: String,
    pub(in crate::publication) anchor: usize,
    pub(in crate::publication) header_rows: usize,
    pub(in crate::publication) repeat_header: bool,
    pub(in crate::publication) column_widths_mm: Vec<f64>,
    pub(in crate::publication) rows: Vec<Row>,
    pub(in crate::publication) style: GridStyle,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::publication) merges: Vec<CellRange>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::publication) struct Row {
    pub(in crate::publication) height_mm: f64,
    pub(in crate::publication) exact: bool,
    pub(in crate::publication) cells: Vec<Cell>,
}

impl Row {
    fn blank(columns: usize) -> Self {
        Self {
            height_mm: 8.0,
            exact: false,
            cells: vec![Cell::default(); columns],
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::publication) struct Cell {
    pub(in crate::publication) text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::publication) fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::publication) text_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::publication) align: Option<StoryAlign>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::publication) struct GridStyle {
    pub(in crate::publication) header_fill: String,
    pub(in crate::publication) header_text: String,
    pub(in crate::publication) body_fill: String,
    pub(in crate::publication) alternate_fill: String,
    pub(in crate::publication) border: String,
    pub(in crate::publication) border_mm: f64,
    pub(in crate::publication) padding_mm: f64,
}

impl Default for GridStyle {
    fn default() -> Self {
        Self {
            header_fill: "#29445a".into(),
            header_text: "#ffffff".into(),
            body_fill: "#ffffff".into(),
            alternate_fill: "#edf3f7".into(),
            border: "#8ca1b0".into(),
            border_mm: 0.25,
            padding_mm: 1.2,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::publication) struct CellRange {
    pub(in crate::publication) from: [usize; 2],
    pub(in crate::publication) to: [usize; 2],
}

impl CellRange {
    pub(in crate::publication) fn contains(self, [row, column]: [usize; 2]) -> bool {
        (self.from[0]..=self.to[0]).contains(&row) && (self.from[1]..=self.to[1]).contains(&column)
    }

    fn intersects(self, other: Self) -> bool {
        (0..2).all(|axis| self.from[axis] <= other.to[axis] && other.from[axis] <= self.to[axis])
    }

    fn valid(self, rows: usize, columns: usize, headers: usize) -> bool {
        let end = [rows, columns];
        self.from != self.to
            && (0..2).all(|axis| {
                self.from[axis] > 0
                    && self.from[axis] <= self.to[axis]
                    && self.to[axis] <= end[axis]
            })
            && (self.from[0] > headers || self.to[0] <= headers)
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StylePatch {
    header_fill: Option<String>,
    header_text: Option<String>,
    body_fill: Option<String>,
    alternate_fill: Option<String>,
    border: Option<String>,
    border_mm: Option<f64>,
    padding_mm: Option<f64>,
}

impl StylePatch {
    fn apply(self, style: &mut GridStyle) {
        for (candidate, setting) in [
            (self.header_fill, &mut style.header_fill),
            (self.header_text, &mut style.header_text),
            (self.body_fill, &mut style.body_fill),
            (self.alternate_fill, &mut style.alternate_fill),
            (self.border, &mut style.border),
        ] {
            if let Some(value) = candidate {
                *setting = value;
            }
        }
        if let Some(value) = self.border_mm {
            style.border_mm = value;
        }
        if let Some(value) = self.padding_mm {
            style.padding_mm = value;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CellPatch {
    row: usize,
    column: usize,
    text: Option<String>,
    fill: Option<String>,
    text_color: Option<String>,
    align: Option<StoryAlign>,
    #[serde(default)]
    inherit_align: bool,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TableEdit {
    Add {
        id: String,
        story: String,
        name: String,
        rows: usize,
        columns: usize,
        width_mm: f64,
        anchor: Option<usize>,
        #[serde(default)]
        header_rows: usize,
    },
    Change {
        id: String,
        name: Option<String>,
        anchor: Option<usize>,
        header_rows: Option<usize>,
        repeat_header: Option<bool>,
        #[serde(default)]
        style: StylePatch,
    },
    SetCells {
        id: String,
        cells: Vec<CellPatch>,
    },
    SetRow {
        id: String,
        row: usize,
        height_mm: f64,
        exact: Option<bool>,
    },
    SetColumn {
        id: String,
        column: usize,
        width_mm: f64,
    },
    InsertRow {
        id: String,
        at: usize,
    },
    RemoveRow {
        id: String,
        row: usize,
    },
    InsertColumn {
        id: String,
        at: usize,
        width_mm: f64,
    },
    RemoveColumn {
        id: String,
        column: usize,
    },
    Merge {
        id: String,
        from: [usize; 2],
        to: [usize; 2],
    },
    Split {
        id: String,
        row: usize,
        column: usize,
    },
    Remove {
        id: String,
    },
}

impl TableEdit {
    fn id(&self) -> &str {
        match self {
            Self::Add { id, .. }
            | Self::Change { id, .. }
            | Self::SetCells { id, .. }
            | Self::SetRow { id, .. }
            | Self::SetColumn { id, .. }
            | Self::InsertRow { id, .. }
            | Self::RemoveRow { id, .. }
            | Self::InsertColumn { id, .. }
            | Self::RemoveColumn { id, .. }
            | Self::Merge { id, .. }
            | Self::Split { id, .. }
            | Self::Remove { id } => id,
        }
    }
}

fn dimension(value: f64) -> bool {
    (1.0..=420.0).contains(&value)
}

fn counts(rows: usize, columns: usize) -> Result<(), String> {
    if !(1..=MAX_ROWS).contains(&rows) || !(1..=MAX_COLUMNS).contains(&columns) {
        return Err(format!(
            "a publication table requires 1–{MAX_ROWS} rows and 1–{MAX_COLUMNS} columns"
        ));
    }
    Ok(())
}

fn text_ok(text: &str) -> bool {
    text.chars().count() <= MAX_CELL_CHARS
        && !text
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
}

fn paint_ok(paint: &str) -> bool {
    paint == "none" || valid_hex_paint(paint)
}

fn ordinal(one: usize, count: usize, kind: &str) -> Result<usize, String> {
    if !(1..=count).contains(&one) {
        return Err(format!("table {kind} must be from 1 through {count}"));
    }
    Ok(one - 1)
}

pub(super) fn text_anchor(text: &str, index: usize) -> Option<usize> {
    if index == 0 {
        return Some(0);
    }
    let (offset, previous) = text.char_indices().nth(index - 1)?;
    let byte = offset + previous.len_utf8();
    (previous == '\n' || byte == text.len()).then_some(byte)
}

impl Table {
    pub(in crate::publication) fn range_at(&self, row: usize, column: usize) -> CellRange {
        let address = [row, column];
        self.merges
            .iter()
            .find(|range| range.contains(address))
            .copied()
            .unwrap_or(CellRange {
                from: address,
                to: address,
            })
    }

    pub(super) fn group_end(&self, row: usize) -> usize {
        let mut end = row;
        for range in &self.merges {
            if range.from[0] <= end && range.to[0] > end {
                end = range.to[0];
            }
        }
        end
    }

    fn validate(&self, story: &Story) -> Result<(), String> {
        key(&self.id)?;
        label(&self.name)?;
        counts(self.rows.len(), self.column_widths_mm.len())?;
        if self.header_rows >= self.rows.len() {
            return Err("a publication table needs at least one body row".into());
        }
        if text_anchor(&story.text, self.anchor).is_none() {
            return Err(
                "table anchor must be the manuscript start, end, or a paragraph boundary".into(),
            );
        }
        if !self.column_widths_mm.iter().copied().all(dimension)
            || self.column_widths_mm.iter().sum::<f64>() > 420.0 + 1e-7
            || self.rows.iter().any(|row| {
                !dimension(row.height_mm) || row.cells.len() != self.column_widths_mm.len()
            })
            || !(0.0..=5.0).contains(&self.style.border_mm)
            || !(0.0..=20.0).contains(&self.style.padding_mm)
        {
            return Err("invalid table dimensions or spacing".into());
        }
        if ![
            &self.style.header_fill,
            &self.style.body_fill,
            &self.style.alternate_fill,
            &self.style.border,
        ]
        .into_iter()
        .all(|paint| paint_ok(paint))
            || !valid_hex_paint(&self.style.header_text)
        {
            return Err(
                "invalid table paint; use a hex color or none for fills and borders".into(),
            );
        }
        for row in &self.rows {
            for cell in &row.cells {
                if !text_ok(&cell.text) {
                    return Err(format!(
                        "table cell text must be at most {MAX_CELL_CHARS} characters using LF or tab"
                    ));
                }
                if !cell.fill.as_deref().is_none_or(paint_ok)
                    || !cell.text_color.as_deref().is_none_or(valid_hex_paint)
                {
                    return Err("invalid table cell paint".into());
                }
            }
        }
        if self.merges.len() > self.rows.len() * self.column_widths_mm.len() / 2 {
            return Err("table has more merges than its grid can hold".into());
        }
        if self
            .merges
            .windows(2)
            .any(|pair| pair[0].from > pair[1].from)
        {
            return Err("table merges are not in row order".into());
        }
        for (index, range) in self.merges.iter().enumerate() {
            if !range.valid(
                self.rows.len(),
                self.column_widths_mm.len(),
                self.header_rows,
            ) || self.merges[..index]
                .iter()
                .any(|previous| previous.intersects(*range))
            {
                return Err(
                    "table merges must stay within one section and avoid overlapping cells".into(),
                );
            }
        }
        Ok(())
    }

    fn resize_merges(&mut self, axis: usize, at: usize, insert: bool) -> Result<(), String> {
        if self.merges.iter().any(|range| {
            let start = range.from[axis] + usize::from(insert);
            (start..=range.to[axis]).contains(&at)
        }) {
            return Err(
                "split the affected table merges before editing the row or column structure".into(),
            );
        }
        for range in &mut self.merges {
            if at <= range.from[axis] {
                if insert {
                    range.from[axis] += 1;
                    range.to[axis] += 1;
                } else {
                    range.from[axis] -= 1;
                    range.to[axis] -= 1;
                }
            }
        }
        Ok(())
    }

    fn set_cells(&mut self, edits: Vec<CellPatch>) -> Result<(), String> {
        if edits.is_empty() || edits.len() > MAX_CELLS {
            return Err(format!("provide 1–{MAX_CELLS} table cell updates"));
        }
        let mut seen = BTreeSet::new();
        for patch in edits {
            let row = ordinal(patch.row, self.rows.len(), "row")?;
            let column = ordinal(patch.column, self.column_widths_mm.len(), "column")?;
            if !seen.insert((row, column)) {
                return Err("duplicate table cell in this edit".into());
            }
            if self.range_at(patch.row, patch.column).from != [patch.row, patch.column] {
                return Err("split the merged cell before editing a covered cell".into());
            }
            let cell = &mut self.rows[row].cells[column];
            if let Some(text) = patch.text {
                cell.text = text;
            }
            if let Some(fill) = patch.fill {
                cell.fill = (fill != "inherit").then_some(fill);
            }
            if let Some(color) = patch.text_color {
                cell.text_color = (color != "inherit").then_some(color);
            }
            if let Some(align) = patch.align {
                if patch.inherit_align {
                    return Err("choose an explicit or inherited table cell alignment".into());
                }
                cell.align = Some(align);
            } else if patch.inherit_align {
                cell.align = None;
            }
        }
        Ok(())
    }

    fn apply(&mut self, edit: TableEdit) -> Result<(), String> {
        match edit {
            TableEdit::Change {
                name,
                anchor,
                header_rows,
                repeat_header,
                style,
                ..
            } => {
                if let Some(name) = name {
                    self.name = name;
                }
                if let Some(anchor) = anchor {
                    self.anchor = anchor;
                }
                if let Some(rows) = header_rows {
                    self.header_rows = rows;
                }
                if let Some(repeat) = repeat_header {
                    self.repeat_header = repeat;
                }
                style.apply(&mut self.style);
            }
            TableEdit::SetCells { cells, .. } => self.set_cells(cells)?,
            TableEdit::SetRow {
                row,
                height_mm,
                exact,
                ..
            } => {
                let index = ordinal(row, self.rows.len(), "row")?;
                self.rows[index].height_mm = height_mm;
                if let Some(exact) = exact {
                    self.rows[index].exact = exact;
                }
            }
            TableEdit::SetColumn {
                column, width_mm, ..
            } => {
                let index = ordinal(column, self.column_widths_mm.len(), "column")?;
                self.column_widths_mm[index] = width_mm;
            }
            TableEdit::InsertRow { at, .. } => {
                counts(self.rows.len() + 1, self.column_widths_mm.len())?;
                let index = ordinal(at, self.rows.len() + 1, "row insertion position")?;
                self.resize_merges(0, at, true)?;
                self.rows
                    .insert(index, Row::blank(self.column_widths_mm.len()));
                self.header_rows += usize::from(at <= self.header_rows);
            }
            TableEdit::RemoveRow { row, .. } => {
                counts(self.rows.len() - 1, self.column_widths_mm.len())?;
                let index = ordinal(row, self.rows.len(), "row")?;
                self.resize_merges(0, row, false)?;
                self.rows.remove(index);
                self.header_rows -= usize::from(row <= self.header_rows);
            }
            TableEdit::InsertColumn { at, width_mm, .. } => {
                counts(self.rows.len(), self.column_widths_mm.len() + 1)?;
                let index = ordinal(
                    at,
                    self.column_widths_mm.len() + 1,
                    "column insertion position",
                )?;
                self.resize_merges(1, at, true)?;
                self.column_widths_mm.insert(index, width_mm);
                for row in &mut self.rows {
                    row.cells.insert(index, Cell::default());
                }
            }
            TableEdit::RemoveColumn { column, .. } => {
                counts(self.rows.len(), self.column_widths_mm.len() - 1)?;
                let index = ordinal(column, self.column_widths_mm.len(), "column")?;
                self.resize_merges(1, column, false)?;
                self.column_widths_mm.remove(index);
                for row in &mut self.rows {
                    row.cells.remove(index);
                }
            }
            TableEdit::Merge { from, to, .. } => {
                self.merges.push(CellRange { from, to });
                self.merges.sort_by_key(|range| range.from);
            }
            TableEdit::Split { row, column, .. } => {
                let index = self
                    .merges
                    .iter()
                    .position(|range| range.contains([row, column]))
                    .ok_or("the table cell is not merged")?;
                self.merges.remove(index);
            }
            TableEdit::Add { .. } | TableEdit::Remove { .. } => unreachable!(),
        }
        Ok(())
    }
}

pub(super) fn edit(book: &mut StoryBook, change: TableEdit) -> Result<(), String> {
    if let TableEdit::Add {
        id,
        story,
        name,
        rows,
        columns,
        width_mm,
        anchor,
        header_rows,
    } = change
    {
        counts(rows, columns)?;
        if !dimension(width_mm)
            || book.tables.len() >= MAX_TABLES
            || book.tables.iter().any(|table| table.id == id)
        {
            return Err("invalid table width, duplicate table ID, or table limit exceeded".into());
        }
        let source = &book.stories[book.story_index(&story)?];
        book.tables.push(Table {
            id,
            story,
            name,
            anchor: anchor.unwrap_or_else(|| source.text.chars().count()),
            header_rows,
            repeat_header: true,
            column_widths_mm: vec![width_mm / columns as f64; columns],
            rows: vec![Row::blank(columns); rows],
            style: GridStyle::default(),
            merges: Vec::new(),
        });
    } else {
        let index = book
            .tables
            .iter()
            .position(|table| table.id == change.id())
            .ok_or_else(|| format!("unknown publication table {:?}", change.id()))?;
        if matches!(change, TableEdit::Remove { .. }) {
            book.tables.remove(index);
        } else {
            book.tables[index].apply(change)?;
        }
    }
    Ok(())
}

pub(super) fn validate(book: &StoryBook) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    let mut cells = 0;
    let mut bytes = 0;
    for table in &book.tables {
        let story = &book.stories[book.story_index(&table.story)?];
        table.validate(story)?;
        if !ids.insert(table.id.as_str()) {
            return Err("duplicate publication table ID".into());
        }
        cells += table.rows.len() * table.column_widths_mm.len();
        bytes += table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .map(|cell| cell.text.len())
            .sum::<usize>();
    }
    if book.tables.len() > MAX_TABLES || cells > MAX_CELLS || bytes > MAX_TEXT_BYTES {
        return Err(
            "publication table count, cell count or text size exceeds the supported limits".into(),
        );
    }
    Ok(())
}

pub(super) fn remap_anchors(
    tables: &mut [Table],
    story: &str,
    old: &str,
    new: &str,
) -> Result<(), String> {
    if old == new || !tables.iter().any(|table| table.story == story) {
        return Ok(());
    }
    let old_len = old.chars().count();
    let new_len = new.chars().count();
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old
        .chars()
        .rev()
        .take(old_len - prefix)
        .zip(new.chars().rev().take(new_len - prefix))
        .take_while(|(a, b)| a == b)
        .count();
    for table in tables.iter_mut().filter(|table| table.story == story) {
        let anchor = table.anchor;
        let next = if anchor == 0 {
            0
        } else if anchor == old_len {
            new_len
        } else if anchor <= prefix {
            anchor
        } else if anchor >= old_len - suffix {
            new_len - (old_len - anchor)
        } else {
            return Err(format!(
                "edit crosses table {:?} anchor; move the table to a retained paragraph boundary first",
                table.id
            ));
        };
        if text_anchor(new, next).is_none() {
            return Err(format!(
                "edit would remove table {:?} paragraph boundary; move the table first",
                table.id
            ));
        }
        table.anchor = next;
    }
    Ok(())
}
