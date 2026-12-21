use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, FontPool, typography::StoryAlign};

use super::{CSS_PX_PER_MM, Publication, label, scene::PublicationScene, wrap::WrapGeometry};

mod duplicate;
mod flow;
pub(super) mod index;
pub(super) mod runs;
pub(super) mod tables;
pub(super) use flow::Flow;
use flow::FlowCache;
pub use flow::PublicationOverset;
use tables::{Table, TableEdit};

const MAX_STORIES: usize = 32;
const MAX_FRAMES: usize = 96;
pub(super) const MAX_STYLES: usize = 32;
pub(super) const MAX_STORY_CHARS: usize = 8192;
pub(super) const MAX_FIXED_LEADING: f64 = 432.0;
const MAX_BOOK_BYTES: usize = 96 * 1024;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoryStyle {
    id: String,
    name: String,
    font: Option<String>,
    size: f64,
    leading: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fixed_leading: Option<f64>,
    align: StoryAlign,
    fill: String,
}

impl StoryStyle {
    fn body() -> Self {
        Self {
            id: "body".into(),
            name: "Body".into(),
            font: None,
            size: 14.0,
            leading: 1.3,
            fixed_leading: None,
            align: StoryAlign::Left,
            fill: "#24292e".into(),
        }
    }

    fn leading_at(&self, scale: f64) -> f64 {
        self.fixed_leading
            .unwrap_or_else(|| self.automatic_leading_at(scale))
    }

