use super::{Layouter, Line, ReportBlock, ReportStyle};
use crate::docs::{
    Marks, Paragraph, ParagraphStyle,
    report::{ContentsLeader, ReportContents},
};
use serde::Serialize;

const MAX_ENTRIES: usize = 1024;
const LEVEL_INDENT: f32 = 14.0;
const NUMBER_GAP: f32 = 8.0;
const AFTER_ROW: f32 = 2.0;

pub(super) struct Heading<'a> {
    pub(super) paragraph: &'a str,
    title: String,
    level: u8,
    pub(super) label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContentsEntry {
    pub paragraph: String,
    pub title: String,
    pub level: u8,
    pub physical: usize,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContentsRead {
    pub physical: usize,
    pub entries: Vec<ContentsEntry>,
}

pub(in crate::docs::report) struct ContentsLink {
    pub paragraph: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub(super) fn headings<'a>(
    paragraphs: &'a [Paragraph],
    contents: &ReportContents,
) -> Result<Vec<Heading<'a>>, String> {
    let mut headings = Vec::new();
    for paragraph in paragraphs {
        if let Some(level) = paragraph.style.heading_level()
            && level <= contents.levels
        {
            let title = paragraph
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if title.is_empty() {
                continue;
            }
            if headings.len() == MAX_ENTRIES {
                return Err(format!(
                    "report table of contents exceeds {MAX_ENTRIES} headings"
                ));
            }
            headings.push(Heading {
                paragraph: &paragraph.id,
                title,
                level,
                label: if contents.page_numbers {
                    "1".into()
                } else {
                    String::new()
                },
            });
        }
    }
    Ok(headings)
}

impl Heading<'_> {
    pub(super) fn resolved(&self, physical: usize, label: String) -> ContentsEntry {
        ContentsEntry {
            paragraph: self.paragraph.into(),
            title: self.title.clone(),
            level: self.level,
            physical,
            label,
        }
    }
}

struct ContentsRow {
    indent: f32,
    width: f32,
    height: f32,
    lines: Vec<Line>,
}

impl Layouter<'_> {
    pub(super) fn render_contents(
        &mut self,
        settings: &ReportContents,
        headings: &[Heading<'_>],
    ) -> Result<(), String> {
        self.ensure_page()?;
        let margin = self.report.paper.margin;
        let style = ReportStyle {
            size: 10.0,
            leading: 14.0,
            ..ReportStyle::default()
        };
        let mut headings = headings.iter();
        let first = headings
            .next()
            .map(|heading| {
                self.format_contents_row(settings, heading, &style)
                    .map(|row| (heading, row))
            })
            .transpose()?;
        if !settings.title.trim().is_empty() {
            let style = ReportStyle::preset(ParagraphStyle::Heading2);
            let lines = self.fonts.lines(
                [(settings.title.as_str(), Marks::default())],
                &style,
                self.width(),
            )?;
            let height = lines.iter().map(|line| line.height).sum::<f32>();
            let title_height = height + style.after;
            let with_first = title_height
                + first
                    .as_ref()
                    .map_or(0.0, |(_, row)| row.height + AFTER_ROW);
            let height_needed = if with_first <= self.bottom - margin {
                with_first
            } else {
                title_height
            };
            self.room(height_needed)
                .map_err(|error| format!("table of contents title cannot fit: {error}"))?;
            self.contents_start = Some(self.pages.len());
            let mut block = self.contents_block("contents-title", "contents");
            for line in lines {
                self.add_line(line, margin, &mut block);
            }
            self.y += style.after;
            self.current().blocks.push(block);
        }
        if let Some((heading, row)) = first {
            self.place_contents_row(heading, row)?;
        }
        for heading in headings {
            let row = self.format_contents_row(settings, heading, &style)?;
            self.place_contents_row(heading, row)?;
        }
        self.contents_start.get_or_insert(self.pages.len());
        Ok(())
    }

    fn format_contents_row(
        &mut self,
        settings: &ReportContents,
        heading: &Heading<'_>,
        style: &ReportStyle,
    ) -> Result<ContentsRow, String> {
        let indent = f32::from(heading.level - 1) * LEVEL_INDENT;
        let width = self.width() - indent;
        let inks = super::color(&style.color);
        let mut number = self
            .fonts
            .span(&heading.label, Marks::default(), style, inks)?;
        let title_width = if heading.label.is_empty() {
            width
        } else {
            width - number.width - NUMBER_GAP
        };
        if title_width < 24.0 {
            return Err(format!(
                "report column is too narrow for table of contents entry {:?}",
                heading.paragraph
            ));
        }
        let mut lines = self.fonts.lines(
            [(heading.title.as_str(), Marks::default())],
            style,
            title_width,
        )?;
        if !heading.label.is_empty() {
            let final_line = lines.last_mut().expect("one contents title line");
            let label_x = width - number.width;
            let suffix = match settings.leader {
                ContentsLeader::Dot => ".",
                ContentsLeader::Hyphen => "-",
                ContentsLeader::Underscore => "_",
                ContentsLeader::None => "",
            };
            if !suffix.is_empty() {
                let gap_start = final_line.width + NUMBER_GAP / 2.0;
                let gap = label_x - gap_start - NUMBER_GAP / 2.0;
                let glyph = self.fonts.span(suffix, Marks::default(), style, inks)?;
                let repeats = (gap / glyph.width).floor().clamp(0.0, 1024.0) as usize;
                if repeats > 0 {
                    let mut leader =
                        self.fonts
                            .span(&suffix.repeat(repeats), Marks::default(), style, inks)?;
                    leader.x = gap_start - final_line.x;
                    if leader.x + leader.width <= label_x - final_line.x {
                        final_line.spans.push(leader);
                    }
                }
            }
            number.x = label_x - final_line.x;
            final_line.spans.push(number);
            final_line.text.push(' ');
            final_line.text.push_str(&heading.label);
            final_line.width = width;
        }
        let height = lines.iter().map(|line| line.height).sum::<f32>();
        Ok(ContentsRow {
            indent,
            width,
            height,
            lines,
        })
    }

    fn place_contents_row(
        &mut self,
        heading: &Heading<'_>,
        row: ContentsRow,
    ) -> Result<(), String> {
        let margin = self.report.paper.margin;
        self.room(row.height + AFTER_ROW).map_err(|error| {
            format!(
                "table of contents entry {:?} cannot fit: {error}",
                heading.paragraph
            )
        })?;
        self.contents_start.get_or_insert(self.pages.len());
        let mut block = self.contents_block("contents-entry", heading.paragraph);
        let x = margin + row.indent;
        self.current().contents_links.push(ContentsLink {
            paragraph: heading.paragraph.into(),
            x,
            y: block.y,
            width: row.width,
            height: row.height,
        });
        for line in row.lines {
            self.add_line(line, x, &mut block);
        }
        self.y += AFTER_ROW;
        self.current().blocks.push(block);
        Ok(())
    }

    fn contents_block(&self, kind: &'static str, id: &str) -> ReportBlock {
        ReportBlock {
            kind,
            id: id.into(),
            row: None,
            repeated: false,
            y: self.y,
            height: 0.0,
            lines: Vec::new(),
        }
    }
}
