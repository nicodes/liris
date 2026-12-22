use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Document, valid_layer_id};

pub(crate) mod compare;
mod docx;
pub mod find;
mod grid;
pub use grid::ODS_MEDIA_TYPE;
pub use grid::XLSM_VBA_MAX_BYTES;
pub(crate) use grid::{
    AddHighlightRule, ChartEdit, DistinctRows, FillDown, FormatRange, GroupSubtotals,
    Input as GridInput, PivotEdit, SetFreezePanes, SetListValidation, SetRangeFilter, SheetImport,
    SheetViewEdit, SortRange, SparklineEdit, SplitColumn, TableEdit,
};
pub use grid::{
    DELIMITED_IMPORT_MAX_BYTES, Delimiter, GRID_MAX_CELLS, GRID_MAX_CHART_CATEGORIES,
    GRID_MAX_CHART_LABEL_CHARS, GRID_MAX_CHART_SERIES, GRID_MAX_CHART_TITLE_BYTES, GRID_MAX_CHARTS,
    GRID_MAX_COLUMNS, GRID_MAX_DECIMALS, GRID_MAX_INPUT_BYTES, GRID_MAX_ROWS, GRID_MAX_SHEETS,
    GRID_MAX_STYLED_CELLS, GRID_MAX_TOTAL_INPUT_BYTES,
};
pub use grid::{GRID_MAX_PIVOTS, MergeFormat, MergeRecipientQuery, XLSX_IMPORT_MAX_BYTES};
pub use grid::{
    GRID_MAX_TABLE_HEADER_BYTES, GRID_MAX_TABLE_NAME_BYTES, GRID_MAX_TABLES, GRID_TABLE_STYLES,
};
pub(crate) mod format_painter;
mod inline;
pub(crate) mod pdf;
mod photo_contact_sheet;
mod photo_print_layout;
pub(crate) mod text_fragment;
pub use photo_contact_sheet::{
    PhotoContactSheetOptions, PhotoContactSheetPaper, PhotoContactSheetPlan,
};
pub(crate) mod report;
mod review;
pub(crate) mod structure;
pub(crate) use review::{AddComment, DecideReview, ProposeParagraph, ReplyComment};
pub(crate) mod slides;
pub use docx::DOCX_IMPORT_MAX_BYTES;
use inline::{
    MAX_DOCS_RUNS, canonicalize, check_limit, deserialize_runs, format_runs, preserve_runs,
};
pub(crate) use inline::{Marks, Run};
pub(crate) use slides::CommentEdit;
pub use slides::footer::SlideFooter;
pub(crate) use slides::links::SlideLinkEdit;
pub(super) use slides::strip_media as strip_slide_media;
pub use slides::{
    MAX_DECK_TEXT_BYTES, MAX_SLIDE_FIELD_BYTES, MAX_SLIDE_TITLE_BYTES, MAX_SLIDES,
    OUTLINE_MAX_BYTES, PDF_MAX_BYTES, PPTX_IMPORT_MAX_BYTES, PPTX_MAX_BYTES, PhotoSlideLayout,
    PhotoSlidesOptions, PowerPointFormat, SLIDE_AV_MAX_BYTES, SLIDE_GIF_MAX_SECONDS,
    SLIDE_GIF_MAX_WIDTH, SLIDE_GIF_MIN_SECONDS, SLIDE_GIF_MIN_WIDTH, SLIDE_IMAGE_MAX_SCALE,
    SLIDE_IMAGES_MAX_BYTES, SLIDE_IMAGES_MAX_PIXELS, SLIDE_PICTURE_MAX_BYTES, SlideGifInfo,
    SlideGifOptions, SlideImageFormat, SlideImagesOptions, SlidePaper, SlidePdfInfo,
    SlidePdfLayout, SlidePdfOptions, SlideTimingEdit,
};
pub(crate) use slides::{
    MasterEdit, MediaEdit, OutlineImport, Playback, SlideAvEdit, SlidePatch, SlideTheme,
};