    fn automatic_leading_at(&self, scale: f64) -> f64 {
        self.size * self.leading * scale
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoryRect {
    pub(super) x_mm: f64,
    pub(super) y_mm: f64,
    pub(super) width_mm: f64,
    pub(super) height_mm: f64,
    #[serde(default)]
    pub(super) padding_mm: f64,
}

pub(crate) const MAX_FRAME_COLUMNS: usize = 40;
pub(crate) const DEFAULT_COLUMN_GUTTER_MM: f64 = 12.0 * 25.4 / 72.0;

fn one_column() -> usize {
    1
}

fn is_one_column(count: &usize) -> bool {
    *count == one_column()
}

fn default_column_gutter() -> f64 {
    DEFAULT_COLUMN_GUTTER_MM
}

fn is_default_gutter(gutter: &f64) -> bool {
    (*gutter - DEFAULT_COLUMN_GUTTER_MM).abs() < 1e-12
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    id: String,
    name: String,
    page: String,
    rect: StoryRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_baseline: Option<FirstBaseline>,
    #[serde(default, skip_serializing_if = "LineSpacing::is_legacy")]
    line_spacing: LineSpacing,
    #[serde(default = "one_column", skip_serializing_if = "is_one_column")]
    column_count: usize,
    #[serde(
        default = "default_column_gutter",
        skip_serializing_if = "is_default_gutter"
    )]
    column_gutter_mm: f64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LineSpacing {
    #[default]
    Legacy,
    Leading,
}

impl LineSpacing {
    fn is_legacy(&self) -> bool {
        *self == Self::Legacy
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FirstBaseline {
    pub(super) mode: BaselineMode,
    #[serde(default)]
    pub(super) minimum_mm: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum BaselineMode {
    Ascent,
    CapHeight,
    XHeight,
    EmBox,
    Fixed,
    Leading,
}

impl FirstBaseline {
    fn offset(self, font: &crate::typography::StoryFont<'_>, scale: f64, leading: f64) -> f64 {
        let distance = match self.mode {
            BaselineMode::Ascent => font.typographic_ascent() * scale,
            BaselineMode::CapHeight => font.cap_height() * scale,
            BaselineMode::XHeight => font.x_height() * scale,
            BaselineMode::EmBox => font.em_box_top() * scale,
            BaselineMode::Fixed => 0.0,
            BaselineMode::Leading => leading,
        };
        distance.max(self.minimum_mm * CSS_PX_PER_MM) - font.baseline() * scale
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Story {
    id: String,
    name: String,
    text: String,
    style: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    paragraph_styles: BTreeMap<usize, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    runs: Vec<runs::Run>,
    frames: Vec<String>,
}

impl Story {
    fn remap_paragraph_styles(&mut self, text: &str) {
        if self.paragraph_styles.is_empty() {
            return;
        }
        let old = self.text.split('\n').collect::<Vec<_>>();
        let new = text.split('\n').collect::<Vec<_>>();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let current = std::mem::take(&mut self.paragraph_styles);
        for (paragraph, style) in current {
            if paragraph > old.len() - suffix {
                self.paragraph_styles
                    .insert(new.len() - (old.len() - paragraph), style);
            } else if paragraph <= new.len() - suffix {
                self.paragraph_styles.insert(paragraph, style);
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoryBook {
    styles: Vec<StoryStyle>,
    stories: Vec<Story>,
    frames: Vec<Frame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tables: Vec<Table>,
    #[serde(default, skip_serializing_if = "index::Index::is_empty")]
    index: index::Index,
    #[serde(skip)]
    flow: FlowCache,
}

impl Default for StoryBook {
    fn default() -> Self {
        Self {
            styles: vec![StoryStyle::body()],
            stories: Vec::new(),
            frames: Vec::new(),
            tables: Vec::new(),
            index: index::Index::default(),
            flow: FlowCache::default(),
        }
    }
}

impl StoryBook {
    pub(super) fn has_character_formatting(&self) -> bool {
        self.stories.iter().any(|story| !story.runs.is_empty())
    }
    pub(super) fn has_index(&self) -> bool {
        !self.index.is_empty()
    }

    pub(super) fn has_edition_tables(&self) -> bool {
        !self.tables.is_empty()
    }

    pub(super) fn edition_stories<'a>(
        &'a self,
        pages: &[super::Page],
    ) -> Vec<super::edition::BookStory<'a>> {
        let mut stories = self
            .stories
            .iter()
            .map(|story| {
                let first = story
                    .frames
                    .first()
                    .and_then(|id| self.frames.iter().find(|frame| frame.id == *id));
                let page =
                    first.and_then(|frame| pages.iter().position(|page| page.id == frame.page));
                let point = first.map_or([0.0; 2], |frame| [frame.rect.y_mm, frame.rect.x_mm]);
                let mut tables = self
                    .tables
                    .iter()
                    .filter(|table| table.story == story.id)
                    .map(|table| super::edition::BookTable {
                        name: &table.name,
                        anchor: table.anchor,
                        header: table.header_rows,
                        rows: table
                            .rows
                            .iter()
                            .map(|row| row.cells.iter().map(|cell| cell.text.as_str()).collect())
                            .collect(),
                        merges: table
                            .merges
                            .iter()
                            .map(|range| (range.from, range.to))
                            .collect(),
                    })
                    .collect::<Vec<_>>();
                tables.sort_by_key(|table| table.anchor);
                (
                    point,
                    super::edition::BookStory {
                        page,
                        name: &story.name,
                        text: &story.text,
                        tables,
                    },
                )
            })
            .collect::<Vec<_>>();
        stories.sort_by(|(a, first), (b, second)| {
            first
                .page
                .unwrap_or(usize::MAX)
                .cmp(&second.page.unwrap_or(usize::MAX))
                .then_with(|| a[0].total_cmp(&b[0]))
                .then_with(|| a[1].total_cmp(&b[1]))
        });
        stories.into_iter().map(|(_, story)| story).collect()
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum StoryEdit {
    Table {
        edit: TableEdit,
    },
    AddStyle {
        id: String,
        name: String,
        #[serde(default, deserialize_with = "crate::present")]
        font: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        size: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        leading: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        fixed_leading: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        align: Option<StoryAlign>,
        #[serde(default, deserialize_with = "crate::present")]
        fill: Option<String>,
    },
    SetStyle {
        id: String,
        #[serde(default, deserialize_with = "crate::present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        font: Option<String>,
        #[serde(default)]
        use_bundled_font: bool,
        #[serde(default, deserialize_with = "crate::present")]
        size: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        leading: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        fixed_leading: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        align: Option<StoryAlign>,
        #[serde(default, deserialize_with = "crate::present")]
        fill: Option<String>,
    },
    RemoveStyle {
        id: String,
    },
    AddStory {
        id: String,
        name: String,
        #[serde(default)]
        text: String,
        #[serde(default = "default_style")]
        style: String,
        #[serde(skip)]
        paragraph_styles: BTreeMap<usize, String>,
        #[serde(skip)]
        runs: Vec<runs::Run>,
    },
    SetStory {
        id: String,
        #[serde(default, deserialize_with = "crate::present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        text: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        style: Option<String>,
    },
    SetParagraphStyle {
        id: String,
        paragraph: usize,
        style: Option<String>,
    },
    SetStoryRun {
        id: String,
        start: usize,
        end: usize,
        #[serde(default, deserialize_with = "crate::present")]
        size: Option<f64>,
        #[serde(default, deserialize_with = "crate::present")]
        fill: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        leading: Option<runs::Leading>,
        #[serde(default)]
        clear_size: bool,
        #[serde(default)]
        clear_fill: bool,
        #[serde(default)]
        clear_leading: bool,
    },
    RemoveStory {
        id: String,
    },
    AddFrame {
        id: String,
        name: String,
        page: String,
        rect: StoryRect,
        #[serde(default, deserialize_with = "crate::present")]
        story: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        first_baseline: Option<FirstBaseline>,
        #[serde(default)]
        line_spacing: LineSpacing,
        #[serde(default = "one_column")]
        column_count: usize,
        #[serde(default = "default_column_gutter")]
        column_gutter_mm: f64,
    },
    SetFrame {
        id: String,
        #[serde(default, deserialize_with = "crate::present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        page: Option<String>,
        #[serde(default, deserialize_with = "crate::present")]
        rect: Option<StoryRect>,
        #[serde(default, deserialize_with = "crate::present")]
        first_baseline: Option<FirstBaseline>,
        #[serde(default)]
        clear_first_baseline: bool,
        #[serde(default, deserialize_with = "crate::present")]
        line_spacing: Option<LineSpacing>,
        #[serde(default, deserialize_with = "crate::present")]
        column_count: Option<usize>,
        #[serde(default, deserialize_with = "crate::present")]
        column_gutter_mm: Option<f64>,
    },
    RemoveFrame {
        id: String,
    },
    AttachFrame {
        story: String,
        id: String,
    },
    LinkFrame {
        from: String,
        to: String,
    },
    UnlinkFrame {
        id: String,
    },
    MoveFrame {
        id: String,
        at: usize,
    },
}

fn default_style() -> String {
    "body".into()
}

fn key(id: &str) -> Result<(), String> {
    if id.len() > 96 || !crate::valid_layer_id(id) {
        return Err(format!("invalid story identifier {id:?}"));
    }
    Ok(())
}

fn find_index<T>(
    items: &[T],
    id: &str,
    kind: &str,
    key: impl Fn(&T) -> &str,
) -> Result<usize, String> {
    items
        .iter()
        .position(|item| key(item) == id)
        .ok_or_else(|| format!("unknown {kind} {id:?}"))
}

impl StoryBook {
    pub(super) fn is_empty(&self) -> bool {
        self.stories.is_empty()
            && self.frames.is_empty()
            && self.index.is_empty()
            && self.styles.as_slice() == [StoryStyle::body()]
    }

    pub(super) fn fonts(&self) -> impl Iterator<Item = &str> {
        self.styles.iter().filter_map(|style| style.font.as_deref())
    }

    pub(super) fn has_page_frames(&self, page: &str) -> bool {
        self.frames.iter().any(|frame| frame.page == page)
    }

    fn style(&self, id: &str) -> Result<&StoryStyle, String> {
        find_index(&self.styles, id, "story style", |item| &item.id)
            .map(|index| &self.styles[index])
    }

    fn frame(&self, id: &str) -> Result<&Frame, String> {
        self.frame_index(id).map(|index| &self.frames[index])
    }

    fn frame_index(&self, id: &str) -> Result<usize, String> {
        find_index(&self.frames, id, "story frame", |item| &item.id)
    }

    fn story_index(&self, id: &str) -> Result<usize, String> {
        find_index(&self.stories, id, "story", |item| &item.id)
    }

    fn owner(&self, frame: &str) -> Option<usize> {
        self.stories
            .iter()
            .position(|story| story.frames.iter().any(|id| id == frame))
    }

    pub(super) fn validate(&self, layout: &Publication, fonts: &FontPool) -> Result<(), String> {
        if self.styles.len() > MAX_STYLES
            || self.stories.len() > MAX_STORIES
            || self.frames.len() > MAX_FRAMES
        {
            return Err(format!(
                "publication supports up to {MAX_STYLES} text styles, {MAX_STORIES} stories and {MAX_FRAMES} frames"
            ));
        }
        self.style("body")?;
        tables::validate(self)?;
        self.index.validate(self)?;
        let mut ids = BTreeSet::new();
        for style in &self.styles {
            key(&style.id)?;
            label(&style.name)?;
            if !ids.insert(style.id.as_str())
                || !(6.0..=144.0).contains(&style.size)
                || !(0.8..=3.0).contains(&style.leading)
                || !crate::valid_hex_paint(&style.fill)
            {
                return Err("invalid or duplicate story style; use 6–144 px size, 0.8–3.0 leading and a hex fill".into());
            }
            if let Some(font) = &style.font {
                fonts.require_font(font)?;
            }
            if let Some(leading) = style.fixed_leading
                && !(0.0..=MAX_FIXED_LEADING).contains(&leading)
            {
                return Err("fixed story leading must be between 0 and 432 px".into());
            }
        }
        let mut ids = BTreeSet::new();
        for frame in &self.frames {
            key(&frame.id)?;
            label(&frame.name)?;
            layout.page_index(&frame.page)?;
            let r = frame.rect;
            if let Some(baseline) = frame.first_baseline
                && !(0.0..=3048.0).contains(&baseline.minimum_mm)
            {
                return Err("first baseline minimum must be between 0 and 3048 mm".into());
            }
            if !ids.insert(frame.id.as_str())
                || ![r.x_mm, r.y_mm, r.width_mm, r.height_mm, r.padding_mm]
                    .iter()
                    .all(|value| value.is_finite())
                || r.x_mm < 0.0
                || r.y_mm < 0.0
                || r.width_mm < 1.0
                || r.height_mm < 1.0
                || r.x_mm + r.width_mm > layout.width_mm + 1e-7
                || r.y_mm + r.height_mm > layout.height_mm + 1e-7
                || r.padding_mm < 0.0
                || r.padding_mm * 2.0 >= r.width_mm.min(r.height_mm)
            {
                return Err(
                    "story frame rectangles and padding must fit inside their publication page"
                        .into(),
                );
            }
            if !(1..=MAX_FRAME_COLUMNS).contains(&frame.column_count) {
                return Err(format!(
                    "story frames need 1 to {MAX_FRAME_COLUMNS} columns"
                ));
            }
            let gutter = frame.column_gutter_mm;
            if !gutter.is_finite()
                || gutter < 0.0
                || (frame.column_count - 1) as f64 * gutter >= r.width_mm - 2.0 * r.padding_mm
            {
                return Err(
                    "column gutters must be nonnegative and leave room for every text column"
                        .into(),
                );
            }
        }
        let mut ids = BTreeSet::new();
        let mut assigned = BTreeSet::new();
        let mut text_bytes = 0;
        for story in &self.stories {
            key(&story.id)?;
            label(&story.name)?;
            self.style(&story.style)?;
            let paragraphs = story.text.split('\n').count();
            runs::validate(&story.runs, story.text.chars().count())?;
            for (&paragraph, style) in &story.paragraph_styles {
                self.style(style)?;
                if !(1..=paragraphs).contains(&paragraph) {
                    return Err(
                        "paragraph style must address an existing one-based paragraph".into(),
                    );
                }
            }
            text_bytes += story.text.len();
            if !ids.insert(story.id.as_str())
                || story.text.chars().count() > MAX_STORY_CHARS
                || text_bytes > MAX_BOOK_BYTES
                || story
                    .text
                    .chars()
                    .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
                || story.frames.len() > MAX_FRAMES
            {
                return Err(format!(
                    "invalid or oversized story; maximum is {MAX_STORY_CHARS} characters, using LF line breaks"
                ));
            }
            for frame in &story.frames {
                self.frame(frame)?;
                if !assigned.insert(frame) {
                    return Err(
                        "a story frame cannot belong to more than one thread or occur twice".into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn apply(&mut self, edit: StoryEdit) -> Result<(), String> {
        match edit {
            StoryEdit::Table { edit } => tables::edit(self, edit)?,
            StoryEdit::AddStyle {
                id,
                name,
                font,
                size,
                leading,
                fixed_leading,
                align,
                fill,
            } => {
                let base = StoryStyle::body();
                self.styles.push(StoryStyle {
                    id,
                    name,
                    font,
                    size: size.unwrap_or(base.size),
                    leading: leading.unwrap_or(base.leading),
                    fixed_leading,
                    align: align.unwrap_or(base.align),
                    fill: fill.unwrap_or(base.fill),
                });
            }
            StoryEdit::SetStyle {
                id,
                name,
                font,
                use_bundled_font,
                size,
                leading,
                fixed_leading,
                align,
                fill,
            } => {
                let pos = find_index(&self.styles, &id, "story style", |item| &item.id)?;
                let style = &mut self.styles[pos];
                if font.is_some() && use_bundled_font {
                    return Err("choose one story font".into());
                }
                if let Some(name) = name {
                    style.name = name;
                }
                if font.is_some() || use_bundled_font {
                    style.font = font;
                }
                if let Some(size) = size {
                    style.size = size;
                }
                if let Some(leading) = leading {
                    style.leading = leading;
                }
                if leading.is_some() || fixed_leading.is_some() {
                    style.fixed_leading = fixed_leading;
                }
                if let Some(align) = align {
                    style.align = align;
                }
                if let Some(fill) = fill {
                    style.fill = fill;
                }
            }
            StoryEdit::RemoveStyle { id } => {
                if id == "body"
                    || self.stories.iter().any(|story| {
                        story.style == id
                            || story.paragraph_styles.values().any(|style| style == &id)
                    })
                {
                    return Err(
                        "reassign stories before removing their style; Body is required".into(),
                    );
                }
                let pos = find_index(&self.styles, &id, "story style", |item| &item.id)?;
                self.styles.remove(pos);
            }
            StoryEdit::AddStory {
                id,
                name,
                text,
                style,
                paragraph_styles,
                runs,
            } => self.stories.push(Story {
                id,
                name,
                text,
                style,
                paragraph_styles,
                runs,
                frames: Vec::new(),
            }),
            StoryEdit::SetStory {
                id,
                name,
                text,
                style,
            } => {
                let pos = self.story_index(&id)?;
                let story = &mut self.stories[pos];
                if let Some(name) = name {
                    story.name = name;
                }
                if let Some(text) = text {
                    if text.chars().count() > MAX_STORY_CHARS {
                        return Err(format!(
                            "story supports at most {MAX_STORY_CHARS} characters"
                        ));
                    }
                    self.index.remap(&story.id, &story.text, &text)?;
                    tables::remap_anchors(&mut self.tables, &story.id, &story.text, &text)?;
                    story.remap_paragraph_styles(&text);
                    story.runs = runs::remap(&story.runs, &story.text, &text);
                    story.text = text;
                }
                if let Some(style) = style {
                    story.style = style;
                }
            }
            StoryEdit::SetStoryRun {
                id,
                start,
                end,
                size,
                fill,
                leading,
                clear_size,
                clear_fill,
                clear_leading,
            } => {
                let position = self.story_index(&id)?;
                let story = &mut self.stories[position];
                story.runs = runs::apply(
                    &story.runs,
                    story.text.chars().count(),
                    start..end,
                    runs::Appearance {
                        size,
                        fill,
                        leading,
                    },
                    (clear_size, clear_fill, clear_leading),
                )?;
            }
            StoryEdit::SetParagraphStyle {
                id,
                paragraph,
                style,
            } => {
                let position = self.story_index(&id)?;
                if let Some(style) = &style {
                    self.style(style)?;
                }
                let story = &mut self.stories[position];
                if !(1..=story.text.split('\n').count()).contains(&paragraph) {
                    return Err(
                        "paragraph style must address an existing one-based paragraph".into(),
                    );
                }
                if let Some(style) = style {
                    story.paragraph_styles.insert(paragraph, style);
                } else {
                    story.paragraph_styles.remove(&paragraph);
                }
            }
            StoryEdit::RemoveStory { id } => {
                let pos = self.story_index(&id)?;
                if self.tables.iter().any(|table| table.story == id) {
                    return Err(
                        "remove the manuscript's tables before deleting the manuscript".into(),
                    );
                }
                self.index.remove_story(&id)?;
                self.stories.remove(pos);
            }
            StoryEdit::AddFrame {
                id,
                name,
                page,
                rect,
                story,
                first_baseline,
                line_spacing,
                column_count,
                column_gutter_mm,
            } => {
                if let Some(story) = story {
                    let pos = self.story_index(&story)?;
                    self.stories[pos].frames.push(id.clone());
                }
                self.frames.push(Frame {
                    id,
                    name,
                    page,
                    rect,
                    first_baseline,
                    line_spacing,
                    column_count,
                    column_gutter_mm,
                });
            }
            StoryEdit::SetFrame {
                id,
                name,
                page,
                rect,
                first_baseline,
                clear_first_baseline,
                line_spacing,
                column_count,
                column_gutter_mm,
            } => {
                if clear_first_baseline && first_baseline.is_some() {
                    return Err("choose a first baseline mode or clear the frame setting".into());
                }
                let pos = self.frame_index(&id)?;
                let frame = &mut self.frames[pos];
                if let Some(name) = name {
                    frame.name = name;
                }
                if let Some(page) = page {
                    frame.page = page;
                }
                if let Some(rect) = rect {
                    frame.rect = rect;
                }
                if clear_first_baseline || first_baseline.is_some() {
                    frame.first_baseline = first_baseline;
                }
                if let Some(spacing) = line_spacing {
                    frame.line_spacing = spacing;
                }
                if let Some(count) = column_count {
                    frame.column_count = count;
                }
                if let Some(gutter) = column_gutter_mm {
                    frame.column_gutter_mm = gutter;
                }
            }
            StoryEdit::RemoveFrame { id } => {
                let pos = self.frame_index(&id)?;
                self.frames.remove(pos);
                if let Some(owner) = self.owner(&id) {
                    self.stories[owner].frames.retain(|frame| frame != &id);
                }
            }
            StoryEdit::AttachFrame { story, id } => {
                self.frame(&id)?;
                if self.owner(&id).is_some() {
                    return Err("unlink the frame before assigning it to a story".into());
                }
                let story = self.story_index(&story)?;
                self.stories[story].frames.push(id);
            }
            StoryEdit::LinkFrame { from, to } => {
                self.frame(&from)?;
                self.frame(&to)?;
                if self.owner(&to).is_some() {
                    return Err(
                        "unlink the destination frame before adding it to this thread".into(),
                    );
                }
                let owner = self
                    .owner(&from)
                    .ok_or("link from a frame that already belongs to a story")?;
                let frames = &mut self.stories[owner].frames;
                let from = find_index(frames, &from, "thread frame", String::as_str)?;
                frames.insert(from + 1, to);
            }
            StoryEdit::UnlinkFrame { id } => {
                let owner = self.owner(&id).ok_or("frame is not linked to a story")?;
                self.stories[owner].frames.retain(|frame| frame != &id);
            }
            StoryEdit::MoveFrame { id, at } => {
                let owner = self.owner(&id).ok_or("frame is not linked to a story")?;
                let frames = &mut self.stories[owner].frames;
                if !(1..=frames.len()).contains(&at) {
                    return Err("story frame position is out of range".into());
                }
                let previous = find_index(frames, &id, "thread frame", String::as_str)?;
                let frame = frames.remove(previous);
                frames.insert(at - 1, frame);
            }
        }
        self.flow = FlowCache::default();
        Ok(())
    }

    pub(super) fn exchange_tables(&self) -> &[Table] {
        &self.tables
    }

    pub(super) fn install_exchange_tables(&mut self, tables: Vec<Table>) {
        self.tables = tables;
        self.flow = FlowCache::default();
    }

    pub(super) fn layout(
        &self,
        fonts: &FontPool,
        geometry: WrapGeometry,
    ) -> Result<std::sync::Arc<Flow>, String> {
        let cache_error = || "publication text cache is unavailable".to_owned();
        if let Some(hit) = self.flow.lock().map_err(|_| cache_error())?.as_ref()
            && hit.geometry == geometry
        {
            return hit.result.clone();
        }
        let result = flow::compose(self, fonts, &geometry).map(std::sync::Arc::new);
        *self.flow.lock().map_err(|_| cache_error())? = Some(flow::CachedFlow {
            geometry,
            result: result.clone(),
        });
        result
    }

    pub(super) fn inspect(&self, layout: &Publication, flow: &Flow) -> Value {
        let mut stories = Vec::new();
        for story in &self.stories {
            let report = &flow.stories[&story.id];
            let start = report.consumed;
            let mut view = serde_json::to_value(story).expect("story is serializable");
            view["overset"] = json!({
                "characters":story.text[start..].chars().count(),
                "start":story.text[..start].chars().count(),
                "text":&story.text[start..],
                "reason":report.reason,
                "table_rows":report.table_rows,
                "table_cells":report.table_cells,
            });
            stories.push(view);
        }
        let frames = self
            .frames
            .iter()
            .map(|frame| {
                let mut view = serde_json::to_value(frame).expect("story frame is serializable");
                if frame.column_count > 1 {
                    view["column_gutter_mm"] = json!(frame.column_gutter_mm);
                }
                if let Some(owner) = self.owner(&frame.id) {
                    let story = &self.stories[owner];
                    let report = &flow.frames[&frame.id];
                    let composed = &report.total;
                    view["story"] = json!(story.id);
                    view["range"] = json!({
                        "start":story.text[..composed.start].chars().count(),
                        "end":story.text[..composed.end].chars().count(),
                    });
                    view["visible_text"] = json!(&story.text[composed.start..composed.end]);
                    view["lines"] = json!(composed.lines);
                    view["fragments"] = json!(composed.fragments);
                    view["blocked_rows"] = json!(composed.blocked_rows);
                    if !report.columns.is_empty() {
                        let mut offset = story.text[..composed.start].chars().count();
                        view["column_flows"] = json!(
                            report
                                .columns
                                .iter()
                                .enumerate()
                                .map(|(index, column)| {
                                    let text = &story.text[column.start..column.end];
                                    let start = offset;
                                    offset += text.chars().count();
                                    json!({
                                        "column":index+1,
                                        "range":{"start":start,"end":offset},
                                        "visible_text":text,
                                        "lines":column.lines,
                                        "fragments":column.fragments,
                                        "blocked_rows":column.blocked_rows,
                                    })
                                })
                                .collect::<Vec<_>>()
                        );
                    }
                }
                view
            })
            .collect::<Vec<_>>();
        let tables = self
            .tables
            .iter()
            .map(|table| {
                let mut view = serde_json::to_value(table).expect("table is serializable");
                view["flow"] = flow.table_report(&table.id);
                view
            })
            .collect::<Vec<_>>();
        let mut result = json!({"styles":self.styles,"stories":stories,"frames":frames,"tables":tables,"overset":flow.overset()});
        if !self.index.is_empty() {
            result["index"] = self.index.inspect(layout, flow);
        }
        result
    }
}

impl Document {
    pub(crate) fn edit_publication_story(&mut self, edit: StoryEdit) -> Result<(), String> {
        self.edit_publication_story_batch([edit])
    }

    pub(super) fn edit_publication_story_batch(
        &mut self,
        edits: impl IntoIterator<Item = StoryEdit>,
    ) -> Result<(), String> {
        let layout = self
            .publication
            .as_mut()
            .ok_or("start a publication before adding stories")?;
        for edit in edits {
            layout.stories.apply(edit)?;
        }
        layout.stories.validate(layout, &self.font_assets)?;
        let layout = self
            .publication
            .as_ref()
            .expect("publication is being edited");
        PublicationScene::new(self, layout)?.story_flow(layout)?;
        Ok(())
    }

    /// Returns the count of overset manuscripts and characters for a publication page.
    pub fn publication_page_overset(&self, page: &str) -> Result<Option<(usize, usize)>, String> {
        let Some(layout) = &self.publication else {
            return Ok(None);
        };
        if layout.page_index(page).is_err() {
            return Ok(None);
        }
        let flow = PublicationScene::new(self, layout)?.story_flow(layout)?;
        let (stories, characters) = flow
            .stories
            .values()
            .filter(|report| report.remaining > 0)
            .fold((0, 0), |(stories, characters), report| {
                (stories + 1, characters + report.remaining)
            });
        Ok((characters > 0).then_some((stories, characters)))
    }

    /// Returns manuscript and table overflow for a managed publication page.
    pub fn publication_overflow(&self, page: &str) -> Result<Option<PublicationOverset>, String> {
        let Some(layout) = self
            .publication
            .as_ref()
            .filter(|layout| layout.page_index(page).is_ok())
        else {
            return Ok(None);
        };
        let overflow = PublicationScene::new(self, layout)?
            .story_flow(layout)?
            .overset();
        Ok(overflow.any().then_some(overflow))
    }

    /// Returns saved manuscripts, styles, frame order, and exact overset text.
    pub fn publication_stories(&self) -> Result<Value, String> {
        let layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?;
        let flow = PublicationScene::new(self, layout)?.story_flow(layout)?;
        Ok(layout.stories.inspect(layout, &flow))
    }
}
