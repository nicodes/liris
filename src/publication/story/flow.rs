use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use serde::Serialize;

use crate::{
    Blend, Document, FillRule, FontPool, Layer, PathData, Shape, StrokeStyle,
    typography::{StoryAlign, StoryFont},
};

use super::{Frame, StoryBook, StoryStyle, tables::text_anchor};
use crate::publication::{
    CSS_PX_PER_MM,
    wrap::{PlacedObstacle, WrapGeometry, row_intervals},
};

mod table;
use table::{CellPaint, RowOverflow, TableFlow, TablePlan};

const MAX_LINE_BYTES: usize = 1024;
const MAX_LINE_COUNT: usize = 2048;

pub(super) type FlowCache = Arc<Mutex<Option<CachedFlow>>>;

#[derive(Debug)]
pub(super) struct CachedFlow {
    pub(super) geometry: WrapGeometry,
    pub(super) result: Result<Arc<Flow>, String>,
}

#[derive(Debug)]
pub(crate) struct Flow {
    pub(super) stories: BTreeMap<String, StoryFlow>,
    pub(super) frames: BTreeMap<String, FrameFlow>,
    tables: BTreeMap<String, TableFlow>,
    ink: Vec<Ink>,
    boxes: Vec<CellPaint>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct PublicationOverset {
    pub stories: usize,
    pub characters: usize,
    pub table_rows: usize,
    pub table_cells: usize,
}

impl PublicationOverset {
    /// Whether content remains outside the composed publication.
    pub fn any(self) -> bool {
        self.characters > 0 || self.table_rows > 0 || self.table_cells > 0
    }
}

impl Flow {
    pub(in crate::publication) fn edition_text<'a>(
        &'a self,
        page: &'a str,
    ) -> impl Iterator<Item = crate::publication::edition::Text<'a>> {
        self.ink
            .iter()
            .filter(move |ink| ink.page == page)
            .map(|ink| crate::publication::edition::Text {
                text: &ink.text,
                bounds: [ink.x, ink.y, ink.width, ink.height],
                color: &ink.fill,
                size: ink.size,
                family: &ink.family,
            })
    }

    pub(in crate::publication) fn edition_cells<'a>(
        &'a self,
        page: &'a str,
    ) -> impl Iterator<Item = ([f64; 4], &'a str, &'a str, f64)> {
        self.boxes
            .iter()
            .filter(move |cell| cell.page == page)
            .map(|cell| {
                (
                    cell.rect,
                    cell.fill.as_str(),
                    cell.border.as_str(),
                    cell.border_width,
                )
            })
    }

    pub(crate) fn overset(&self) -> PublicationOverset {
        self.stories
            .values()
            .filter(|report| {
                report.remaining > 0 || report.table_rows > 0 || report.table_cells > 0
            })
            .fold(PublicationOverset::default(), |mut total, story| {
                total.stories += 1;
                total.characters += story.remaining;
                total.table_rows += story.table_rows;
                total.table_cells += story.table_cells;
                total
            })
    }

    pub(super) fn table_report(&self, id: &str) -> serde_json::Value {
        serde_json::to_value(&self.tables[id]).expect("table layout report is serializable")
    }

    pub(crate) fn paint(&self, page: &str, target: &mut Document) -> Result<(), String> {
        let mut ordinal = 0;
        for cell in self.boxes.iter().filter(|cell| cell.page == page) {
            append_paint(
                target,
                &mut ordinal,
                "publication-table-cell",
                cell.rect,
                &cell.fill,
                (&cell.border, cell.border_width),
                None,
            )?;
        }
        ordinal = 0;
        for ink in self.ink.iter().filter(|ink| ink.page == page) {
            append_paint(
                target,
                &mut ordinal,
                "publication-story-line",
                [ink.x, ink.y, ink.width, ink.height],
                &ink.fill,
                ("none", 0.0),
                Some(ink.path.clone()),
            )?;
        }
        Ok(())
    }
}

