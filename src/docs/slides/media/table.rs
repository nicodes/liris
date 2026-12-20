use std::collections::BTreeSet;

use resvg::tiny_skia::{Color, PathBuilder, Rect, Stroke, Transform};
use serde::{Deserialize, Serialize};

use super::{ObjectArt, rectangle_color, validate_bounds};
use crate::docs::slides::{
    masters::{Align, Vertical},
    render::{Ink, Text, Typeface, align_text, prepare_text},
};

const MAX_ROWS: usize = 24;
const MAX_COLUMNS: usize = 16;
const MAX_CELLS: usize = 256;
const MAX_CELL_BYTES: usize = 1024;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MIN_TRACK: f32 = 12.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TablePreset {
    #[default]
    Accent1,
    Grid,
    None,
}

impl TablePreset {
    fn is_accent(preset: &Self) -> bool {
        *preset == Self::Accent1
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(in crate::docs::slides) struct TableStyle {
    pub(in crate::docs::slides) header_row: bool,
    pub(in crate::docs::slides) banded_rows: bool,
    #[serde(skip_serializing_if = "TablePreset::is_accent")]
    pub(in crate::docs::slides) preset: TablePreset,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CellTextStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) color: Option<String>,
}

impl CellTextStyle {
    fn is_inherited(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(in crate::docs::slides) struct Cell {
    pub(in crate::docs::slides) text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) fill: Option<String>,
    pub(in crate::docs::slides) align: Align,
    pub(in crate::docs::slides) vertical: Vertical,
    #[serde(skip_serializing_if = "CellTextStyle::is_inherited")]
    pub(in crate::docs::slides) text_style: CellTextStyle,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::slides) struct Table {
    pub(in crate::docs::slides) columns: Vec<f32>,
    pub(in crate::docs::slides) rows: Vec<f32>,
    pub(in crate::docs::slides) cells: Vec<Vec<Cell>>,
    #[serde(default)]
    pub(in crate::docs::slides) style: TableStyle,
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
    text_style: Option<CellTextStyle>,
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
    DistributeTracks {
        axis: Axis,
        range: Option<[usize; 2]>,
    },
    SetStyle {
        header_row: Option<bool>,
        banded_rows: Option<bool>,
        preset: Option<TablePreset>,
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
            if cell
                .text_style
                .size
                .is_some_and(|size| !(6.0..=72.0).contains(&size))
            {
                return Err("slide table cell font size must be 6–72 points".into());
            }
            if let Some(color) = &cell.text_style.color {
                checked_fill(color)
                    .map_err(|_| "slide table text color requires six RGB hex digits")?;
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
                            let (at, size) = insertion(&self.rows, index, after)?;
                            self.rows.insert(at, size);
                            self.cells.insert(at, vec![Cell::default(); columns]);
                        }
                        Axis::Column => {
                            dimensions(rows, columns + 1)?;
                            let (at, size) = insertion(&self.columns, index, after)?;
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
                TableChange::DistributeTracks { axis, range } => {
                    let tracks = match axis {
                        Axis::Row => &mut self.rows,
                        Axis::Column => &mut self.columns,
                    };
                    let selected = if let Some([first, last]) = range {
                        tracks
                            .get_mut(first..=last)
                            .filter(|selection| !selection.is_empty())
                            .ok_or(
                                "slide table distribution needs an ascending in-bounds track range",
                            )?
                    } else {
                        tracks.as_mut_slice()
                    };
                    let sum: f64 = selected.iter().map(|&size| f64::from(size)).sum();
                    selected.fill((sum / selected.len() as f64) as f32);
                }
                TableChange::SetStyle {
                    header_row,
                    banded_rows,
                    preset,
                } => {
                    if header_row.is_none() && banded_rows.is_none() && preset.is_none() {
                        return Err("set-style requires header_row, banded_rows or preset".into());
                    }
                    if let Some(preset) = preset {
                        self.style.preset = preset;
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
                && edit.text_style.is_none()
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
            if let Some(text_style) = edit.text_style {
                cell.text_style = text_style;
            }
        }
        Ok(())
    }

    pub(in crate::docs::slides) fn art(&self, bounds: [f32; 4]) -> Result<ObjectArt, String> {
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
                    None if self.style.preset == TablePreset::None => Color::TRANSPARENT,
                    None if self.style.preset == TablePreset::Grid => Color::WHITE,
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
                            &prepare_text(&cell.text).replace(crate::docs::SOFT_LINE_BREAK, "\n"),
                            f64::from(cell.text_style.size.unwrap_or(14.0)),
                            1.2,
                            f64::from(content_width),
                            f64::from(content_height),
                        )
                        .map_err(|error| {
                            format!("slide table row {}, column {}: {error}", r + 1, c + 1)
                        })?
                    }
                    .ok_or_else(description)?;
                    let ink = cell_text(&mut face, layout, cell, content_width, &mut geometry)?;
                    if ink.path.as_ref().is_some_and(|path| {
                        let bounds = path.bounds();
                        bounds.left() < -5.0
                            || bounds.right() > content_width + 5.0
                            || bounds.top() < -3.0
                            || bounds.bottom() > content_height + 3.0
                    }) {
                        return Err(description());
                    }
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
                        color: if let Some(color) = &cell.text_style.color {
                            checked_fill(color)?
                        } else if dark && self.style.preset != TablePreset::None {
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
        if self.style.preset != TablePreset::None {
            shapes.push((edges.finish().expect("table edges"), border));
        }
        Ok(ObjectArt { shapes, text })
    }
}

fn cell_text(
    face: &mut Typeface,
    mut text: Text,
    cell: &Cell,
    width: f32,
    geometry: &mut usize,
) -> Result<Text, String> {
    let bold = cell.text_style.bold == Some(true);
    let italic = cell.text_style.italic == Some(true);
    if !bold && !italic {
        return align_text(face, text, cell.align, width, geometry);
    }
    let mut paths = PathBuilder::new();
    for line in &mut text.lines {
        let free = (f64::from(width) - line.width).max(0.0);
        line.x = match cell.align {
            Align::Left => 0.0,
            Align::Center => free / 2.0,
            Align::Right => free,
        };
        let (_, path) = face.glyph_run(&line.source, text.size as f32, italic, geometry)?;
        let Some(path) = path else { continue };
        let path = path
            .transform(Transform::from_translate(
                line.x as f32,
                line.baseline as f32,
            ))
            .ok_or("invalid slide table glyph position")?;
        if bold
            && let Some(stroke) = path.stroke(
                &Stroke {
                    width: text.size as f32 * 0.045,
                    ..Stroke::default()
                },
                1.0,
            )
        {
            *geometry = geometry
                .checked_sub(stroke.points().len())
                .ok_or("slide table text exceeds its glyph budget")?;
            paths.push_path(&stroke);
        }
        paths.push_path(&path);
    }
    text.path = paths.finish();
    Ok(text)
}

fn insertion(tracks: &[f32], index: usize, after: bool) -> Result<(usize, f32), String> {
    track(tracks, index)?;
    let at = index + usize::from(after);
    Ok((at, tracks[at.saturating_sub(1)]))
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