/// Maximum supported size of a plain text import, in bytes.
pub const TXT_IMPORT_MAX_BYTES: usize = 1024 * 1024;
const MAX_PARAGRAPHS: usize = 4096;
const SOFT_LINE_BREAK: char = '\u{2028}';
const MAX_PARAGRAPH_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Docs {
    paragraphs: Vec<Paragraph>,
    #[serde(default, skip_serializing_if = "review::Review::is_empty")]
    review: review::Review,
    #[serde(
        default,
        deserialize_with = "grid::deserialize_sheets",
        skip_serializing_if = "Vec::is_empty"
    )]
    sheets: Vec<grid::Sheet>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    deck: Option<slides::Deck>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    report: Option<report::Report>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    workbook_macros: Option<grid::WorkbookMacros>,
    #[serde(skip)]
    grid_cache: grid::GridCache,
    #[serde(skip)]
    grid_dirty: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Paragraph {
    id: String,
    text: String,
    #[serde(default)]
    style: ParagraphStyle,
    #[serde(
        default,
        deserialize_with = "deserialize_runs",
        skip_serializing_if = "Vec::is_empty"
    )]
    runs: Vec<Run>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    page_break_after: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ParagraphStyle {
    #[default]
    Normal,
    #[serde(rename = "heading-1")]
    Heading1,
    #[serde(rename = "heading-2")]
    Heading2,
    #[serde(rename = "heading-3")]
    Heading3,
    Quote,
}

impl ParagraphStyle {
    fn heading_level(self) -> Option<u8> {
        match self {
            Self::Heading1 => Some(1),
            Self::Heading2 => Some(2),
            Self::Heading3 => Some(3),
            Self::Normal | Self::Quote => None,
        }
    }

    fn markdown_prefix(self) -> &'static str {
        match self {
            Self::Normal => "",
            Self::Heading1 => "# ",
            Self::Heading2 => "## ",
            Self::Heading3 => "### ",
            Self::Quote => "> ",
        }
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if !valid_layer_id(id) {
        return Err(format!("invalid paragraph ID {id:?}"));
    }
    Ok(())
}

fn validate_text(text: &str) -> Result<(), String> {
    if text.len() > MAX_PARAGRAPH_BYTES {
        return Err(format!(
            "paragraph text exceeds {MAX_PARAGRAPH_BYTES} UTF-8 bytes"
        ));
    }
    if text
        .chars()
        .any(|character| character != '\t' && character.is_control())
    {
        return Err("paragraph text cannot contain line breaks or control characters".into());
    }
    Ok(())
}

fn runs_limit() -> String {
    format!("document exceeds the {MAX_DOCS_RUNS} inline run limit")
}

impl Paragraph {
    fn apply_patch(
        &mut self,
        text: Option<String>,
        style: Option<ParagraphStyle>,
        runs: Option<Vec<Run>>,
    ) -> Result<(), String> {
        if text.is_none() && style.is_none() && runs.is_none() {
            return Err("paragraph edit requires text, style or runs".into());
        }
        if let Some(text) = text {
            validate_text(&text)?;
            if runs.is_none() {
                self.runs = preserve_runs(&self.text, &text, &self.runs);
            }
            self.text = text;
        }
        if let Some(runs) = runs {
            self.runs = canonicalize(runs)?;
        }
        self.validate_runs()?;
        if let Some(style) = style {
            self.style = style;
        }
        Ok(())
    }

    fn validate_runs(&self) -> Result<(), String> {
        check_limit(&self.runs)?;
        if self
            .runs
            .last()
            .is_some_and(|last| last.end > self.text.chars().count())
        {
            return Err(format!(
                "inline run exceeds paragraph {:?} scalar length",
                self.id
            ));
        }
        Ok(())
    }
}

fn paragraph_limit() -> String {
    format!("document exceeds the {MAX_PARAGRAPHS} paragraph limit")
}