fn append_paint(
    target: &mut Document,
    ordinal: &mut usize,
    prefix: &str,
    [x, y, width, height]: [f64; 4],
    fill: &str,
    (stroke, stroke_width): (&str, f64),
    path: Option<PathData>,
) -> Result<(), String> {
    let id = loop {
        *ordinal += 1;
        let next = format!("{prefix}-{ordinal}");
        if !target.layers.iter().any(|layer| layer.id == next)
            && !target.groups.iter().any(|group| group.id == next)
        {
            break next;
        }
    };
    let has_path = path.is_some();
    target.append(Layer {
        id,
        kind: if has_path {
            Shape::Path
        } else {
            Shape::Rectangle
        },
        name: None,
        blend: Blend::Normal,
        x,
        y,
        width,
        height,
        fill: fill.into(),
        fill_token: None,
        stroke_token: None,
        gradient: None,
        pattern: None,
        effects: Vec::new(),
        fill_rule: FillRule::Nonzero,
        stroke: if stroke_width > 0.0 {
            stroke.into()
        } else {
            "none".into()
        },
        stroke_width: if stroke_width > 0.0 {
            stroke_width
        } else {
            1.0
        },
        stroke_style: StrokeStyle::default(),
        d: path,
        view_width: has_path.then_some(width),
        view_height: has_path.then_some(height),
        transform: None,
        raster: None,
        typography: None,
        instance: None,
        shape_cache: Default::default(),
        keyframes: Vec::new(),
        span: None,
        opacity: 1.0,
        visible: true,
        onion: true,
        keep_area: false,
        guide: false,
        locked: false,
        track_locked: false,
    })
}

#[derive(Debug)]
pub(super) struct StoryFlow {
    pub(super) consumed: usize,
    pub(super) remaining: usize,
    pub(super) table_rows: usize,
    pub(super) table_cells: usize,
    pub(super) reason: Option<Reason>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reason {
    NoFrames,
    Capacity,
    WordTooWide,
    MissingGlyph,
    TableOverflow,
}

#[derive(Debug)]
pub(super) struct FrameFlow {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) lines: usize,
    pub(super) fragments: usize,
    pub(super) blocked_rows: usize,
}

