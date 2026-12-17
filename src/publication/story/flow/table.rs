use serde::Serialize;

use super::{FrameWriter, Ink, Reason, fit_line, tab_display};
use crate::{publication::CSS_PX_PER_MM, typography::StoryAlign};

use crate::publication::story::tables::{CellRange, Table};

#[derive(Debug, Serialize)]
pub(super) struct TableFlow {
    pub(super) unplaced_rows: usize,
    first_unplaced_row: Option<usize>,
    unplaced_reason: Option<RowOverflow>,
    pub(super) segments: Vec<TableSegment>,
    pub(super) cell_overset: Vec<CellOverset>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RowOverflow {
    AnchorUnplaced,
    TableTooWide,
    RowGroupTooTall,
    NoRemainingSpace,
    ArtworkExclusion,
}

#[derive(Debug, Serialize)]
pub(super) struct TableSegment {
    page: String,
    frame: String,
    first_row: usize,
    last_row: usize,
    repeated_header: bool,
    rect_mm: [f64; 4],
}

#[derive(Debug, Serialize)]
pub(super) struct CellOverset {
    row: usize,
    column: usize,
    characters: usize,
    text: String,
    reason: Reason,
}

#[derive(Debug)]
pub(super) struct CellPaint {
    pub(super) page: String,
    pub(super) rect: [f64; 4],
    pub(super) fill: String,
    pub(super) border: String,
    pub(super) border_width: f64,
}

struct PlannedLine {
    start: usize,
    visible_end: usize,
    consumed_end: usize,
}

struct PlannedCell<'a> {
    range: CellRange,
    text: &'a str,
    color: String,
    fill: &'a str,
    align: StoryAlign,
    left: f64,
    width: f64,
    lines: Vec<PlannedLine>,
    fit: usize,
    reason: Option<Reason>,
}

pub(super) struct TablePlan<'a> {
    pub(super) definition: &'a Table,
    pub(super) anchor: usize,
    pub(super) next_row: usize,
    pub(super) width: f64,
    header_height: f64,
    row_edges: Vec<f64>,
    cells: Vec<PlannedCell<'a>>,
    segments: Vec<TableSegment>,
    cell_overset: Vec<CellOverset>,
    last_frame: Option<String>,
    pub(super) overflow: RowOverflow,
}

pub(super) struct Placement {
    first: usize,
    last: usize,
    pub(super) height: f64,
    repeated: bool,
}

impl Placement {
    fn sections(&self, headers: usize) -> impl Iterator<Item = (usize, usize)> {
        self.repeated
            .then_some((1, headers))
            .into_iter()
            .chain([(self.first, self.last)])
    }
}

fn edges(widths: impl Iterator<Item = f64>) -> Vec<f64> {
    std::iter::once(0.0)
        .chain(widths.scan(0.0, |total, size| {
            *total += size;
            Some(*total)
        }))
        .collect()
}

