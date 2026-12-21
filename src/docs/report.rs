use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{Docs, Paragraph, ParagraphStyle, validate_id};
use crate::Document;

pub(super) mod exchange;
mod index;
mod layout;
pub use index::{IndexPage, IndexRead, ReportIndex, ReportIndexMark};
mod paint;
mod reading;
mod sources;
pub use reading::{ReadingScript, ReadingUnit};
mod watermark;

pub use sources::{Bibliography, ReportSources, SourceRead};
pub use watermark::{ReportWatermark, WatermarkTypeface};

pub use layout::{
    ContentsEntry, ContentsRead, ReportBlock, ReportLocations, ReportPage, ReportPageInfo,
    ReportRead, ReportResolution,
};

const MAX_ITEMS: usize = 128;
const MAX_CELLS: usize = 8192;
const MAX_TABLE_BYTES: usize = 512 * 1024;
const MAX_CELL_BYTES: usize = 4096;
const MAX_PAGES: usize = 256;
const MAX_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReportPaper {
    pub width: f32,
    pub height: f32,
    pub margin: f32,
}

impl Default for ReportPaper {
    fn default() -> Self {
        Self {
            width: 612.0,
            height: 792.0,
            margin: 54.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportFont {
    #[default]
    Sans,
    Serif,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReportStyle {
    pub name: String,
    pub font: ReportFont,
    pub size: f32,
    pub leading: f32,
    pub after: f32,
    pub color: String,
    pub align: ReportAlign,
}

impl Default for ReportStyle {
    fn default() -> Self {
        Self {
            name: String::new(),
            font: ReportFont::Sans,
            size: 11.0,
            leading: 15.0,
            after: 7.0,
            color: "#20262c".into(),
            align: ReportAlign::Left,
        }
    }
}

impl ReportStyle {
    fn preset(style: ParagraphStyle) -> Self {
        let mut result = Self::default();
        let size = match style {
            ParagraphStyle::Heading1 => 26.0,
            ParagraphStyle::Heading2 => 20.0,
            ParagraphStyle::Heading3 => 15.0,
            ParagraphStyle::Normal | ParagraphStyle::Quote => return result,
        };
        result.font = ReportFont::Serif;
        result.size = size;
        result.leading = size * 1.25;
        result.after = size * 0.35;
        result
    }

    fn validate(&self) -> Result<(), String> {
        check_text(&self.name, 128)?;
        if self.name.trim().is_empty() {
            return Err("report style needs a name".into());
        }
        if !within(self.size, 6.0, 72.0)
            || !within(self.leading, self.size, 108.0)
            || !within(self.after, 0.0, 96.0)
        {
            return Err("invalid report style size, leading or following space".into());
        }
        if self.color.len() != 7
            || !self.color.starts_with('#')
            || !self.color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err("report style color must be #RRGGBB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportNumbering {
    #[default]
    Decimal,
    LowerRoman,
    UpperRoman,
    LowerLetter,
    UpperLetter,
    None,
}

impl ReportNumbering {
    fn label(self, mut value: usize) -> String {
        match self {
            Self::None => String::new(),
            Self::Decimal => value.to_string(),
            Self::LowerLetter | Self::UpperLetter => {
                let mut letters = Vec::new();
                let alphabet = if matches!(self, Self::LowerLetter) {
                    b'a'
                } else {
                    b'A'
                };
                while value > 0 {
                    value -= 1;
                    letters.push(char::from(alphabet + (value % 26) as u8));
                    value /= 26;
                }
                letters.into_iter().rev().collect()
            }
            Self::LowerRoman | Self::UpperRoman => {
                let mut label = String::new();
                for (count, digit) in [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ] {
                    while value >= count {
                        label.push_str(digit);
                        value -= count;
                    }
                }
                if matches!(self, Self::LowerRoman) {
                    label.make_ascii_lowercase();
                }
                label
            }
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReportSection {
    pub start: Option<String>,
    pub header: String,
    pub footer: String,
    pub numbering: ReportNumbering,
    pub start_number: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_automatic_page_number: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportTable {
    pub after: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub header: bool,
    #[serde(default = "default_row_height")]
    pub row_height: f32,
    pub rows: Vec<Vec<String>>,
}

fn default_row_height() -> f32 {
    22.0
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportReferenceFormat {
    Text,
    Page,
    Number,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportReference {
    pub paragraph: String,
    pub target: String,
    #[serde(default)]
    pub table: bool,
    pub format: ReportReferenceFormat,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportNoteKind {
    Footnote,
    Endnote,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportNote {
    pub kind: ReportNoteKind,
    pub paragraph: String,
    pub offset: usize,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContentsLeader {
    #[default]
    Dot,
    Hyphen,
    Underscore,
    None,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReportContents {
    pub before: Option<String>,
    pub title: String,
    pub levels: u8,
    pub page_numbers: bool,
    pub leader: ContentsLeader,
}

impl Default for ReportContents {
    fn default() -> Self {
        Self {
            before: None,
            title: "Contents".into(),
            levels: 3,
            page_numbers: true,
            leader: ContentsLeader::Dot,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub paper: ReportPaper,
    pub styles: BTreeMap<String, ReportStyle>,
    pub assignments: BTreeMap<String, String>,
    pub sections: BTreeMap<String, ReportSection>,
    pub tables: BTreeMap<String, ReportTable>,
    pub references: BTreeMap<String, ReportReference>,
    pub reference_order: Vec<String>,
    pub table_order: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, ReportNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<ReportContents>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<ReportIndex>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub index_marks: BTreeMap<String, ReportIndexMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watermark: Option<ReportWatermark>,
    #[serde(default, skip_serializing_if = "ReportSources::is_empty")]
    pub source_registry: ReportSources,
}

impl Report {
    fn new(paper: ReportPaper) -> Self {
        Self {
            paper,
            styles: BTreeMap::new(),
            assignments: BTreeMap::new(),
            sections: BTreeMap::from([("main".into(), ReportSection::default())]),
            tables: BTreeMap::new(),
            references: BTreeMap::new(),
            reference_order: Vec::new(),
            table_order: Vec::new(),
            notes: BTreeMap::new(),
            contents: None,
            index: None,
            index_marks: BTreeMap::new(),
            watermark: None,
            source_registry: ReportSources::default(),
        }
    }

    pub(super) fn validate(
        &self,
        ids: &HashSet<&String>,
        paragraphs: &[Paragraph],
    ) -> Result<(), String> {
        self.source_registry.validate(ids)?;
        index::validate(self, ids)?;
        let ReportPaper {
            width,
            height,
            margin,
        } = self.paper;
        if !within(width, 144.0, 2000.0)
            || !within(height, 144.0, 2000.0)
            || !within(margin, 24.0, (width.min(height) - 96.0) / 2.0)
        {
            return Err("report paper needs 144–2000 point dimensions and at least 96 points of usable width and height".into());
        }
        if let Some(watermark) = &self.watermark {
            watermark.validate()?;
        }
        for length in [
            self.styles.len(),
            self.sections.len(),
            self.tables.len(),
            self.references.len(),
        ] {
            if length > MAX_ITEMS {
                return Err(format!(
                    "reports support at most {MAX_ITEMS} styles, sections, tables and references each"
                ));
            }
        }
        for key in self
            .styles
            .keys()
            .chain(self.sections.keys())
            .chain(self.tables.keys())
            .chain(self.references.keys())
        {
            validate_id(key)?;
        }
        for style in self.styles.values() {
            style.validate()?;
        }
        for (paragraph, style) in &self.assignments {
            require_paragraph(ids, paragraph)?;
            if !self.styles.contains_key(style) {
                return Err(format!("unknown report style {style:?}"));
            }
        }
        let mut starts = HashSet::new();
        if !self.sections.contains_key("main") {
            return Err("report is missing its main section".into());
        }
        for (id, section) in &self.sections {
            match (id.as_str(), &section.start) {
                ("main", None) => (),
                ("main", Some(_)) | (_, None) => {
                    return Err("only the main section has no start paragraph".into());
                }
                (_, Some(start)) => {
                    require_paragraph(ids, start)?;
                    if !starts.insert(start) {
                        return Err(format!("multiple sections start at paragraph {start:?}"));
                    }
                }
            }
            check_text(&section.header, 256)?;
            check_text(&section.footer, 256)?;
            if section
                .start_number
                .is_some_and(|number| !(1..=32767).contains(&number))
            {
                return Err("section page numbers must start within 1–32767".into());
            }
        }
        validate_order(&self.table_order, &self.tables)?;
        validate_order(&self.reference_order, &self.references)?;
        let mut cells = 0;
        let mut bytes = 0;
        for table in self.tables.values() {
            require_paragraph(ids, &table.after)?;
            check_text(&table.caption, 256)?;
            let columns = table.rows.first().map_or(0, Vec::len);
            if !(1..=16).contains(&columns) || !within(table.row_height, 12.0, 144.0) {
                return Err("table needs 1–16 columns and a row height of 12–144 points".into());
            }
            if table.header && table.rows.len() < 2 {
                return Err("table with a repeating header needs at least one body row".into());
            }
            for row in &table.rows {
                if row.len() != columns {
                    return Err("table rows must have equal column counts".into());
                }
                cells += row.len();
                for cell in row {
                    check_text(cell, MAX_CELL_BYTES)?;
                    bytes += cell.len();
                }
                if cells > MAX_CELLS || bytes > MAX_TABLE_BYTES {
                    return Err("report tables exceed 8192 cells or 512 KiB of text".into());
                }
            }
        }
        for reference in self.references.values() {
            require_paragraph(ids, &reference.paragraph)?;
            if reference.table {
                if !self.tables.contains_key(&reference.target) {
                    return Err(format!("unknown target table {:?}", reference.target));
                }
            } else {
                require_paragraph(ids, &reference.target)?;
                if matches!(reference.format, ReportReferenceFormat::Number) {
                    return Err("number references require a table target".into());
                }
            }
            check_text(&reference.prefix, 256)?;
            check_text(&reference.suffix, 256)?;
        }
        if let Some(contents) = &self.contents {
            if let Some(before) = &contents.before {
                require_paragraph(ids, before)?;
            }
            check_text(&contents.title, 1024)?;
            if !(1..=3).contains(&contents.levels) {
                return Err("table of contents must show 1 to 3 heading levels".into());
            }
        }
        if self.notes.len() > MAX_ITEMS {
            return Err(format!("reports support at most {MAX_ITEMS} notes"));
        }
        for (id, note) in &self.notes {
            validate_id(id)?;
            let paragraph = paragraphs
                .iter()
                .find(|p| p.id == note.paragraph)
                .ok_or_else(|| {
                    format!(
                        "unknown paragraph {:?} for report note {id:?}",
                        note.paragraph
                    )
                })?;
            if note.offset > paragraph.text.chars().count() {
                return Err(format!(
                    "report note {id:?} offset exceeds the paragraph's Unicode scalar length"
                ));
            }
            if note.text.len() > MAX_CELL_BYTES
                || note.text.split('\n').count() > 32
                || note.text.contains(super::SOFT_LINE_BREAK)
                || note
                    .text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                return Err(format!(
                    "report note {id:?} needs at most 32 plain paragraphs and {MAX_CELL_BYTES} bytes"
                ));
            }
        }
        Ok(())
    }

    fn notes_at(&self, paragraph: &str) -> Vec<(&str, &ReportNote)> {
        let mut notes = self
            .notes
            .iter()
            .filter(|(_, note)| note.paragraph == paragraph)
            .map(|(id, note)| (id.as_str(), note))
            .collect::<Vec<_>>();
        notes.sort_by_key(|(_, note)| note.offset);
        notes
    }

    fn rebase_note_span(
        &mut self,
        paragraph: &str,
        start: usize,
        old_end: usize,
        new_end: usize,
    ) -> Result<(), String> {
        if let Some((id, _)) = self.notes.iter().find(|(_, note)| {
            note.paragraph == paragraph && start < note.offset && note.offset < old_end
        }) {
            return Err(format!(
                "edit crosses report note {id:?}; move or remove its anchor first"
            ));
        }
        for note in self
            .notes
            .values_mut()
            .filter(|note| note.paragraph == paragraph && note.offset >= old_end)
        {
            note.offset = new_end + (note.offset - old_end);
        }
        Ok(())
    }
}

fn within(value: f32, min: f32, max: f32) -> bool {
    (min..=max).contains(&value)
}

fn check_text(value: &str, max: usize) -> Result<(), String> {
    if value.len() > max || value.chars().any(char::is_control) {
        return Err(format!(
            "report text must have at most {max} UTF-8 bytes and contain no control characters"
        ));
    }
    Ok(())
}

fn require_paragraph(ids: &HashSet<&String>, id: &String) -> Result<(), String> {
    if !ids.contains(id) {
        return Err(format!(
            "report uses missing paragraph {id:?}. Remove or update its report settings first."
        ));
    }
    Ok(())
}

fn validate_order<T>(order: &[String], values: &BTreeMap<String, T>) -> Result<(), String> {
    if order.len() != values.len()
        || order.iter().collect::<HashSet<_>>().len() != order.len()
        || order.iter().any(|id| !values.contains_key(id))
    {
        return Err("invalid report element order".into());
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum ReportEdit {
    SetPaper {
        paper: ReportPaper,
    },
    SetStyle {
        id: String,
        style: ReportStyle,
    },
    ApplyStyle {
        paragraph: String,
        style: Option<String>,
    },
    RemoveStyle {
        id: String,
    },
    SetSection {
        id: String,
        section: ReportSection,
    },
    RemoveSection {
        id: String,
    },
    SetTable {
        id: String,
        table: ReportTable,
    },
    RemoveTable {
        id: String,
    },
    SetReference {
        id: String,
        reference: ReportReference,
    },
    RemoveReference {
        id: String,
    },
    SetNote {
        id: String,
        note: ReportNote,
    },
    RemoveNote {
        id: String,
    },
    SetContents {
        contents: ReportContents,
    },
    RemoveContents,
    SetIndex {
        index: ReportIndex,
    },
    RemoveIndex,
    SetIndexMark {
        id: String,
        mark: ReportIndexMark,
    },
    RemoveIndexMark {
        id: String,
    },
    SetWatermark {
        watermark: ReportWatermark,
    },
    RemoveWatermark,
    EditSources {
        edits: Vec<sources::SourceEdit>,
    },
}

impl ReportEdit {
    pub(crate) fn changes_index(&self) -> bool {
        matches!(
            self,
            Self::SetIndex { .. }
                | Self::RemoveIndex
                | Self::SetIndexMark { .. }
                | Self::RemoveIndexMark { .. }
        )
    }
}

impl Docs {
    fn report(&self) -> Result<&Report, String> {
        self.report
            .as_ref()
            .ok_or_else(|| "start a report with docs start-report".into())
    }

    pub(super) fn require_legacy_doc(&self) -> Result<(), String> {
        if self.report.is_some() {
            return Err("this format cannot preserve report layout and structure. Use docs export-report for a printable PDF.".into());
        }
        Ok(())
    }

    pub(super) fn rebase_notes(
        &mut self,
        paragraph: &str,
        old: &str,
        new: &str,
    ) -> Result<(), String> {
        if old != new && self.report.is_some() {
            let (start, old_end, new_end) = super::review::changed_span(old, new);
            self.rebase_report_note_span(paragraph, start, old_end, new_end)?;
        }
        Ok(())
    }

    pub(super) fn rebase_report_note_span(
        &mut self,
        paragraph: &str,
        start: usize,
        old_end: usize,
        new_end: usize,
    ) -> Result<(), String> {
        if let Some(report) = &mut self.report {
            report.rebase_note_span(paragraph, start, old_end, new_end)?;
        }
        Ok(())
    }

    pub(super) fn require_no_contents_anchor(&self, paragraph: &str) -> Result<(), String> {
        if self
            .report
            .as_ref()
            .and_then(|report| report.contents.as_ref())
            .and_then(|contents| contents.before.as_deref())
            == Some(paragraph)
        {
            return Err(
                "move or remove the table of contents before deleting its anchor paragraph".into(),
            );
        }
        Ok(())
    }

    pub(super) fn require_no_report_index_mark(&self, paragraph: &str) -> Result<(), String> {
        if let Some(report) = &self.report
            && let Some((id, _)) = report
                .index_marks
                .iter()
                .find(|(_, mark)| mark.paragraph == paragraph)
        {
            return Err(format!(
                "move or remove index mark {id:?} before deleting its paragraph"
            ));
        }
        Ok(())
    }

    pub(super) fn require_no_report_notes(&self, paragraph: &str) -> Result<(), String> {
        if let Some(report) = &self.report
            && let Some((id, _)) = report
                .notes
                .iter()
                .find(|(_, note)| note.paragraph == paragraph)
        {
            return Err(format!(
                "move or remove report note {id:?} before deleting its paragraph"
            ));
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn edit_report(&mut self, edit: ReportEdit) -> Result<(), String> {
        let docs = self
            .docs
            .as_mut()
            .ok_or("report editing requires a Docs document")?;
        if let ReportEdit::SetPaper { paper } = edit {
            match &mut docs.report {
                Some(report) => report.paper = paper,
                None => docs.report = Some(Report::new(paper)),
            }
        } else {
            let report = docs
                .report
                .as_mut()
                .ok_or("start a report with docs start-report")?;
            match edit {
                ReportEdit::SetPaper { .. } => unreachable!(),
                ReportEdit::SetStyle { id, style } => {
                    report.styles.insert(id, style);
                }
                ReportEdit::ApplyStyle { paragraph, style } => {
                    docs.paragraphs
                        .iter()
                        .find(|entry| entry.id == paragraph)
                        .ok_or("unknown report paragraph")?;
                    if let Some(style) = style {
                        report.assignments.insert(paragraph, style);
                    } else {
                        report.assignments.remove(&paragraph);
                    }
                }
                ReportEdit::RemoveStyle { id } => {
                    remove(&mut report.styles, &id)?;
                }
                ReportEdit::SetSection { id, section } => {
                    report.sections.insert(id, section);
                }
                ReportEdit::RemoveSection { id } => {
                    remove(&mut report.sections, &id)?;
                }
                ReportEdit::SetTable { id, table } => {
                    insert(&mut report.tables, &mut report.table_order, id, table);
                }
                ReportEdit::RemoveTable { id } => {
                    remove(&mut report.tables, &id)?;
                    report.table_order.retain(|item| item != &id);
                }
                ReportEdit::SetReference { id, reference } => {
                    insert(
                        &mut report.references,
                        &mut report.reference_order,
                        id,
                        reference,
                    );
                }
                ReportEdit::RemoveReference { id } => {
                    remove(&mut report.references, &id)?;
                    report.reference_order.retain(|item| item != &id);
                }
                ReportEdit::SetNote { id, note } => {
                    docs.review.require_editable(&note.paragraph)?;
                    if let Some(previous) = report.notes.get(&id) {
                        docs.review.require_editable(&previous.paragraph)?;
                    }
                    report.notes.insert(id, note);
                }
                ReportEdit::RemoveNote { id } => {
                    if let Some(previous) = report.notes.get(&id) {
                        docs.review.require_editable(&previous.paragraph)?;
                    }
                    remove(&mut report.notes, &id)?;
                }
                ReportEdit::SetContents { contents } => {
                    report.contents = Some(contents);
                }
                ReportEdit::RemoveContents => {
                    report
                        .contents
                        .take()
                        .ok_or("report has no table of contents")?;
                }
                ReportEdit::SetIndex { index } => report.index = Some(index),
                ReportEdit::RemoveIndex => {
                    report
                        .index
                        .take()
                        .ok_or("report has no alphabetical index")?;
                }
                ReportEdit::SetIndexMark { id, mark } => {
                    docs.review.require_editable(&mark.paragraph)?;
                    if let Some(previous) = report.index_marks.get(&id) {
                        docs.review.require_editable(&previous.paragraph)?;
                    }
                    report.index_marks.insert(id, mark);
                }
                ReportEdit::RemoveIndexMark { id } => {
                    if let Some(mark) = report.index_marks.get(&id) {
                        docs.review.require_editable(&mark.paragraph)?;
                    }
                    remove(&mut report.index_marks, &id)?;
                }
                ReportEdit::SetWatermark { watermark } => {
                    report.watermark = Some(watermark);
                }
                ReportEdit::EditSources { edits } => {
                    report.source_registry.edit(edits, &docs.review)?;
                }
                ReportEdit::RemoveWatermark => {
                    report
                        .watermark
                        .take()
                        .ok_or("report has no text watermark")?;
                }
            }
        }
        // The shared batch validates the complete candidate, allowing related edits in one revision.
        Ok(())
    }

    /// Returns the saved document-wide text watermark, when configured.
    pub fn report_watermark(&self) -> Option<&ReportWatermark> {
        self.docs.as_ref()?.report.as_ref()?.watermark.as_ref()
    }

    /// Reads report settings and live page locations. Page indexes are one-based.
    pub fn read_report(&self, page: Option<usize>) -> Result<ReportRead, String> {
        let docs = self.docs()?;
        let report = docs.report()?;
        layout::paginate(report, &docs.paragraphs)?.read(report, page)
    }

    /// Produces the selected one-based report page as SVG.
    pub fn render_report_page(&self, page: usize) -> Result<String, String> {
        let docs = self.docs()?;
        let report = docs.report()?;
        paint::svg(
            report,
            layout::paginate(report, &docs.paragraphs)?.page(page)?,
        )
    }

    /// Produces a searchable PDF using the same pagination as the preview.
    pub fn export_report_pdf(&self) -> Result<Vec<u8>, String> {
        let docs = self.docs()?;
        let report = docs.report()?;
        paint::pdf(report, &layout::paginate(report, &docs.paragraphs)?)
    }
}

fn insert<T>(values: &mut BTreeMap<String, T>, order: &mut Vec<String>, id: String, value: T) {
    if !values.contains_key(&id) {
        order.push(id.clone());
    }
    values.insert(id, value);
}

fn remove<T>(values: &mut BTreeMap<String, T>, id: &str) -> Result<(), String> {
    values
        .remove(id)
        .map(|_| ())
        .ok_or_else(|| format!("unknown report ID {id:?}"))
}

#[cfg(test)]
mod tests;
