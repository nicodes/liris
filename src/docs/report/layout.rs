use std::collections::BTreeMap;

use resvg::tiny_skia::Path;
use serde::Serialize;

use super::{
    MAX_PAGES, Paragraph, Report, ReportAlign, ReportFont, ReportNoteKind, ReportNumbering,
    ReportReferenceFormat, ReportSection, ReportStyle, ReportTable,
};
use crate::docs::{Marks, SOFT_LINE_BREAK, slides::render::Typeface};

mod contents;
pub use contents::{ContentsEntry, ContentsRead};
use contents::{ContentsLink, Heading};

const GEOMETRY_POINTS: usize = 2_000_000;
const MAX_PASSES: usize = 6;
const RUNNING_GAP: f32 = 8.0;
const CELL_PADDING: f32 = 5.0;
const NOTE_GAP: f32 = 5.0;

#[derive(Clone, Debug, Serialize)]
pub struct ReportRead {
    pub report: Report,
    pub pages: Vec<ReportPageInfo>,
    pub locations: ReportLocations,
    pub references: BTreeMap<String, ReportResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_read: Option<super::SourceRead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<ContentsRead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<super::IndexRead>,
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
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, usize>,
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
    pub rise: f32,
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
    note_ids: Vec<String>,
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
    footnote_height: f32,
    pub(super) footnote_rule: Option<f32>,
    footnotes: Vec<PreparedNote>,
    pub(super) lines: Vec<Line>,
    pub(super) cells: Vec<Cell>,
    pub(super) contents_links: Vec<ContentsLink>,
    pub(super) source_links: BTreeMap<usize, String>,
}

struct PreparedNote {
    id: String,
    lines: Vec<Line>,
    height: f32,
}

