use std::collections::BTreeSet;

use resvg::tiny_skia::{Color, PathBuilder, Rect};
use serde::{Deserialize, Serialize};

use super::{ObjectArt, rectangle_color, validate_bounds};
use crate::docs::slides::{
    masters::{Align, Vertical},
    render::{Ink, Typeface, align_text, prepare_text},
};

const MAX_ROWS: usize = 24;
const MAX_COLUMNS: usize = 16;
const MAX_CELLS: usize = 256;
const MAX_CELL_BYTES: usize = 1024;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MIN_TRACK: f32 = 12.0;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(in crate::docs::slides) struct TableStyle {
    header_row: bool,
    banded_rows: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Cell {
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fill: Option<String>,
    align: Align,
    vertical: Vertical,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::slides) struct Table {
    columns: Vec<f32>,
    rows: Vec<f32>,
    cells: Vec<Vec<Cell>>,
    #[serde(default)]
    style: TableStyle,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Axis {
    Row,
    Column,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CellPatch {
    row: usize,
    column: usize,
    text: Option<String>,
    fill: Option<String>,
    #[serde(default)]
    clear_fill: bool,
    align: Option<Align>,
    vertical: Option<Vertical>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum TableChange {
    SetCells {
        cells: Vec<CellPatch>,
    },
    InsertTrack {
        axis: Axis,
        index: usize,
        #[serde(default)]
        after: bool,
    },
    RemoveTrack {
        axis: Axis,
        index: usize,
    },
    ResizeTrack {
        axis: Axis,
        index: usize,
        size: f32,
        #[serde(default)]
        keep_total: bool,
    },
    SetStyle {
        header_row: Option<bool>,
        banded_rows: Option<bool>,
    },
}

fn dimensions(rows: usize, columns: usize) -> Result<(), String> {
    if !(1..=MAX_ROWS).contains(&rows)
        || !(1..=MAX_COLUMNS).contains(&columns)
        || rows * columns > MAX_CELLS
    {
        return Err("slide tables need 1–24 rows, 1–16 columns and at most 256 cells".into());
    }
    Ok(())
}

fn checked_fill(fill: &str) -> Result<Color, String> {
    rectangle_color(fill).map_err(|_| "slide table cell fill requires six RGB hex digits".into())
}

impl Table {
    pub(super) fn new(rows: usize, columns: usize, bounds: [f32; 4]) -> Result<Self, String> {
        dimensions(rows, columns)?;
        validate_bounds(bounds)?;
        let [_, _, w, h] = bounds;
        let table = Self {
            columns: vec![w / columns as f32; columns],
            rows: vec![h / rows as f32; rows],
            cells: vec![vec![Cell::default(); columns]; rows],
            style: TableStyle::default(),
        };
        table.validate(bounds)?;
        Ok(table)
    }

    pub(super) fn validate(&self, bounds: [f32; 4]) -> Result<(), String> {
        dimensions(self.rows.len(), self.columns.len())?;
        if self.cells.len() != self.rows.len()
            || self.cells.iter().any(|row| row.len() != self.columns.len())
        {
            return Err("slide table cells must match the row and column tracks".into());
        }
        if self
            .rows
            .iter()
            .chain(&self.columns)
            .any(|size| !size.is_finite() || *size < MIN_TRACK)
        {
            return Err("slide table tracks must be at least 12 points".into());
        }
        let [_, _, w, h] = bounds;
        if (w - total(&self.columns)).abs() > 0.005 || (h - total(&self.rows)).abs() > 0.005 {
            return Err("slide table dimensions must match its frame".into());
        }
        let mut bytes = 0;
        for cell in self.cells.iter().flatten() {
            if cell.text.len() > MAX_CELL_BYTES
                || cell.text.chars().any(|c| {
                    c.is_control() && !matches!(c, '\n' | '\t')
                        || matches!(c, '\u{fffe}' | '\u{ffff}')
                })
            {
                return Err(
                    "slide table cell text needs printable UTF-8 and at most 1024 bytes".into(),
                );
            }
            bytes += cell.text.len();
            if let Some(fill) = &cell.fill {
                checked_fill(fill)?;
            }
        }
        if bytes > MAX_TEXT_BYTES {
            return Err("slide table text exceeds 16 KiB".into());
        }
        Ok(())
    }

    pub(super) fn resize_frame(&mut self, before: [f32; 4], after: [f32; 4]) -> Result<(), String> {
        validate_bounds(after)?;
        for (tracks, scale) in [
            (&mut self.columns, after[2] / before[2]),
            (&mut self.rows, after[3] / before[3]),
        ] {
            if scale != 1.0 {
                for track in tracks {
                    *track *= scale;
                }
            }
        }
        self.validate(after)?;
        self.art(after).map(|_| ())
    }

    pub(super) fn edit(
        &mut self,
        bounds: &mut [f32; 4],
        edits: Vec<TableChange>,
    ) -> Result<(), String> {
        if !(1..=32).contains(&edits.len()) {
            return Err("set-slide-table requires 1–32 operations".into());
        }
        for edit in edits {
            match edit {
                TableChange::SetCells { cells } => self.set_cells(cells)?,
                TableChange::InsertTrack { axis, index, after } => {
                    let (rows, columns) = (self.rows.len(), self.columns.len());
                    match axis {
                        Axis::Row => {
                            dimensions(rows + 1, columns)?;
                            let size = track(&self.rows, index)?;
                            let at = index + usize::from(after);
                            self.rows.insert(at, size);
                            self.cells.insert(at, vec![Cell::default(); columns]);
                        }
                        Axis::Column => {
                            dimensions(rows, columns + 1)?;
                            let size = track(&self.columns, index)?;
                            let at = index + usize::from(after);
                            self.columns.insert(at, size);
                            for row in &mut self.cells {
                                row.insert(at, Cell::default());
                            }
                        }
                    }
                }
                TableChange::RemoveTrack { axis, index } => match axis {
                    Axis::Row => {
                        track(&self.rows, index)?;
                        if self.rows.len() == 1 {
                            return Err("remove the table object to delete the last row".into());
                        }
                        self.rows.remove(index);
                        self.cells.remove(index);
                    }
                    Axis::Column => {
                        track(&self.columns, index)?;
                        if self.columns.len() == 1 {
                            return Err("remove the table object to delete the last column".into());
                        }
                        self.columns.remove(index);
                        for row in &mut self.cells {
                            row.remove(index);
                        }
                    }
                },
                TableChange::ResizeTrack {
                    axis,
                    index,
                    size,
                    keep_total,
                } => {
                    if keep_total && matches!(axis, Axis::Row) {
                        return Err("keep-total is supported for column resizing only".into());
                    }
                    let tracks = match axis {
                        Axis::Row => &mut self.rows,
                        Axis::Column => &mut self.columns,
                    };
                    let previous = track(tracks, index)?;
                    if keep_total {
                        track(tracks, index + 1)?;
                        tracks[index + 1] += previous - size;
                    }
                    tracks[index] = size;
                }
                TableChange::SetStyle {
                    header_row,
                    banded_rows,
                } => {
                    if header_row.is_none() && banded_rows.is_none() {
                        return Err("set-style requires header_row or banded_rows".into());
                    }
                    if let Some(header_row) = header_row {
                        self.style.header_row = header_row;
                    }
                    if let Some(banded_rows) = banded_rows {
                        self.style.banded_rows = banded_rows;
                    }
                }
            }
        }
        bounds[2] = total(&self.columns);
        bounds[3] = total(&self.rows);
        validate_bounds(*bounds)?;
        self.validate(*bounds)?;
        self.art(*bounds).map(|_| ())
    }

    fn set_cells(&mut self, cells: Vec<CellPatch>) -> Result<(), String> {
        if !(1..=MAX_CELLS).contains(&cells.len()) {
            return Err("set-cells requires 1–256 addressed cell edits".into());
        }
        let mut addresses = BTreeSet::new();
        for edit in cells {
            if !addresses.insert((edit.row, edit.column)) {
                return Err("duplicate slide table cell in one set-cells operation".into());
            }
            let cell = self
                .cells
                .get_mut(edit.row)
                .and_then(|row| row.get_mut(edit.column))
                .ok_or("slide table cell coordinate is outside its tracks")?;
            if edit.text.is_none()
                && edit.fill.is_none()
                && !edit.clear_fill
                && edit.align.is_none()
                && edit.vertical.is_none()
            {
                return Err("a slide table cell edit needs a value or style change".into());
            }
            if edit.clear_fill && edit.fill.is_some() {
                return Err("choose fill or clear_fill, exclusively".into());
            }
            if let Some(text) = edit.text {
                cell.text = text;
            }
            if edit.clear_fill {
                cell.fill = None;
            }
            if let Some(fill) = edit.fill {
                cell.fill = Some(fill);
            }
            if let Some(align) = edit.align {
                cell.align = align;
            }
            if let Some(vertical) = edit.vertical {
                cell.vertical = vertical;
            }
        }
        Ok(())
    }

    pub(super) fn art(&self, bounds: [f32; 4]) -> Result<ObjectArt, String> {
        let mut shapes = Vec::new();
        let mut text = Vec::new();
        let mut geometry = 500_000;
        let mut face = Typeface::new(false)?;
        let [left, mut y, width, height] = bounds;
        let border = Color::from_rgba8(118, 134, 151, 255);
        let mut edges = PathBuilder::new();
        for (r, row) in self.cells.iter().enumerate() {
            let h = self.rows[r];
            let mut x = left;
            for (c, cell) in row.iter().enumerate() {
                let w = self.columns[c];
                let header = self.style.header_row && r == 0;
                let band = self.style.banded_rows
                    && (r.saturating_sub(usize::from(self.style.header_row))) % 2 == 1;
                let fill = match &cell.fill {
                    Some(fill) => checked_fill(fill)?,
                    None if header => Color::from_rgba8(38, 74, 112, 255),
                    None if band => Color::from_rgba8(236, 242, 247, 255),
                    None => Color::WHITE,
                };
                let rect =
                    Rect::from_xywh(x, y, w, h).ok_or("invalid slide table cell geometry")?;
                shapes.push((PathBuilder::from_rect(rect), fill));
                if !cell.text.trim().is_empty() {
                    let content_width = w - 12.0;
                    let content_height = h - 8.0;
                    let description = || {
                        format!(
                            "slide table text in row {}, column {} does not fit; enlarge its track or shorten the text",
                            r + 1,
                            c + 1
                        )
                    };
                    let layout = if content_width <= 0.0 {
                        None
                    } else {
                        face.fit(
                            &prepare_text(&cell.text),
                            14.0,
                            1.2,
                            f64::from(content_width),
                            f64::from(content_height),
                        )
                        .map_err(|error| {
                            format!("slide table row {}, column {}: {error}", r + 1, c + 1)
                        })?
                    }
                    .ok_or_else(description)?;
                    let ink =
                        align_text(&mut face, layout, cell.align, content_width, &mut geometry)?;
                    let free = (content_height - ink.height as f32).max(0.0);
                    let inset = match cell.vertical {
                        Vertical::Top => 0.0,
                        Vertical::Middle => free / 2.0,
                        Vertical::Bottom => free,
                    };
                    let dark =
                        0.2126 * fill.red() + 0.7152 * fill.green() + 0.0722 * fill.blue() < 0.46;
                    text.push(Ink {
                        text: ink,
                        x: x + 6.0,
                        y: y + 4.0 + inset,
                        color: if dark {
                            Color::WHITE
                        } else {
                            Color::from_rgba8(31, 42, 53, 255)
                        },
                    });
                }
                x += w;
            }
            y += h;
            if r + 1 < self.rows.len() {
                edges.push_rect(
                    Rect::from_xywh(left, y - 0.375, width, 0.75)
                        .expect("valid table horizontal edge"),
                );
            }
        }
        let mut x = left;
        for w in &self.columns[..self.columns.len() - 1] {
            x += w;
            edges.push_rect(
                Rect::from_xywh(x - 0.375, bounds[1], 0.75, height)
                    .expect("valid table vertical edge"),
            );
        }
        for rect in [
            [left, bounds[1], width, 0.75],
            [left, bounds[1] + height - 0.75, width, 0.75],
            [left, bounds[1], 0.75, height],
            [left + width - 0.75, bounds[1], 0.75, height],
        ] {
            edges.push_rect(
                Rect::from_xywh(rect[0], rect[1], rect[2], rect[3])
                    .expect("valid table outer edge"),
            );
        }
        shapes.push((edges.finish().expect("table edges"), border));
        Ok(ObjectArt { shapes, text })
    }
}

fn track(tracks: &[f32], index: usize) -> Result<f32, String> {
    tracks
        .get(index)
        .copied()
        .ok_or_else(|| "slide table track address is outside the table".into())
}

fn total(tracks: &[f32]) -> f32 {
    tracks.iter().sum()
}