impl Docs {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.paragraphs.len() > MAX_PARAGRAPHS {
            return Err(paragraph_limit());
        }
        if self
            .paragraphs
            .iter()
            .map(|paragraph| paragraph.text.len())
            .sum::<usize>()
            > TXT_IMPORT_MAX_BYTES
        {
            return Err(format!(
                "document text exceeds {TXT_IMPORT_MAX_BYTES} UTF-8 bytes"
            ));
        }
        if self
            .paragraphs
            .iter()
            .map(|paragraph| paragraph.runs.len())
            .sum::<usize>()
            > MAX_DOCS_RUNS
        {
            return Err(runs_limit());
        }
        let mut ids = HashSet::with_capacity(self.paragraphs.len());
        for paragraph in &self.paragraphs {
            validate_id(&paragraph.id)?;
            validate_text(&paragraph.text)?;
            paragraph.validate_runs()?;
            if !ids.insert(&paragraph.id) {
                return Err(format!("duplicate paragraph ID {:?}", paragraph.id));
            }
        }
        self.review.validate(&self.paragraphs)?;
        if let Some(macros) = &self.workbook_macros {
            macros.validate(&self.sheets)?;
        }
        if let Some(report) = &self.report {
            report.validate(&ids, &self.paragraphs)?;
        }
        if let Some(deck) = &self.deck {
            deck.validate()?;
        }
        Ok(())
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        validate_id(id)?;
        self.paragraphs
            .iter()
            .position(|paragraph| paragraph.id == id)
            .ok_or_else(|| format!("unknown paragraph {id:?}"))
    }
}

impl Document {
    /// Creates an empty writing project with an 816 × 1056 viewport.
    pub fn new_docs() -> Result<Self, String> {
        let mut document = Self::new(816, 1056)?;
        document.docs = Some(Docs::default());
        Ok(document)
    }

    /// Imports UTF-8 plain text as normal paragraphs, preserving blank and trailing lines.
    pub fn from_txt(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > TXT_IMPORT_MAX_BYTES {
            return Err(format!("TXT import exceeds {TXT_IMPORT_MAX_BYTES} bytes"));
        }
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        let normalized = std::str::from_utf8(bytes)
            .map_err(|_| "TXT import must be UTF-8")?
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut document = Self::new_docs()?;
        let docs = document.docs.as_mut().expect("new writing project");
        for (index, text) in normalized.split('\n').enumerate() {
            if index == MAX_PARAGRAPHS {
                return Err(paragraph_limit());
            }
            validate_text(text)?;
            docs.paragraphs.push(Paragraph {
                id: format!("p-{}", index + 1),
                text: text.to_owned(),
                style: ParagraphStyle::Normal,
                runs: Vec::new(),
                page_break_after: false,
            });
        }
        Ok(document)
    }

    /// Exports plain text with CRLF separators and preserves whitespace.
    pub fn export_txt(&self) -> Result<String, String> {
        self.docs()?.require_legacy_doc()?;
        let mut output = String::new();
        let mut separator = "";
        for paragraph in &self.docs()?.paragraphs {
            output.push_str(separator);
            for (index, line) in paragraph.text.split(SOFT_LINE_BREAK).enumerate() {
                if index > 0 {
                    output.push_str("\r\n");
                }
                output.push_str(line);
            }
            separator = if paragraph.page_break_after {
                "\r\n\r\n"
            } else {
                "\r\n"
            };
        }
        Ok(output)
    }

    /// Exports nonempty paragraphs as Markdown with a final newline.
    pub fn export_md(&self) -> Result<String, String> {
        self.docs()?.require_legacy_doc()?;
        let mut output = String::new();
        for paragraph in self
            .docs()?
            .paragraphs
            .iter()
            .filter(|paragraph| !paragraph.text.is_empty())
        {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str(paragraph.style.markdown_prefix());
            for (index, line) in paragraph.text.split(SOFT_LINE_BREAK).enumerate() {
                if index > 0 {
                    output.push_str("  \n");
                    if matches!(paragraph.style, ParagraphStyle::Quote) {
                        output.push_str("> ");
                    }
                }
                write_markdown_text(&mut output, line);
            }
        }
        output.push('\n');
        Ok(output)
    }

    fn docs(&self) -> Result<&Docs, String> {
        self.docs
            .as_ref()
            .ok_or_else(|| "document has no Docs paragraphs".into())
    }

    fn docs_mut(&mut self) -> Result<&mut Docs, String> {
        self.docs
            .as_mut()
            .ok_or_else(|| "document has no Docs paragraphs".into())
    }

