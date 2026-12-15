use std::collections::BTreeMap;

use resvg::tiny_skia::Path;
use serde::Serialize;

use super::{
    MAX_PAGES, Paragraph, Report, ReportAlign, ReportFont, ReportReferenceFormat, ReportSection,
    ReportStyle, ReportTable,
};
use crate::docs::{Marks, SOFT_LINE_BREAK, slides::render::Typeface};

const GEOMETRY_POINTS: usize = 2_000_000;
const MAX_PASSES: usize = 6;
const RUNNING_GAP: f32 = 8.0;
const CELL_PADDING: f32 = 5.0;

#[derive(Clone, Debug, Serialize)]
pub struct ReportRead {
    pub report: Report,
    pub pages: Vec<ReportPageInfo>,
    pub locations: ReportLocations,
    pub references: BTreeMap<String, ReportResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<ReportPage>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReportPage {
    #[serde(flatten)]
    pub info: ReportPageInfo,
    pub blocks: Vec<ReportBlock>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReportPageInfo {
    pub physical: usize,
    pub section: String,
    pub number: usize,
    pub label: String,
    pub header: String,
    pub footer: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ReportLocations {
    pub paragraphs: BTreeMap<String, usize>,
    pub tables: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportResolution {
    pub text: String,
    pub physical: usize,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReportBlock {
    pub kind: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub repeated: bool,
    pub y: f32,
    pub height: f32,
    pub lines: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Span {
    pub x: f32,
    pub width: f32,
    pub path: Option<Path>,
    pub marks: Marks,
    pub color: [u8; 3],
    pub size: f32,
}

#[derive(Clone)]
pub(super) struct Line {
    pub x: f32,
    pub y: f32,
    pub height: f32,
    pub width: f32,
    pub baseline: f32,
    pub size: f32,
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Clone)]
pub(super) struct Cell {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub header: bool,
}

pub(super) struct Page {
    pub(super) info: ReportPageInfo,
    blocks: Vec<ReportBlock>,
    footer: Option<Line>,
    pub(super) lines: Vec<Line>,
    pub(super) cells: Vec<Cell>,
}

pub(super) struct Pagination {
    pub(super) pages: Vec<Page>,
    locations: ReportLocations,
    references: BTreeMap<String, ReportResolution>,
}

impl Pagination {
    pub(super) fn page(&self, index: usize) -> Result<&Page, String> {
        index
            .checked_sub(1)
            .and_then(|index| self.pages.get(index))
            .ok_or_else(|| format!("report page must be within 1–{}", self.pages.len()))
    }

    pub(super) fn read(self, report: &Report, page: Option<usize>) -> Result<ReportRead, String> {
        let page = page
            .map(|index| {
                self.page(index).map(|page| ReportPage {
                    info: page.info.clone(),
                    blocks: page.blocks.clone(),
                })
            })
            .transpose()?;
        Ok(ReportRead {
            report: report.clone(),
            pages: self.pages.into_iter().map(|page| page.info).collect(),
            locations: self.locations,
            references: self.references,
            page,
        })
    }
}

pub(super) fn paginate(report: &Report, paragraphs: &[Paragraph]) -> Result<Pagination, String> {
    let paragraphs_by_id = paragraphs
        .iter()
        .map(|paragraph| (paragraph.id.as_str(), paragraph))
        .collect::<BTreeMap<_, _>>();
    let mut values = BTreeMap::new();
    for (id, reference) in &report.references {
        let value = match reference.format {
            ReportReferenceFormat::Text if reference.table => {
                let caption = &report.tables[&reference.target].caption;
                if caption.is_empty() {
                    format!(
                        "Table {}",
                        table_number(report, &reference.target, paragraphs)
                    )
                } else {
                    caption.clone()
                }
            }
            ReportReferenceFormat::Text => paragraphs_by_id[reference.target.as_str()].text.clone(),
            ReportReferenceFormat::Number => {
                table_number(report, &reference.target, paragraphs).to_string()
            }
            ReportReferenceFormat::Page => "1".into(),
        };
        values.insert(id.as_str(), value);
    }
    for _ in 0..MAX_PASSES {
        let mut result = Layouter::new(report)?.run(paragraphs, &values)?;
        let mut changed = false;
        for (id, reference) in &report.references {
            let locations = if reference.table {
                &result.locations.tables
            } else {
                &result.locations.paragraphs
            };
            let physical = locations[&reference.target];
            let info = &result.pages[physical - 1].info;
            let label = if info.label.is_empty() {
                info.number.to_string()
            } else {
                info.label.clone()
            };
            let value = values.get_mut(id.as_str()).expect("reference value");
            if matches!(reference.format, ReportReferenceFormat::Page) && *value != label {
                value.clone_from(&label);
                changed = true;
            }
            result.references.insert(
                id.clone(),
                ReportResolution {
                    text: format!("{}{}{}", reference.prefix, value, reference.suffix),
                    label,
                    physical,
                },
            );
        }
        if !changed {
            return Ok(result);
        }
    }
    Err("report page references do not converge. Adjust the reference wording or keep its target away from a page break.".into())
}

fn table_number(report: &Report, target: &str, paragraphs: &[Paragraph]) -> usize {
    let mut number = 0;
    for paragraph in paragraphs {
        for id in &report.table_order {
            if report.tables[id].after == paragraph.id {
                number += 1;
                if id == target {
                    return number;
                }
            }
        }
    }
    unreachable!("validated table anchor")
}

struct Layouter<'a> {
    report: &'a Report,
    section_id: &'a str,
    section: &'a ReportSection,
    pages: Vec<Page>,
    y: f32,
    bottom: f32,
    next_number: usize,
    next_page: bool,
    locations: ReportLocations,
    fonts: Fonts,
}

impl<'a> Layouter<'a> {
    fn new(report: &'a Report) -> Result<Self, String> {
        Ok(Self {
            report,
            section_id: "main",
            section: &report.sections["main"],
            pages: Vec::new(),
            y: report.paper.margin,
            bottom: report.paper.height - report.paper.margin,
            next_number: report.sections["main"].start_number.unwrap_or(1),
            next_page: true,
            locations: ReportLocations::default(),
            fonts: Fonts::new()?,
        })
    }

    fn run(
        mut self,
        paragraphs: &[Paragraph],
        values: &BTreeMap<&str, String>,
    ) -> Result<Pagination, String> {
        let sections = self
            .report
            .sections
            .iter()
            .filter_map(|(id, section)| Some((section.start.as_deref()?, (id.as_str(), section))))
            .collect::<BTreeMap<_, _>>();
        for paragraph in paragraphs {
            if let Some(&(id, section)) = sections.get(paragraph.id.as_str()) {
                self.section_id = id;
                self.section = section;
                if let Some(number) = section.start_number {
                    self.next_number = number;
                }
                self.next_page = true;
            }
            self.ensure_page()?;
            self.paragraph(paragraph, values)?;
            for id in &self.report.table_order {
                let table = &self.report.tables[id];
                if table.after == paragraph.id {
                    self.table(id, table)?;
                }
            }
            self.next_page = paragraph.page_break_after;
        }
        if self.pages.is_empty() {
            self.ensure_page()?;
        }
        for page in &mut self.pages {
            page.lines.extend(page.footer.take());
        }
        Ok(Pagination {
            pages: self.pages,
            locations: self.locations,
            references: BTreeMap::new(),
        })
    }

    fn width(&self) -> f32 {
        self.report.paper.width - self.report.paper.margin * 2.0
    }

    fn ensure_page(&mut self) -> Result<(), String> {
        if !self.next_page {
            return Ok(());
        }
        if self.pages.len() == MAX_PAGES {
            return Err(format!("report exceeds the {MAX_PAGES}-page limit"));
        }
        self.next_page = false;
        self.y = self.report.paper.margin;
        let label = self.section.numbering.label(self.next_number);
        let footer = if label.is_empty() || self.section.footer.contains("{page}") {
            self.section.footer.replace("{page}", &label)
        } else if self.section.footer.is_empty() {
            label.clone()
        } else {
            format!("{}   ·   {}", self.section.footer, label)
        };
        let header = self.section.header.replace("{page}", &label);
        let info = ReportPageInfo {
            physical: self.pages.len() + 1,
            section: self.section_id.into(),
            number: self.next_number,
            label,
            header,
            footer,
        };
        self.next_number += 1;
        let mut lines = Vec::new();
        let mut footer = None;
        let running = ReportStyle {
            size: 9.0,
            leading: 12.0,
            color: "#5b6370".into(),
            ..ReportStyle::default()
        };
        for (text, edge, is_footer) in [
            (&info.header, self.report.paper.margin - RUNNING_GAP, false),
            (
                &info.footer,
                self.bottom + RUNNING_GAP + running.leading,
                true,
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            let mut line =
                self.fonts
                    .lines([(text.as_str(), Marks::default())], &running, self.width())?;
            if line.len() != 1 {
                return Err("running report header or footer is wider than the page".into());
            }
            let mut line = line.pop().expect("single line");
            line.x += self.report.paper.margin;
            line.y = edge - line.height;
            if is_footer {
                footer = Some(line);
            } else {
                lines.push(line);
            }
        }
        self.pages.push(Page {
            info,
            blocks: Vec::new(),
            footer,
            lines,
            cells: Vec::new(),
        });
        Ok(())
    }

    fn room(&mut self, height: f32) -> Result<(), String> {
        self.ensure_page()?;
        if height > self.bottom - self.report.paper.margin {
            return Err(
                "a report line, table row or header group is taller than the usable page".into(),
            );
        }
        if self.y + height > self.bottom + 0.001 {
            self.next_page = true;
            self.ensure_page()?;
        }
        Ok(())
    }

    fn current(&mut self) -> &mut Page {
        self.pages.last_mut().expect("report page opened")
    }

    fn paragraph(
        &mut self,
        paragraph: &Paragraph,
        values: &BTreeMap<&str, String>,
    ) -> Result<(), String> {
        let preset = ReportStyle::preset(paragraph.style);
        let style = self
            .report
            .assignments
            .get(&paragraph.id)
            .map_or(&preset, |id| &self.report.styles[id]);
        let mut pieces = Vec::new();
        let mut cursor = 0;
        if !paragraph.runs.is_empty() {
            let offsets = paragraph
                .text
                .char_indices()
                .map(|(index, _)| index)
                .chain(std::iter::once(paragraph.text.len()))
                .collect::<Vec<_>>();
            for run in &paragraph.runs {
                let (start, end) = (offsets[run.start], offsets[run.end]);
                pieces.push((&paragraph.text[cursor..start], Marks::default()));
                pieces.push((&paragraph.text[start..end], run.marks()));
                cursor = end;
            }
        }
        pieces.push((&paragraph.text[cursor..], Marks::default()));
        let references = self
            .report
            .reference_order
            .iter()
            .filter_map(|id| {
                let reference = &self.report.references[id];
                (reference.paragraph == paragraph.id).then(|| {
                    format!(
                        "{}{}{}",
                        reference.prefix,
                        values[id.as_str()],
                        reference.suffix
                    )
                })
            })
            .collect::<Vec<_>>();
        pieces.extend(references.iter().map(|value| {
            (
                value.as_str(),
                Marks {
                    underline: Some(true),
                    ..Marks::default()
                },
            )
        }));
        let mut lines = self
            .fonts
            .lines(pieces, style, self.width())?
            .into_iter()
            .peekable();
        while let Some(line) = lines.next() {
            self.room(line.height)?;
            let page = self.pages.len();
            self.locations
                .paragraphs
                .entry(paragraph.id.clone())
                .or_insert(page);
            let mut block = ReportBlock {
                kind: "paragraph",
                id: paragraph.id.clone(),
                row: None,
                repeated: false,
                y: self.y,
                height: 0.0,
                lines: Vec::new(),
            };
            self.add_line(line, self.report.paper.margin, &mut block);
            while lines
                .peek()
                .is_some_and(|line| self.y + line.height <= self.bottom + 0.001)
            {
                self.add_line(
                    lines.next().expect("peeked report line"),
                    self.report.paper.margin,
                    &mut block,
                );
            }
            self.current().blocks.push(block);
        }
        self.y += style.after;
        Ok(())
    }

    fn add_line(&mut self, mut line: Line, x: f32, block: &mut ReportBlock) {
        line.x += x;
        line.y = self.y;
        self.y += line.height;
        block.height += line.height;
        block.lines.push(line.text.clone());
        self.current().lines.push(line);
    }

    fn table(&mut self, id: &str, table: &ReportTable) -> Result<(), String> {
        let width = self.width() / table.rows[0].len() as f32;
        if width < 20.0 {
            return Err(format!(
                "table {id:?} columns are too narrow for the report paper"
            ));
        }
        let mut rows = table
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let mut style = ReportStyle {
                    size: 10.0,
                    leading: 13.0,
                    ..ReportStyle::default()
                };
                if i == 0 && table.header {
                    style.color = "#204752".into();
                }
                let marks = Marks {
                    bold: Some(i == 0 && table.header),
                    ..Marks::default()
                };
                let cells = row
                    .iter()
                    .map(|text| {
                        self.fonts.lines(
                            [(text.as_str(), marks)],
                            &style,
                            width - 2.0 * CELL_PADDING,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let body = cells
                    .iter()
                    .map(|lines| lines.iter().map(|line| line.height).sum::<f32>())
                    .fold(0.0, f32::max);
                let height = (body + 2.0 * CELL_PADDING).max(table.row_height);
                Ok(Row {
                    cells,
                    width,
                    height,
                })
            })
            .collect::<Result<Vec<_>, String>>()?
            .into_iter();
        let caption_style = ReportStyle {
            size: 11.0,
            leading: 15.0,
            color: "#204752".into(),
            ..ReportStyle::default()
        };
        let mut caption = Vec::new();
        if !table.caption.is_empty() {
            caption = self.fonts.lines(
                [(
                    table.caption.as_str(),
                    Marks {
                        bold: Some(true),
                        ..Marks::default()
                    },
                )],
                &caption_style,
                self.width(),
            )?;
        }
        let header = if table.header { rows.next() } else { None };
        let first = rows.next().expect("validated table row");
        let header_height = header.as_ref().map_or(0.0, |row| row.height);
        let caption_height = caption.iter().map(|line| line.height).sum::<f32>();
        self.room(caption_height + header_height + first.height)?;
        self.locations.tables.insert(id.into(), self.pages.len());
        if !caption.is_empty() {
            let mut block = ReportBlock {
                kind: "table-caption",
                id: id.into(),
                row: None,
                repeated: false,
                y: self.y,
                height: 0.0,
                lines: Vec::new(),
            };
            for line in caption {
                self.add_line(line, self.report.paper.margin, &mut block);
            }
            self.current().blocks.push(block);
        }
        if let Some(row) = &header {
            self.add_row(id, row, 1, true, false);
        }
        self.add_row(id, &first, 1 + usize::from(table.header), false, false);
        for (i, row) in rows.enumerate() {
            if self.y + row.height > self.bottom + 0.001 {
                self.next_page = true;
                self.room(header_height + row.height)?;
                if let Some(header) = &header {
                    self.fonts.points = self
                        .fonts
                        .points
                        .checked_sub(header.points())
                        .ok_or("report exceeds the repeated table header geometry budget")?;
                    self.add_row(id, header, 1, true, true);
                }
            }
            self.add_row(id, &row, i + 2 + usize::from(table.header), false, false);
        }
        self.y += 10.0;
        Ok(())
    }

    fn add_row(&mut self, id: &str, row: &Row, index: usize, header: bool, repeated: bool) {
        let mut block = ReportBlock {
            kind: "table-row",
            id: id.into(),
            row: Some(index),
            repeated,
            y: self.y,
            height: row.height,
            lines: Vec::new(),
        };
        let mut x = self.report.paper.margin;
        for lines in &row.cells {
            let y = self.y;
            self.current().cells.push(Cell {
                x,
                y,
                width: row.width,
                height: row.height,
                header,
            });
            let mut y = y + CELL_PADDING;
            for line in lines {
                let mut line = line.clone();
                line.x += x + CELL_PADDING;
                line.y = y;
                y += line.height;
                block.lines.push(line.text.clone());
                self.current().lines.push(line);
            }
            x += row.width;
        }
        self.y += row.height;
        self.current().blocks.push(block);
    }
}

struct Row {
    cells: Vec<Vec<Line>>,
    width: f32,
    height: f32,
}

impl Row {
    fn points(&self) -> usize {
        self.cells
            .iter()
            .flatten()
            .flat_map(|line| &line.spans)
            .filter_map(|span| span.path.as_ref())
            .map(|path| path.points().len())
            .sum()
    }
}

struct Fonts {
    sans: Typeface,
    serif: Typeface,
    points: usize,
}

impl Fonts {
    fn new() -> Result<Self, String> {
        Ok(Self {
            sans: Typeface::new(false)?,
            serif: Typeface::new(true)?,
            points: GEOMETRY_POINTS,
        })
    }

    fn span(
        &mut self,
        text: &str,
        marks: Marks,
        style: &ReportStyle,
        color: [u8; 3],
    ) -> Result<Span, String> {
        let face = match style.font {
            ReportFont::Sans => &mut self.sans,
            ReportFont::Serif => &mut self.serif,
        };
        let (width, path) = face.glyph_run(
            text,
            style.size,
            marks.italic == Some(true),
            &mut self.points,
        )?;
        Ok(Span {
            x: 0.0,
            width,
            path,
            marks,
            color,
            size: style.size,
        })
    }

    fn lines<'a>(
        &mut self,
        pieces: impl IntoIterator<Item = (&'a str, Marks)>,
        style: &ReportStyle,
        width: f32,
    ) -> Result<Vec<Line>, String> {
        let color = color(&style.color);
        let mut breaker = Breaker::new(style, width);
        for (text, marks) in pieces {
            let mut offset = 0;
            for (index, ch) in text.char_indices() {
                if ch.is_whitespace() {
                    self.word(&text[offset..index], marks, style, color, &mut breaker)?;
                    if ch == SOFT_LINE_BREAK {
                        breaker.new_line();
                    } else if !breaker.text.is_empty() {
                        let span = self.span(" ", marks, style, color)?;
                        breaker.pending.push((" ", span));
                    }
                    offset = index + ch.len_utf8();
                }
            }
            self.word(&text[offset..], marks, style, color, &mut breaker)?;
        }
        breaker.new_line();
        Ok(breaker.lines)
    }

    fn word(
        &mut self,
        text: &str,
        marks: Marks,
        style: &ReportStyle,
        color: [u8; 3],
        breaker: &mut Breaker<'_>,
    ) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        // Very long tokens bypass whole-token shaping before splitting them.
        if text.len() <= 1024 {
            let span = self.span(text, marks, style, color)?;
            if span.width.max(ink_right(&span)) <= breaker.limit {
                breaker.push(text, span);
                return Ok(());
            }
        }
        for (index, ch) in text.char_indices() {
            let piece = &text[index..index + ch.len_utf8()];
            let span = self.span(piece, marks, style, color)?;
            if span.width.max(ink_right(&span)) > breaker.limit {
                return Err("report glyph is wider than its column".into());
            }
            breaker.push(piece, span);
        }
        Ok(())
    }
}

fn color(hex: &str) -> [u8; 3] {
    let rgb = u32::from_str_radix(&hex[1..], 16).expect("validated report color");
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}

fn ink_right(span: &Span) -> f32 {
    span.path.as_ref().map_or(0.0, |path| path.bounds().right())
}

struct Breaker<'a> {
    style: &'a ReportStyle,
    limit: f32,
    lines: Vec<Line>,
    spans: Vec<Span>,
    pending: Vec<(&'static str, Span)>,
    text: String,
    width: f32,
    ink_width: f32,
}

impl<'a> Breaker<'a> {
    fn new(style: &'a ReportStyle, limit: f32) -> Self {
        Self {
            style,
            limit,
            lines: Vec::new(),
            spans: Vec::new(),
            pending: Vec::new(),
            text: String::new(),
            width: 0.0,
            ink_width: 0.0,
        }
    }

    fn push(&mut self, text: &str, span: Span) {
        let gap = self.pending.iter().map(|(_, span)| span.width).sum::<f32>();
        if self.width + gap + span.width.max(ink_right(&span)) > self.limit && !self.text.is_empty()
        {
            self.new_line();
        }
        for (space, pending) in std::mem::take(&mut self.pending) {
            self.append(space, pending);
        }
        self.append(text, span);
    }

    fn append(&mut self, text: &str, mut span: Span) {
        span.x = self.width;
        self.ink_width = self.ink_width.max(span.x + ink_right(&span));
        self.width += span.width;
        self.text.push_str(text);
        self.spans.push(span);
    }

    fn new_line(&mut self) {
        let mut top = self.style.size * 0.9;
        let mut bottom = self.style.size * 0.25;
        let mut left = 0.0f32;
        for span in &self.spans {
            if let Some(path) = &span.path {
                let bounds = path.bounds();
                top = top.max(-bounds.top());
                bottom = bottom.max(bounds.bottom());
                left = left.min(span.x + bounds.left());
            }
        }
        let width = self.width.max(self.ink_width) - left;
        let gap = (self.limit - width).max(0.0);
        let offset = match self.style.align {
            ReportAlign::Left => 0.0,
            ReportAlign::Center => gap / 2.0,
            ReportAlign::Right => gap,
        };
        let height = self.style.leading.max(top + bottom);
        self.lines.push(Line {
            x: offset - left,
            y: 0.0,
            height,
            width,
            baseline: top,
            size: self.style.size,
            text: std::mem::take(&mut self.text),
            spans: std::mem::take(&mut self.spans),
        });
        self.pending.clear();
        self.width = 0.0;
        self.ink_width = 0.0;
    }
}