pub(super) struct Pagination {
    pub(super) pages: Vec<Page>,
    locations: ReportLocations,
    references: BTreeMap<String, ReportResolution>,
    contents: Option<ContentsRead>,
    index: Option<super::IndexRead>,
    contents_start: Option<usize>,
    pub(super) heading_tops: BTreeMap<String, (usize, f32)>,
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
            source_read: report.source_registry.read(),
            contents: self.contents,
            index: self.index,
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
    let mut headings = report.contents.as_ref().map_or_else(
        || Ok(Vec::new()),
        |settings| contents::headings(paragraphs, settings),
    )?;
    for _ in 0..MAX_PASSES {
        let mut result = Layouter::new(report)?.run(paragraphs, &values, &headings)?;
        let mut changed = false;
        for (id, reference) in &report.references {
            let locations = if reference.table {
                &result.locations.tables
            } else {
                &result.locations.paragraphs
            };
            let physical = locations[&reference.target];
            let info = &result.pages[physical - 1].info;
            let label = page_label(info);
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
        if let Some(settings) = &report.contents {
            let mut entries = Vec::with_capacity(headings.len());
            for heading in &mut headings {
                let physical = result.locations.paragraphs[heading.paragraph];
                let info = &result.pages[physical - 1].info;
                let label = page_label(info);
                if settings.page_numbers && heading.label != label {
                    heading.label.clone_from(&label);
                    changed = true;
                }
                entries.push(heading.resolved(physical, label));
            }
            result.contents = Some(ContentsRead {
                physical: result.contents_start.expect("table of contents placed"),
                entries,
            });
        }
        if !changed {
            return Ok(result);
        }
    }
    let error = if report.contents.is_some() {
        "report page references or table of contents do not converge. Keep the target away from a page break."
    } else {
        "report page references do not converge. Adjust the reference wording or keep its target away from a page break."
    };
    Err(error.into())
}

fn page_label(info: &ReportPageInfo) -> String {
    if info.label.is_empty() {
        info.number.to_string()
    } else {
        info.label.clone()
    }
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
    note_numbers: BTreeMap<&'a str, String>,
    endnotes: Vec<String>,
    contents_start: Option<usize>,
    heading_tops: BTreeMap<String, (usize, f32)>,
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
            note_numbers: BTreeMap::new(),
            endnotes: Vec::new(),
            contents_start: None,
            heading_tops: BTreeMap::new(),
        })
    }

    fn run(
        mut self,
        paragraphs: &[Paragraph],
        values: &BTreeMap<&str, String>,
        headings: &[Heading<'_>],
    ) -> Result<Pagination, String> {
        let sections = self
            .report
            .sections
            .iter()
            .filter_map(|(id, section)| Some((section.start.as_deref()?, (id.as_str(), section))))
            .collect::<BTreeMap<_, _>>();
        if let Some(settings) = self
            .report
            .contents
            .as_ref()
            .filter(|settings| settings.before.is_none())
        {
            self.render_contents(settings, headings)?;
        }
        let mut counts = [0, 0];
        for paragraph in paragraphs {
            for (id, note) in self.report.notes_at(&paragraph.id) {
                let counter = &mut counts[usize::from(note.kind == ReportNoteKind::Endnote)];
                *counter += 1;
                let with_numbering = match note.kind {
                    ReportNoteKind::Footnote => ReportNumbering::Decimal,
                    ReportNoteKind::Endnote => ReportNumbering::LowerRoman,
                };
                self.note_numbers.insert(id, with_numbering.label(*counter));
                if note.kind == ReportNoteKind::Endnote {
                    self.endnotes.push(id.into());
                }
            }
            if let Some(&(id, section)) = sections.get(paragraph.id.as_str()) {
                self.section_id = id;
                self.section = section;
                if let Some(number) = section.start_number {
                    self.next_number = number;
                }
                self.next_page = true;
            }
            self.ensure_page()?;
            if let Some(settings) = self
                .report
                .contents
                .as_ref()
                .filter(|settings| settings.before.as_deref() == Some(&paragraph.id))
            {
                self.render_contents(settings, headings)?;
            }
            self.paragraph(paragraph, values)?;
            for id in &self.report.table_order {
                let table = &self.report.tables[id];
                if table.after == paragraph.id {
                    self.table(id, table)?;
                }
            }
            if let Some(bibliography) = self
                .report
                .source_registry
                .bibliography
                .as_ref()
                .filter(|b| b.after.as_deref() == Some(paragraph.id.as_str()))
            {
                self.render_bibliography(bibliography)?;
            }
            self.next_page = paragraph.page_break_after;
        }
        if self.pages.is_empty() {
            self.ensure_page()?;
        }
        for id in std::mem::take(&mut self.endnotes) {
            let note = self.prepare_note(&id)?;
            self.room(note.height)
                .map_err(|error| format!("endnote {id:?} cannot fit on a report page: {error}"))?;
            self.y += NOTE_GAP;
            let block = note.block(
                "endnote",
                &mut self.y,
                self.report.paper.margin,
                self.pages.last_mut().expect("endnote page opened"),
            );
            self.locations.notes.insert(id, self.pages.len());
            self.current().blocks.push(block);
        }
        if let Some(bibliography) = self
            .report
            .source_registry
            .bibliography
            .as_ref()
            .filter(|b| b.after.is_none())
        {
            self.render_bibliography(bibliography)?;
        }
        let mut index =
            (self.report.index.is_some() || !self.report.index_marks.is_empty()).then(|| {
                super::index::resolve(self.report, |paragraph| {
                    let physical = self.locations.paragraphs[paragraph];
                    let info = &self.pages[physical - 1].info;
                    super::IndexPage {
                        physical,
                        label: page_label(info),
                    }
                })
            });
        if let Some(read) = &mut index
            && let Some(settings) = &self.report.index
            && !read.entries.is_empty()
        {
            self.next_page = true;
            self.ensure_page()?;
            read.physical = Some(self.pages.len());
            self.generated_text_block("index-title", "index", &settings.title, true, None)?;
            let mut heading = "";
            for entry in &read.entries {
                if heading != entry.heading {
                    heading = &entry.heading;
                    self.generated_text_block("index-heading", heading, heading, true, None)?;
                }
                let row = format!("{}, {}", entry.term, entry.labels.join(", "));
                self.generated_text_block("index-entry", &entry.marks[0], &row, false, None)?;
            }
        }
        for page in &mut self.pages {
            let mut y = self.bottom - page.footnote_height;
            if !page.footnotes.is_empty() {
                page.footnote_rule = Some(y + 0.5);
            }
            for note in std::mem::take(&mut page.footnotes) {
                y += NOTE_GAP;
                let id = note.id.clone();
                let block = note.block("footnote", &mut y, self.report.paper.margin, page);
                self.locations.notes.insert(id, page.info.physical);
                page.blocks.push(block);
            }
            page.lines.extend(page.footer.take());
        }
        Ok(Pagination {
            pages: self.pages,
            locations: self.locations,
            references: BTreeMap::new(),
            contents: None,
            index,
            contents_start: self.contents_start,
            heading_tops: self.heading_tops,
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
        let footer = if label.is_empty()
            || self.section.hide_automatic_page_number
            || self.section.footer.contains("{page}")
        {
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
            footnote_height: 0.0,
            footnote_rule: None,
            footnotes: Vec::new(),
            lines,
            cells: Vec::new(),
            contents_links: Vec::new(),
            source_links: BTreeMap::new(),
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
        if self.y + height > self.content_bottom() + 0.001 {
            self.next_page = true;
            self.ensure_page()?;
        }
        Ok(())
    }

    fn content_bottom(&self) -> f32 {
        self.bottom - self.pages.last().map_or(0.0, |page| page.footnote_height)
    }

    fn prepare_note(&mut self, id: &str) -> Result<PreparedNote, String> {
        let note = &self.report.notes[id];
        let style = ReportStyle {
            size: 9.0,
            leading: 12.0,
            ..ReportStyle::default()
        };
        let text = format!(
            "{}  {}",
            self.note_numbers[id],
            note.text.replace('\n', "\u{2028}")
        );
        let lines = self
            .fonts
            .lines([(text.as_str(), Marks::default())], &style, self.width())?;
        let height = NOTE_GAP + lines.iter().map(|line| line.height).sum::<f32>();
        Ok(PreparedNote {
            id: id.into(),
            lines,
            height,
        })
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
        let entries = self.report.notes_at(&paragraph.id);
        if paragraph.runs.is_empty() && entries.is_empty() {
            pieces.push(ParagraphPiece::Text(&paragraph.text, Marks::default()));
        } else {
            let offsets = paragraph
                .text
                .char_indices()
                .map(|(index, _)| index)
                .chain(std::iter::once(paragraph.text.len()))
                .collect::<Vec<_>>();
            let mut notes = entries.into_iter().peekable();
            let mut segment = |start: usize, end: usize, marks| {
                let mut cursor = start;
                while let Some(&(id, note)) = notes.peek() {
                    if note.offset > end {
                        break;
                    }
                    pieces.push(ParagraphPiece::Text(
                        &paragraph.text[offsets[cursor]..offsets[note.offset]],
                        marks,
                    ));
                    pieces.push(ParagraphPiece::Note(id, self.note_numbers[id].as_str()));
                    cursor = note.offset;
                    notes.next();
                }
                pieces.push(ParagraphPiece::Text(
                    &paragraph.text[offsets[cursor]..offsets[end]],
                    marks,
                ));
            };
            let mut cursor = 0;
            for run in &paragraph.runs {
                segment(cursor, run.start, Marks::default());
                segment(run.start, run.end, run.marks());
                cursor = run.end;
            }
            segment(cursor, offsets.len() - 1, Marks::default());
        }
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
            ParagraphPiece::Text(
                value.as_str(),
                Marks {
                    underline: Some(true),
                    ..Marks::default()
                },
            )
        }));
        let citations = self
            .report
            .source_registry
            .citations
            .values()
            .filter(|citation| citation.paragraph == paragraph.id)
            .map(|citation| format!(" {}", self.report.source_registry.citation_text(citation)))
            .collect::<Vec<_>>();
        pieces.extend(
            citations
                .iter()
                .map(|text| ParagraphPiece::Text(text, Marks::default())),
        );
        let lines = self.fonts.paragraph_lines(pieces, style, self.width())?;
        let mut block = None::<(usize, ReportBlock)>;
        for line in lines {
            let mut footnotes = Vec::new();
            for id in &line.note_ids {
                if self.report.notes[id].kind == ReportNoteKind::Footnote {
                    footnotes.push(self.prepare_note(id)?);
                }
            }
            let extra = footnotes.iter().map(|note| note.height).sum::<f32>();
            self.room(line.height + extra).map_err(|error| {
                if let Some(note) = footnotes.first() {
                    format!(
                        "footnote {:?} and its reference line cannot fit on a report page: {error}",
                        note.id
                    )
                } else {
                    error
                }
            })?;
            let page = self.pages.len();
            if block
                .as_ref()
                .is_some_and(|(previous, _)| *previous != page)
            {
                let (previous, block) = block.take().expect("open paragraph block");
                self.pages[previous - 1].blocks.push(block);
            }
            self.locations
                .paragraphs
                .entry(paragraph.id.clone())
                .or_insert(page);
            if self.report.contents.is_some() && paragraph.style.heading_level().is_some() {
                self.heading_tops
                    .entry(paragraph.id.clone())
                    .or_insert((page, self.y));
            }
            let (_, block) = block.get_or_insert_with(|| {
                (
                    page,
                    ReportBlock {
                        kind: "paragraph",
                        id: paragraph.id.clone(),
                        row: None,
                        repeated: false,
                        y: self.y,
                        height: 0.0,
                        lines: Vec::new(),
                    },
                )
            });
            self.add_line(line, self.report.paper.margin, block);
            self.current().footnote_height += extra;
            self.current().footnotes.extend(footnotes);
        }
        if let Some((page, block)) = block {
            self.pages[page - 1].blocks.push(block);
        }
        self.y += style.after;
        Ok(())
    }

    fn render_bibliography(&mut self, bibliography: &super::Bibliography) -> Result<(), String> {
        self.generated_text_block(
            "bibliography-heading",
            "bibliography",
            &bibliography.title,
            true,
            None,
        )?;
        for (id, source) in self.report.source_registry.entries() {
            self.generated_text_block(
                "bibliography-entry",
                id,
                &super::ReportSources::entry_text(source),
                false,
                source.url.as_deref(),
            )?;
        }
        Ok(())
    }

    fn generated_text_block(
        &mut self,
        kind: &'static str,
        id: &str,
        text: &str,
        bold: bool,
        url: Option<&str>,
    ) -> Result<(), String> {
        let style = ReportStyle::default();
        let marks = Marks {
            bold: bold.then_some(true),
            underline: url.map(|_| true),
            ..Marks::default()
        };
        let width = self.width();
        let lines =
            self.fonts
                .paragraph_lines(vec![ParagraphPiece::Text(text, marks)], &style, width)?;
        let mut open: Option<(usize, ReportBlock)> = None;
        for line in lines {
            self.room(line.height)?;
            let physical = self.pages.len();
            if open.as_ref().is_some_and(|(page, _)| *page != physical) {
                let (page, block) = open.take().expect("open generated text block");
                self.pages[page - 1].blocks.push(block);
            }
            let (_, block) = open.get_or_insert_with(|| {
                (
                    physical,
                    ReportBlock {
                        kind,
                        id: id.to_owned(),
                        row: None,
                        repeated: false,
                        y: self.y,
                        height: 0.0,
                        lines: Vec::new(),
                    },
                )
            });
            if let Some(url) = url {
                let page = self.current();
                page.source_links.insert(page.lines.len(), url.to_owned());
            }
            self.add_line(line, self.report.paper.margin, block);
        }
        if let Some((page, block)) = open {
            self.pages[page - 1].blocks.push(block);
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
            if self.y + row.height > self.content_bottom() + 0.001 {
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

impl PreparedNote {
    fn block(self, kind: &'static str, y: &mut f32, x: f32, page: &mut Page) -> ReportBlock {
        let mut block = ReportBlock {
            kind,
            id: self.id,
            row: None,
            repeated: false,
            y: *y,
            height: 0.0,
            lines: Vec::new(),
        };
        for mut line in self.lines {
            line.x += x;
            line.y = *y;
            *y += line.height;
            block.height += line.height;
            block.lines.push(line.text.clone());
            page.lines.push(line);
        }
        block
    }
}

enum ParagraphPiece<'a> {
    Text(&'a str, Marks),
    Note(&'a str, &'a str),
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
            rise: 0.0,
        })
    }

    fn lines<'a>(
        &mut self,
        pieces: impl IntoIterator<Item = (&'a str, Marks)>,
        style: &ReportStyle,
        width: f32,
    ) -> Result<Vec<Line>, String> {
        self.paragraph_lines(
            pieces
                .into_iter()
                .map(|(text, marks)| ParagraphPiece::Text(text, marks)),
            style,
            width,
        )
    }

    fn paragraph_lines<'a>(
        &mut self,
        pieces: impl IntoIterator<Item = ParagraphPiece<'a>>,
        style: &ReportStyle,
        width: f32,
    ) -> Result<Vec<Line>, String> {
        let color = color(&style.color);
        let mut breaker = Breaker::new(style, width);
        for piece in pieces {
            let (text, marks) = match piece {
                ParagraphPiece::Text(text, marks) => (text, marks),
                ParagraphPiece::Note(id, number) => {
                    let marker_style = ReportStyle {
                        size: style.size * 0.65,
                        ..style.clone()
                    };
                    let mut span = self.span(number, Marks::default(), &marker_style, color)?;
                    span.rise = style.size * 0.35;
                    if span.width.max(ink_right(&span)) > breaker.limit {
                        return Err(format!(
                            "report note {id:?} marker is wider than its text column"
                        ));
                    }
                    breaker.push(number, span);
                    breaker.note_ids.push(id.into());
                    continue;
                }
            };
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
    note_ids: Vec<String>,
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
            note_ids: Vec::new(),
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
                top = top.max(span.rise - bounds.top());
                bottom = bottom.max(bounds.bottom() - span.rise);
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
            note_ids: std::mem::take(&mut self.note_ids),
        });
        self.pending.clear();
        self.width = 0.0;
        self.ink_width = 0.0;
    }
}