    pub(super) fn add_paragraph(
        &mut self,
        id: String,
        text: String,
        style: ParagraphStyle,
        after: Option<&str>,
        runs: Vec<Run>,
    ) -> Result<(), String> {
        validate_id(&id)?;
        validate_text(&text)?;
        let docs = self.docs.get_or_insert_with(Docs::default);
        if docs.paragraphs.len() == MAX_PARAGRAPHS {
            return Err(paragraph_limit());
        }
        if docs.paragraphs.iter().any(|paragraph| paragraph.id == id) {
            return Err(format!("duplicate paragraph ID {id:?}"));
        }
        let position = match after {
            Some(previous) => docs.index(previous)? + 1,
            None => docs.paragraphs.len(),
        };
        let paragraph = Paragraph {
            id,
            text,
            style,
            runs: canonicalize(runs)?,
            page_break_after: false,
        };
        paragraph.validate_runs()?;
        docs.paragraphs.insert(position, paragraph);
        Ok(())
    }

    pub(super) fn set_paragraph(
        &mut self,
        id: &str,
        text: Option<String>,
        style: Option<ParagraphStyle>,
        runs: Option<Vec<Run>>,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.index(id)?;
        docs.review.require_editable(id)?;
        let mut paragraph = docs.paragraphs[index].clone();
        paragraph.apply_patch(text, style, runs)?;
        if docs.report.is_some() {
            let old_text = docs.paragraphs[index].text.clone();
            docs.rebase_notes(id, &old_text, &paragraph.text)?;
        }
        docs.review
            .rebase_comments(id, &docs.paragraphs[index].text, &paragraph.text);
        docs.paragraphs[index] = paragraph;
        Ok(())
    }

    pub(super) fn format_text(
        &mut self,
        id: &str,
        start: usize,
        end: usize,
        marks: Marks,
        clear: Option<bool>,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.index(id)?;
        docs.review.require_editable(id)?;
        let paragraph = &mut docs.paragraphs[index];
        if start >= end || end > paragraph.text.chars().count() {
            return Err(
                "format_text requires a nonempty range within the paragraph's scalar length".into(),
            );
        }
        let patch = match clear {
            Some(true) if marks.is_empty() => None,
            None if !marks.is_empty() => Some(marks),
            _ => return Err("format_text requires marks or clear:true, exclusively".into()),
        };
        let runs = format_runs(&paragraph.runs, start, end, patch);
        check_limit(&runs)?;
        paragraph.runs = runs;
        Ok(())
    }

    pub(super) fn remove_paragraph(&mut self, id: &str) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.index(id)?;
        docs.review.require_editable(id)?;
        docs.require_no_report_notes(id)?;
        docs.require_no_contents_anchor(id)?;
        docs.require_no_report_index_mark(id)?;
        docs.review.detach_comments(id);
        docs.paragraphs.remove(index);
        Ok(())
    }

    pub(super) fn move_paragraph(&mut self, id: &str, index: usize) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let previous = docs.index(id)?;
        if index >= docs.paragraphs.len() {
            return Err(format!("paragraph index {index} is out of range"));
        }
        let paragraph = docs.paragraphs.remove(previous);
        docs.paragraphs.insert(index, paragraph);
        Ok(())
    }
}

fn write_markdown_text(output: &mut String, text: &str) {
    let expanded = text.replace('\t', "    ");
    let contents = expanded.trim_start_matches(' ');
    let leading_spaces = (expanded.len() - contents.len()).min(3);
    output.extend(std::iter::repeat_n(' ', leading_spaces));
    let block_escape = block_escape_at(contents);
    for (index, ch) in contents.char_indices() {
        if Some(index) == block_escape
            || matches!(
                ch,
                '\\' | '*' | '_' | '|' | '~' | '`' | '[' | ']' | '<' | '>' | '&'
            )
        {
            output.push('\\');
        }
        output.push(ch);
    }
}

