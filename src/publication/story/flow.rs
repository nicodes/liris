use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

use serde::Serialize;

use crate::{
    Blend, Document, FillRule, FontPool, Layer, PathData, Shape, StrokeStyle,
    typography::{StoryAlign, StoryFont},
};

use super::{Frame, Story, StoryBook, StoryStyle};
use crate::publication::CSS_PX_PER_MM;

const MAX_LINE_BYTES: usize = 1024;
const MAX_LINE_COUNT: usize = 2048;

pub(super) type FlowCache = Arc<OnceLock<Result<Flow, String>>>;

#[derive(Debug)]
pub(crate) struct Flow {
    pub(super) stories: BTreeMap<String, StoryFlow>,
    pub(super) frames: BTreeMap<String, FrameFlow>,
    ink: Vec<Ink>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct Overset {
    pub(crate) stories: usize,
    pub(crate) characters: usize,
}

impl Flow {
    pub(crate) fn overset(&self) -> Overset {
        self.stories
            .values()
            .filter(|report| report.remaining > 0)
            .fold(Overset::default(), |mut total, story| {
                total.stories += 1;
                total.characters += story.remaining;
                total
            })
    }

    pub(crate) fn paint(&self, page: &str, target: &mut Document) -> Result<(), String> {
        let mut ordinal = 0;
        for ink in self.ink.iter().filter(|ink| ink.page == page) {
            let id = loop {
                ordinal += 1;
                let next = format!("publication-story-line-{ordinal}");
                if !target.layers.iter().any(|layer| layer.id == next)
                    && !target.groups.iter().any(|group| group.id == next)
                {
                    break next;
                }
            };
            target.append(Layer {
                id,
                kind: Shape::Path,
                name: None,
                blend: Blend::Normal,
                x: ink.x,
                y: ink.y,
                width: ink.width,
                height: ink.height,
                fill: ink.fill.clone(),
                fill_token: None,
                stroke_token: None,
                gradient: None,
                fill_rule: FillRule::Nonzero,
                stroke: "none".into(),
                stroke_width: 1.0,
                stroke_style: StrokeStyle::default(),
                d: Some(ink.path.clone()),
                view_width: Some(ink.width),
                view_height: Some(ink.height),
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
                locked: false,
                track_locked: false,
            })?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct StoryFlow {
    pub(super) consumed: usize,
    pub(super) remaining: usize,
    pub(super) reason: Option<Reason>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reason {
    NoFrames,
    Capacity,
    WordTooWide,
    MissingGlyph,
}

#[derive(Debug)]
pub(super) struct FrameFlow {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) lines: usize,
}

#[derive(Debug)]
struct Ink {
    page: String,
    path: PathData,
    fill: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

pub(super) fn compose(book: &StoryBook, fonts: &FontPool) -> Result<Flow, String> {
    let mut result = Flow {
        stories: BTreeMap::new(),
        frames: BTreeMap::new(),
        ink: Vec::new(),
    };
    let mut work = 0;
    let mut line_count = 0;
    for story in &book.stories {
        let style = book.style(&story.style)?;
        let font = StoryFont::new(fonts, style.font.as_deref(), style.size)?;
        let mut consumed = 0;
        let mut reason = if story.frames.is_empty() {
            Reason::NoFrames
        } else {
            Reason::Capacity
        };
        let mut writer = FrameWriter {
            font: &font,
            style,
            work: &mut work,
            line_count: &mut line_count,
            ink: &mut result.ink,
        };
        for id in &story.frames {
            let frame = book.frame(id)?;
            let start = consumed;
            let lines = writer.fill(story, frame, &mut consumed, &mut reason)?;
            result.frames.insert(
                id.clone(),
                FrameFlow {
                    start,
                    end: consumed,
                    lines,
                },
            );
        }
        let remaining = story.text[consumed..].chars().count();
        result.stories.insert(
            story.id.clone(),
            StoryFlow {
                consumed,
                remaining,
                reason: (remaining > 0).then_some(reason),
            },
        );
    }
    Ok(result)
}

struct FrameWriter<'a, 'b> {
    font: &'a StoryFont<'b>,
    style: &'a StoryStyle,
    work: &'a mut usize,
    line_count: &'a mut usize,
    ink: &'a mut Vec<Ink>,
}

impl FrameWriter<'_, '_> {
    fn fill(
        &mut self,
        story: &Story,
        frame: &Frame,
        cursor: &mut usize,
        reason: &mut Reason,
    ) -> Result<usize, String> {
        let rect = frame.rect;
        let width = (rect.width_mm - 2.0 * rect.padding_mm) * CSS_PX_PER_MM;
        let height = (rect.height_mm - 2.0 * rect.padding_mm) * CSS_PX_PER_MM;
        let line_height = self.font.height;
        let step = (self.style.size * self.style.leading).max(line_height);
        let mut y = 0.0;
        let mut lines = 0;
        while *cursor < story.text.len() && y + line_height <= height + 1e-7 {
            let remaining = &story.text[*cursor..];
            let line = match fit_line(remaining, width, self.font, self.work)? {
                Ok(line) => line,
                Err(error) => {
                    *reason = error;
                    return Ok(lines);
                }
            };
            let drawn = tab_display(line.visible);
            if let Some(ink) = self.font.outline(&drawn, self.work)? {
                let delta = (width - ink.width).max(0.0)
                    * match self.style.align {
                        StoryAlign::Left => 0.0,
                        StoryAlign::Center => 0.5,
                        StoryAlign::Right => 1.0,
                    };
                self.ink.push(Ink {
                    page: frame.page.clone(),
                    path: ink.path,
                    fill: self.style.fill.clone(),
                    x: (rect.x_mm + rect.padding_mm) * CSS_PX_PER_MM + delta,
                    y: (rect.y_mm + rect.padding_mm) * CSS_PX_PER_MM + y,
                    width: ink.width.max(1.0),
                    height: line_height.max(1.0),
                });
            }
            *cursor += line.consumed;
            *self.line_count += 1;
            if *self.line_count > MAX_LINE_COUNT {
                return Err("publication exceeds the composed line count limit".into());
            }
            lines += 1;
            y += step;
            *reason = Reason::Capacity;
        }
        Ok(lines)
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