#[derive(Debug)]
struct Ink {
    page: String,
    text: String,
    family: String,
    size: f64,
    path: PathData,
    fill: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

pub(super) fn compose(
    book: &StoryBook,
    fonts: &FontPool,
    geometry: &WrapGeometry,
) -> Result<Flow, String> {
    let mut result = Flow {
        stories: BTreeMap::new(),
        frames: BTreeMap::new(),
        tables: BTreeMap::new(),
        ink: Vec::new(),
        boxes: Vec::new(),
    };
    let mut work = 0;
    let mut line_count = 0;
    for story in &book.stories {
        let keys = std::iter::once(&story.style)
            .chain(story.paragraph_styles.values())
            .collect::<BTreeSet<_>>();
        let formats = keys
            .into_iter()
            .map(|id| {
                let style = book.style(id)?;
                let font = StoryFont::new(fonts, style.font.as_deref(), style.size)?;
                Ok::<_, String>((id, (style, font)))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let (style, font) = &formats[&story.style];
        let paragraphs = story
            .paragraph_styles
            .iter()
            .map(|(&number, id)| {
                let (style, font) = &formats[id];
                (number, (*style, font))
            })
            .collect();
        let mut writer = FrameWriter {
            font,
            style,
            default: (*style, font),
            paragraphs,
            work: &mut work,
            line_count: &mut line_count,
            ink: &mut result.ink,
            boxes: &mut result.boxes,
        };
        let mut tables = book
            .tables
            .iter()
            .filter(|table| table.story == story.id)
            .map(|table| {
                let anchor =
                    text_anchor(&story.text, table.anchor).ok_or("invalid saved table anchor")?;
                writer.use_paragraph(
                    story.text[..anchor]
                        .bytes()
                        .filter(|byte| *byte == b'\n')
                        .count()
                        + 1,
                );
                writer.plan_table(table, anchor)
            })
            .collect::<Result<Vec<_>, _>>()?;
        tables.sort_by_key(|plan| plan.anchor);
        let mut cursor = StoryCursor {
            text: &story.text,
            offset: 0,
            paragraph: 1,
            next_table: 0,
            tables,
            reason: if story.frames.is_empty() {
                Reason::NoFrames
            } else {
                Reason::Capacity
            },
        };
        for id in &story.frames {
            let frame = book.frame(id)?;
            let report = writer.fill(frame, geometry.for_page(&frame.page), &mut cursor)?;
            result.frames.insert(id.clone(), report);
        }
        let remaining = story.text[cursor.offset..].chars().count();
        let mut table_rows = 0;
        let mut table_cells = 0;
        for plan in cursor.tables {
            let id = plan.definition.id.clone();
            let report = plan.finish();
            table_rows += report.unplaced_rows;
            table_cells += report.cell_overset.len();
            result.tables.insert(id, report);
        }
        result.stories.insert(
            story.id.clone(),
            StoryFlow {
                consumed: cursor.offset,
                remaining,
                table_rows,
                table_cells,
                reason: (remaining > 0).then_some(cursor.reason),
            },
        );
    }
    Ok(result)
}

struct FrameWriter<'a, 'b> {
    font: &'a StoryFont<'b>,
    style: &'a StoryStyle,
    default: (&'a StoryStyle, &'a StoryFont<'b>),
    paragraphs: BTreeMap<usize, (&'a StoryStyle, &'a StoryFont<'b>)>,
    work: &'a mut usize,
    line_count: &'a mut usize,
    ink: &'a mut Vec<Ink>,
    boxes: &'a mut Vec<CellPaint>,
}

struct StoryCursor<'a> {
    text: &'a str,
    offset: usize,
    paragraph: usize,
    next_table: usize,
    tables: Vec<TablePlan<'a>>,
    reason: Reason,
}

impl FrameWriter<'_, '_> {
    fn use_paragraph(&mut self, paragraph: usize) {
        (self.style, self.font) = self
            .paragraphs
            .get(&paragraph)
            .copied()
            .unwrap_or(self.default);
    }

    fn line_step(&self) -> f64 {
        (self.style.size * self.style.leading).max(self.font.height)
    }

    fn count_fragment(&mut self) -> Result<(), String> {
        *self.line_count += 1;
        if *self.line_count > MAX_LINE_COUNT {
            return Err("publication exceeds the composed line fragment limit".into());
        }
        Ok(())
    }

    fn fill(
        &mut self,
        frame: &Frame,
        obstacles: &[PlacedObstacle],
        cursor: &mut StoryCursor<'_>,
    ) -> Result<FrameFlow, String> {
        let rect = frame.rect;
        let horizontal = [
            (rect.x_mm + rect.padding_mm) * CSS_PX_PER_MM,
            (rect.x_mm + rect.width_mm - rect.padding_mm) * CSS_PX_PER_MM,
        ];
        let top = (rect.y_mm + rect.padding_mm) * CSS_PX_PER_MM;
        let bottom = (rect.y_mm + rect.height_mm - rect.padding_mm) * CSS_PX_PER_MM;
        let mut y = top;
        let mut report = FrameFlow {
            start: cursor.offset,
            end: cursor.offset,
            lines: 0,
            fragments: 0,
            blocked_rows: 0,
        };
        let mut available = Vec::new();
        let mut blocked = Vec::new();
        while cursor.offset < cursor.text.len() || cursor.next_table < cursor.tables.len() {
            self.use_paragraph(cursor.paragraph);
            let line_height = self.font.height;
            let step = self.line_step();
            let limit = cursor
                .tables
                .get(cursor.next_table)
                .map_or(cursor.text.len(), |table| table.anchor);
            if let Some(table) = cursor.tables.get_mut(cursor.next_table)
                && table.anchor == cursor.offset
            {
                let placement = table.next(&frame.id);
                let height = placement.height;
                if table.width > horizontal[1] - horizontal[0] + 1e-7 {
                    table.overflow = RowOverflow::TableTooWide;
                    cursor.reason = Reason::TableOverflow;
                    break;
                }
                if y + height > bottom + 1e-7 {
                    table.overflow = if height > bottom - top + 1e-7 {
                        RowOverflow::RowGroupTooTall
                    } else {
                        RowOverflow::NoRemainingSpace
                    };
                    cursor.reason = Reason::TableOverflow;
                    break;
                }
                row_intervals(
                    obstacles,
                    horizontal,
                    [y, y + height],
                    &mut blocked,
                    &mut available,
                );
                if let Some(&[left, _]) = available
                    .iter()
                    .find(|[left, right]| right - left + 1e-7 >= table.width)
                {
                    self.place_table(table, placement, frame, [left, y])?;
                    cursor.next_table += usize::from(table.done());
                    cursor.reason = Reason::Capacity;
                    y += height;
                } else {
                    report.blocked_rows += 1;
                    table.overflow = RowOverflow::ArtworkExclusion;
                    cursor.reason = Reason::TableOverflow;
                    y += step;
                }
                continue;
            }
            if y + line_height > bottom + 1e-7 {
                break;
            }
            row_intervals(
                obstacles,
                horizontal,
                [y, y + line_height],
                &mut blocked,
                &mut available,
            );
            let fragments_before = report.fragments;
            if available.is_empty() {
                report.blocked_rows += 1;
            }
            for &[left, right] in &available {
                let remaining = &cursor.text[cursor.offset..limit];
                let width = right - left;
                let line = match fit_line(remaining, width, self.font, self.work)? {
                    Ok(line) => line,
                    Err(Reason::WordTooWide) if !blocked.is_empty() => continue,
                    Err(error) => {
                        cursor.reason = error;
                        report.lines += usize::from(report.fragments != fragments_before);
                        return Ok(report);
                    }
                };
                if let Some(ink) = self.font.outline(&tab_display(line.visible), self.work)? {
                    let delta = (width - ink.width).max(0.0)
                        * match self.style.align {
                            StoryAlign::Left => 0.0,
                            StoryAlign::Center => 0.5,
                            StoryAlign::Right => 1.0,
                        };
                    self.ink.push(Ink {
                        page: frame.page.clone(),
                        text: line.visible.to_owned(),
                        family: self.font.family().to_owned(),
                        size: self.style.size,
                        path: ink.path,
                        fill: self.style.fill.clone(),
                        x: left + delta,
                        y,
                        width: ink.width.max(1.0),
                        height: line_height.max(1.0),
                    });
                }
                cursor.offset += line.consumed;
                report.end = cursor.offset;
                self.count_fragment()?;
                report.fragments += 1;
                cursor.reason = Reason::Capacity;
                let paragraph_break = remaining[..line.consumed].ends_with('\n');
                cursor.paragraph += usize::from(paragraph_break);
                if cursor.offset == limit || paragraph_break {
                    break;
                }
            }
            report.lines += usize::from(report.fragments != fragments_before);
            y += step;
        }
        Ok(report)
    }
}

struct Fit<'a> {
    visible: &'a str,
    consumed: usize,
}

fn tab_display(text: &str) -> Cow<'_, str> {
    if text.contains('\t') {
        Cow::Owned(text.replace('\t', "    "))
    } else {
        Cow::Borrowed(text)
    }
}

fn breakable(ch: char) -> bool {
    ch.is_whitespace() && !matches!(ch, '\u{00a0}' | '\u{2007}' | '\u{202f}')
}

fn fit_line<'a>(
    text: &'a str,
    width: f64,
    font: &StoryFont<'_>,
    work: &mut usize,
) -> Result<Result<Fit<'a>, Reason>, String> {
    let paragraph_end = text.find('\n').unwrap_or(text.len());
    let paragraph = &text[..paragraph_end];
    if paragraph_end == 0 {
        return Ok(Ok(Fit {
            visible: paragraph,
            consumed: 1,
        }));
    }
    let mut stops = Vec::new();
    for (index, ch) in paragraph.char_indices() {
        let end = index + ch.len_utf8();
        if end > MAX_LINE_BYTES {
            break;
        }
        if breakable(ch) && index > 0 && stops.last() != Some(&index) {
            stops.push(index);
        }
        if breakable(ch) || end == paragraph_end {
            stops.push(end);
        }
    }
    let mut min = 0;
    let mut max = stops.len();
    let mut reason = Reason::WordTooWide;
    while min < max {
        let middle = min + (max - min) / 2;
        let end = stops[middle];
        match font.width(&tab_display(&paragraph[..end]), work) {
            Ok(measure) if measure <= width + 1e-7 => min = middle + 1,
            Ok(_) => max = middle,
            Err(error) if error.contains("missing a glyph") => {
                if middle == 0 {
                    reason = Reason::MissingGlyph;
                }
                max = middle;
            }
            Err(error) => return Err(error),
        }
    }
    if min == 0 {
        return Ok(Err(reason));
    }
    let end = stops[min - 1];
    let advance = end + usize::from(end == paragraph_end && paragraph_end < text.len());
    Ok(Ok(Fit {
        visible: &paragraph[..end],
        consumed: advance,
    }))
}