impl FrameWriter<'_, '_> {
    pub(super) fn plan_table<'a>(
        &mut self,
        table: &'a Table,
        anchor: usize,
    ) -> Result<TablePlan<'a>, String> {
        let padding = table.style.padding_mm * CSS_PX_PER_MM;
        let xs = edges(
            table
                .column_widths_mm
                .iter()
                .map(|value| value * CSS_PX_PER_MM),
        );
        let mut heights = table
            .rows
            .iter()
            .map(|row| row.height_mm * CSS_PX_PER_MM)
            .collect::<Vec<_>>();
        let mut cells = Vec::new();
        let mut cell_overset = Vec::new();
        let line_height = self.font.height;
        let step = self.line_step();
        for (row_index, row) in table.rows.iter().enumerate() {
            for (column_index, cell) in row.cells.iter().enumerate() {
                let address = [row_index + 1, column_index + 1];
                let range = table.range_at(address[0], address[1]);
                if range.from != address {
                    continue;
                }
                let width = xs[range.to[1]] - xs[column_index];
                let mut lines = Vec::new();
                let mut cursor = 0;
                let mut reason = None;
                while cursor < cell.text.len() {
                    if width <= padding * 2.0 {
                        reason = Some(Reason::WordTooWide);
                        break;
                    }
                    let remaining = &cell.text[cursor..];
                    match fit_line(remaining, width - padding * 2.0, self.font, self.work)? {
                        Ok(line) => {
                            let end = cursor + line.consumed;
                            lines.push(PlannedLine {
                                start: cursor,
                                visible_end: cursor + line.visible.len(),
                                consumed_end: end,
                            });
                            cursor = end;
                        }
                        Err(problem) => {
                            reason = Some(problem);
                            break;
                        }
                    }
                }
                let header = row_index < table.header_rows;
                let background = if header {
                    &table.style.header_fill
                } else if (row_index - table.header_rows).is_multiple_of(2) {
                    &table.style.body_fill
                } else {
                    &table.style.alternate_fill
                };
                cells.push(PlannedCell {
                    range,
                    text: &cell.text,
                    fill: cell.fill.as_deref().unwrap_or(background),
                    color: cell
                        .text_color
                        .as_deref()
                        .unwrap_or(if header {
                            &table.style.header_text
                        } else {
                            &self.style.fill
                        })
                        .to_owned(),
                    align: cell.align.unwrap_or(self.style.align),
                    left: xs[column_index],
                    width,
                    lines,
                    fit: 0,
                    reason,
                });
            }
        }
        // Establish regular row heights before allocating any remaining height to row spans.
        for spans_rows in [false, true] {
            for cell in &cells {
                if cell.lines.is_empty() || (cell.range.from[0] != cell.range.to[0]) != spans_rows {
                    continue;
                }
                let start = cell.range.from[0] - 1;
                let end = cell.range.to[0];
                let needed = 2.0 * padding + line_height + (cell.lines.len() - 1) as f64 * step;
                let available = heights[start..end].iter().sum::<f64>();
                if needed > available
                    && let Some(index) = (start..end).rev().find(|&index| !table.rows[index].exact)
                {
                    heights[index] += needed - available;
                }
            }
        }
        let ys = edges(heights.into_iter());
        for cell in &mut cells {
            let height = ys[cell.range.to[0]] - ys[cell.range.from[0] - 1];
            cell.fit = cell
                .lines
                .iter()
                .enumerate()
                .take_while(|(index, _)| {
                    2.0 * padding + line_height + *index as f64 * step <= height + 1e-7
                })
                .count();
            let consumed = cell
                .lines
                .get(cell.fit.saturating_sub(1))
                .filter(|_| cell.fit > 0)
                .map_or(0, |line| line.consumed_end);
            if consumed < cell.text.len() {
                let text = &cell.text[consumed..];
                cell_overset.push(CellOverset {
                    row: cell.range.from[0],
                    column: cell.range.from[1],
                    characters: text.chars().count(),
                    text: text.into(),
                    reason: if cell.fit < cell.lines.len() {
                        Reason::Capacity
                    } else {
                        cell.reason.unwrap_or(Reason::Capacity)
                    },
                });
            }
        }
        Ok(TablePlan {
            definition: table,
            anchor,
            next_row: 1,
            width: *xs.last().expect("table columns"),
            header_height: ys[table.header_rows],
            row_edges: ys,
            cells,
            segments: Vec::new(),
            cell_overset,
            last_frame: None,
            overflow: RowOverflow::AnchorUnplaced,
        })
    }

    pub(super) fn place_table(
        &mut self,
        table: &mut TablePlan<'_>,
        placement: Placement,
        frame: &super::super::Frame,
        origin: [f64; 2],
    ) -> Result<(), String> {
        let padding = table.definition.style.padding_mm * CSS_PX_PER_MM;
        let mut y = origin[1];
        for (first, last) in placement.sections(table.definition.header_rows) {
            for cell in &table.cells {
                if !(first..=last).contains(&cell.range.from[0]) {
                    continue;
                }
                let left = origin[0] + cell.left;
                let top = y + table.row_edges[cell.range.from[0] - 1] - table.row_edges[first - 1];
                let height =
                    table.row_edges[cell.range.to[0]] - table.row_edges[cell.range.from[0] - 1];
                if self.boxes.len() >= 8_192 {
                    return Err("publication exceeds the composed table cell limit".into());
                }
                self.boxes.push(CellPaint {
                    page: frame.page.clone(),
                    rect: [left, top, cell.width, height],
                    fill: cell.fill.into(),
                    border: table.definition.style.border.clone(),
                    border_width: table.definition.style.border_mm * CSS_PX_PER_MM,
                });
                for (index, line) in cell.lines[..cell.fit].iter().enumerate() {
                    let content = &cell.text[line.start..line.visible_end];
                    if let Some(ink) = self.font.outline(&tab_display(content), self.work)? {
                        self.ink.push(Ink {
                            page: frame.page.clone(),
                            text: content.to_owned(),
                            family: self.font.family().to_owned(),
                            size: self.style.size,
                            path: ink.path,
                            fill: cell.color.clone(),
                            x: left
                                + padding
                                + cell_align(
                                    cell.align,
                                    (cell.width - 2.0 * padding - ink.width).max(0.0),
                                ),
                            y: top + padding + index as f64 * self.line_step(),
                            width: ink.width.max(1.0),
                            height: self.font.height.max(1.0),
                        });
                    }
                    self.count_fragment()?;
                }
            }
            y += table.row_edges[last] - table.row_edges[first - 1];
        }
        table.segment(frame, &placement, origin);
        table.next_row = placement.last + 1;
        table.last_frame = Some(frame.id.clone());
        Ok(())
    }
}