// At most one extra escape is needed to keep a paragraph's opening literal.
fn block_escape_at(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let first = *bytes.first()?;
    let space_or_end = |index| bytes.get(index).is_none_or(|byte| *byte == b' ');
    if matches!(first, b'#' | b'=')
        || (matches!(first, b'+' | b'-') && space_or_end(1))
        || (first == b'-'
            && bytes.iter().filter(|&&byte| byte == b'-').count() >= 3
            && bytes.iter().all(|&byte| matches!(byte, b'-' | b' ')))
    {
        return Some(0);
    }
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits > 0 && matches!(bytes.get(digits), Some(b'.' | b')')) && space_or_end(digits + 1) {
        return Some(digits);
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn imports_newline_forms_empty_lines_unicode_and_bom() {
        let doc = Document::from_txt("\u{FEFF}A\r\nB\r\n\rCafé 🏔\n".as_bytes()).unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"],
            json!([
                {"id":"p-1","text":"A","style":"normal"},
                {"id":"p-2","text":"B","style":"normal"},
                {"id":"p-3","text":"","style":"normal"},
                {"id":"p-4","text":"Café 🏔","style":"normal"},
                {"id":"p-5","text":"","style":"normal"},
            ])
        );
        assert_eq!(doc.export_txt().unwrap(), "A\r\nB\r\n\r\nCafé 🏔\r\n");
        assert_eq!(doc.export_md().unwrap(), "A\n\nB\n\nCafé 🏔\n");
        let blank = Document::new_docs().unwrap();
        assert_eq!(blank.inspect()["docs"]["paragraphs"], json!([]));
        let empty = Document::from_txt(b"").unwrap();
        assert_eq!(
            empty.inspect()["docs"]["paragraphs"],
            json!([{"id":"p-1","text":"","style":"normal"}])
        );
        for doc in [blank, empty] {
            assert_eq!(doc.inspect()["width"], 816);
            assert_eq!(doc.inspect()["height"], 1056);
            assert_eq!(doc.export_txt().unwrap(), "");
            assert_eq!(doc.export_md().unwrap(), "\n");
        }
    }

    #[test]
    fn formats_styles_and_escapes_literal_markdown() {
        let mut doc = Document::from_txt(
            b"Morning\nRidge\nLake\nQuote\n\t#x\n\n+ literal\n22) list\n10.0\n---\n\t  \n[a]&<>_\\|~*"
        ).unwrap();
        doc.edit(&[
            json!({"op":"set_paragraph","id":"p-1","style":"heading-1"}),
            json!({"op":"set_paragraph","id":"p-2","style":"heading-2"}),
            json!({"op":"set_paragraph","id":"p-3","style":"heading-3"}),
            json!({"op":"set_paragraph","id":"p-4","style":"quote"}),
        ])
        .unwrap();
        assert_eq!(
            doc.export_md().unwrap(),
            concat!(
                "# Morning\n\n## Ridge\n\n### Lake\n\n> Quote\n\n   \\#x\n\n",
                "\\+ literal\n\n22\\) list\n\n10.0\n\n\\---\n\n   \n\n",
                "\\[a\\]\\&\\<\\>\\_\\\\\\|\\~\\*\n"
            )
        );
        assert!(
            doc.export_txt()
                .unwrap()
                .starts_with("Morning\r\nRidge\r\nLake\r\nQuote\r\n\t#x")
        );
    }

    #[test]
    fn editing_is_atomic_and_paragraph_ids_are_independent_of_artwork() {
        let mut doc = Document::new(64, 64).unwrap();
        assert!(doc.inspect().get("docs").is_none());
        assert!(doc.export_md().is_err());
        doc.edit(&[
            json!({"op":"create","id":"para","kind":"rectangle","x":0,"y":1,"width":2,"height":3}),
        ])
        .unwrap();
        let artwork = doc.svg().unwrap();
        doc.edit(&[
            json!({"op":"add_paragraph","id":"para","text":"first"}),
            json!({"op":"add_paragraph","id":"end","text":"last"}),
            json!({"op":"add_paragraph","id":"mid","text":"middle","after":"para"}),
            json!({"op":"move_paragraph","id":"mid","index":2}),
            json!({"op":"set_paragraph","id":"end","text":"changed","style":"quote"}),
            json!({"op":"remove_paragraph","id":"para"}),
        ])
        .unwrap();
        assert_eq!(doc.svg().unwrap(), artwork);
        assert_eq!(doc.export_md().unwrap(), "> changed\n\nmiddle\n");
        let expected = doc.inspect();
        let valid = json!({"op":"remove_paragraph","id":"end"});
        for invalid in [
            json!({"op":"set_paragraph","id":"mid"}),
            json!({"op":"set_paragraph","id":"mid","style":null}),
            json!({"op":"set_paragraph","id":"mid","text":null}),
            json!({"op":"set_paragraph","id":"mid","text":"line\nline"}),
            json!({"op":"set_paragraph","id":"mid","text":"a\u{001f}"}),
            json!({"op":"set_paragraph","id":"mid","style":"heading-4"}),
            json!({"op":"add_paragraph","id":"mid","text":"duplicate"}),
            json!({"op":"add_paragraph","id":"@selection","text":"invalid"}),
            json!({"op":"add_paragraph","id":"new","text":"invalid","after":"missing"}),
            json!({"op":"move_paragraph","id":"mid","index":1}),
        ] {
            assert!(doc.edit(&[valid.clone(), invalid]).is_err());
            assert_eq!(doc.inspect(), expected);
        }
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), expected);
    }

    #[test]
    fn validates_import_edits_and_saved_state_limits() {
        assert!(Document::from_txt(&[0xff]).is_err());
        assert!(Document::from_txt(b"a\x00").is_err());
        assert!(Document::from_txt(&vec![b'x'; MAX_PARAGRAPH_BYTES + 1]).is_err());
        assert!(Document::from_txt(&vec![b'\n'; MAX_PARAGRAPHS]).is_err());
        assert!(Document::from_txt(&vec![b'x'; TXT_IMPORT_MAX_BYTES + 1]).is_err());
        let mut doc = Document::from_txt(&vec![b'\n'; MAX_PARAGRAPHS - 1]).unwrap();
        assert!(
            doc.edit(&[json!({"op":"add_paragraph","id":"extra","text":""})])
                .is_err()
        );
        let mut doc = Document::new_docs().unwrap();
        let maximum_text = "x".repeat(MAX_PARAGRAPH_BYTES);
        let entries: Vec<_> = (0..TXT_IMPORT_MAX_BYTES / MAX_PARAGRAPH_BYTES)
            .map(|i| json!({"op":"add_paragraph","id":format!("entry-{i}"),"text":maximum_text}))
            .collect();
        doc.edit(&entries).unwrap();
        assert!(
            doc.edit(&[json!({"op":"add_paragraph","id":"too-much","text":"x"})])
                .is_err()
        );
        let mut invalid = serde_json::to_value(Document::from_txt(b"ok").unwrap()).unwrap();
        invalid["docs"]["paragraphs"][0]["style"] = json!(null);
        assert!(serde_json::from_value::<Document>(invalid).is_err());
        let mut invalid = serde_json::to_value(Document::from_txt(b"ok").unwrap()).unwrap();
        invalid["docs"]["paragraphs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"p-1","text":"duplicate"}));
        assert!(serde_json::from_value::<Document>(invalid).is_err());
    }
    #[test]
    fn scalar_formatting_splits_merges_and_keeps_explicit_false() {
        let mut doc = Document::from_txt(" a🏔e\u{0301}z\t".as_bytes()).unwrap();
        let text = doc.export_txt().unwrap();
        let markdown = doc.export_md().unwrap();
        doc.edit(&[
            json!({"op":"format_text","id":"p-1","start":1,"end":6,"bold":true}),
            json!({"op":"format_text","id":"p-1","start":2,"end":4,"bold":false,"italic":true}),
            json!({"op":"format_text","id":"p-1","start":4,"end":5,"bold":false,"italic":true}),
            json!({"op":"format_text","id":"p-1","start":3,"end":4,"clear":true}),
        ])
        .unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"][0]["runs"],
            json!([
                {"start":1,"end":2,"bold":true},
                {"start":2,"end":3,"bold":false,"italic":true},
                {"start":4,"end":5,"bold":false,"italic":true},
                {"start":5,"end":6,"bold":true},
            ])
        );
        assert_eq!(doc.export_txt().unwrap(), text);
        assert_eq!(doc.export_md().unwrap(), markdown);
        doc.edit(&[json!({"op":"set_paragraph","id":"p-1","runs":[]})])
            .unwrap();
        assert!(doc.inspect()["docs"]["paragraphs"][0].get("runs").is_none());
    }

    #[test]
    fn text_replacement_preserves_both_sides_and_inherits_at_the_edit() {
        let mut doc = Document::from_txt("a🏔xZ".as_bytes()).unwrap();
        doc.edit(&[
            json!({"op":"set_paragraph","id":"p-1","runs":[
                {"start":0,"end":1,"bold":true},{"start":1,"end":2,"bold":true},
                {"start":2,"end":3,"strike":true},{"start":3,"end":4,"italic":false}
            ]}),
            json!({"op":"set_paragraph","id":"p-1","text":"a🏔caféZ"}),
        ])
        .unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"][0]["runs"],
            json!([
                {"start":0,"end":6,"bold":true},{"start":6,"end":7,"italic":false}
            ])
        );
        doc.edit(&[json!({"op":"set_paragraph","id":"p-1","text":"?a🏔caféZ"})])
            .unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"][0]["runs"],
            json!([
                {"start":1,"end":7,"bold":true},{"start":7,"end":8,"italic":false}
            ])
        );
        doc.edit(&[json!({"op":"set_paragraph","id":"p-1","text":"newZ"})])
            .unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"][0]["runs"],
            json!([
                {"start":3,"end":4,"italic":false}
            ])
        );
        doc.edit(&[json!({"op":"set_paragraph","id":"p-1","text":"oldZ","runs":[{"start":0,"end":1,"underline":true}]})]).unwrap();
        doc.edit(&[json!({"op":"set_paragraph","id":"p-1","text":"altZ"})])
            .unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"][0]["runs"],
            json!([
                {"start":0,"end":3,"underline":true}
            ])
        );
    }

    #[test]
    fn malformed_inline_operations_are_atomic() {
        let mut doc = Document::from_txt("a🏔b".as_bytes()).unwrap();
        let original = doc.inspect();
        for change in [
            json!({"op":"format_text","id":"p-1","start":2,"end":4,"bold":true}),
            json!({"op":"format_text","id":"p-1","start":2,"end":2,"bold":true}),
            json!({"op":"format_text","id":"p-1","start":0,"end":1,"clear":false}),
            json!({"op":"format_text","id":"p-1","start":0,"end":1,"clear":true,"bold":false}),
            json!({"op":"format_text","id":"p-1","start":0,"end":1,"strike":null}),
            json!({"op":"format_text","id":"p-1","start":0,"end":1}),
            json!({"op":"set_paragraph","id":"p-1","runs":null}),
            json!({"op":"set_paragraph","id":"p-1","runs":[{"start":0,"end":1}]}),
            json!({"op":"set_paragraph","id":"p-1","runs":[{"start":0,"end":1,"color":"red"}]}),
            json!({"op":"set_paragraph","id":"p-1","runs":[{"start":0,"end":2,"bold":false},{"start":1,"end":3,"italic":true}]}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"format_text","id":"p-1","start":0,"end":1,"italic":true}),
                    change.clone(),
                ])
                .is_err(),
                "{change}"
            );
            assert_eq!(doc.inspect(), original);
        }
        let mut malformed = serde_json::to_value(doc).unwrap();
        malformed["docs"]["paragraphs"][0]["runs"] = json!([{"start":3,"end":4,"bold":true}]);
        assert!(serde_json::from_value::<Document>(malformed).is_err());
    }

    #[test]
    fn limits_direct_runs_per_paragraph_and_document() {
        let mut doc = Document::new_docs().unwrap();
        let count = inline::MAX_PARAGRAPH_RUNS;
        let runs: Vec<_> = (0..count)
            .map(|i| json!({"start":i,"end":i+1,"bold":i%2==0}))
            .collect();
        let text = "x".repeat(count);
        let edits: Vec<_> = (0..MAX_DOCS_RUNS / count)
            .map(|i| json!({"op":"add_paragraph","id":format!("p-{i}"),"text":text,"runs":runs}))
            .collect();
        doc.edit(&edits).unwrap();
        assert!(doc.edit(&[json!({"op":"add_paragraph","id":"overflow","text":"a","runs":[{"start":0,"end":1,"bold":true}]})]).is_err());
        let mut too_many = runs.clone();
        too_many.push(json!({"start":count,"end":count+1,"italic":true}));
        assert!(
            doc.edit(&[json!({"op":"set_paragraph","id":"p-1","text":text+"x","runs":too_many})])
                .is_err()
        );
    }
}