fn cell_align(align: StoryAlign, slack: f64) -> f64 {
    slack
        * match align {
            StoryAlign::Left => 0.0,
            StoryAlign::Center => 0.5,
            StoryAlign::Right => 1.0,
        }
}

impl TablePlan<'_> {
    pub(super) fn next(&self, frame: &str) -> Placement {
        let table = self.definition;
        let first = self.next_row;
        // Keep the first header and body group together, so a frame never ends
        // with an orphaned header. A vertical merge extends its body group.
        let last = table.group_end(first.max(table.header_rows + 1));
        let repeated = first > 1
            && table.repeat_header
            && table.header_rows > 0
            && self.last_frame.as_deref() != Some(frame);
        let height = self.row_edges[last] - self.row_edges[first - 1]
            + if repeated { self.header_height } else { 0.0 };
        Placement {
            first,
            last,
            height,
            repeated,
        }
    }

    pub(super) fn done(&self) -> bool {
        self.next_row > self.definition.rows.len()
    }

    fn segment(&mut self, frame: &super::super::Frame, placement: &Placement, [x, y]: [f64; 2]) {
        let rect_mm = [x, y, self.width, placement.height].map(|px| px / CSS_PX_PER_MM);
        if let Some(last) = self.segments.last_mut()
            && last.frame == frame.id
            && last.last_row + 1 == placement.first
            && (last.rect_mm[0] - rect_mm[0]).abs() < 1e-7
            && (last.rect_mm[1] + last.rect_mm[3] - rect_mm[1]).abs() < 1e-7
        {
            last.last_row = placement.last;
            last.rect_mm[3] += rect_mm[3];
        } else {
            self.segments.push(TableSegment {
                frame: frame.id.clone(),
                page: frame.page.clone(),
                first_row: placement.first,
                last_row: placement.last,
                rect_mm,
                repeated_header: placement.repeated,
            });
        }
    }

    pub(super) fn finish(self) -> TableFlow {
        let pending = !self.done();
        TableFlow {
            unplaced_rows: (self.definition.rows.len() + 1).saturating_sub(self.next_row),
            first_unplaced_row: pending.then_some(self.next_row),
            unplaced_reason: pending.then_some(self.overflow),
            segments: self.segments,
            cell_overset: self.cell_overset,
        }
    }
}
