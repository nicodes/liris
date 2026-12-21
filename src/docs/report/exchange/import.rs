use std::collections::BTreeMap;

use super::{
    super::{
        ReportNote, ReportNoteKind, ReportPaper, ReportReference, ReportReferenceFormat,
        ReportSection, ReportStyle, ReportTable,
    },
    Docs, Paragraph, Report,
};
use crate::docs::{MAX_PARAGRAPHS, Marks, ParagraphStyle, Run};

pub(super) struct ImportedReference {
    pub target: String,
    pub format: ReportReferenceFormat,
    pub suffix: String,
}

#[derive(Default)]
pub(super) struct ImportedParagraph {
    pub text: String,
    pub style: ParagraphStyle,
    pub named: Option<String>,
    pub page_break: bool,
    pub bookmarks: Vec<String>,
    pub marks: Vec<Run>,
    pub fields: Vec<ImportedReference>,
    scalars: usize,
}

impl ImportedParagraph {
    pub fn scalars(&self) -> usize {
        self.scalars
    }

    pub fn push(&mut self, text: &str, marks: Marks) -> Result<(), String> {
        let previous = self.text.len();
        if let Some(field) = self.fields.last_mut() {
            if !marks.is_empty() {
                return Err(
                    "direct formatting after an editable cross-reference is unsupported".into(),
                );
            }
            field.suffix.push_str(text);
            super::super::check_text(&field.suffix, 256)?;
        } else {
            if previous + text.len() > crate::docs::MAX_PARAGRAPH_BYTES {
                return Err("interchange paragraph exceeds the text limit".into());
            }
            let start = self.scalars;
            self.scalars += text.chars().count();
            self.text.push_str(text);
            if !marks.is_empty() {
                Run::append(&mut self.marks, start, self.scalars, marks);
                crate::docs::check_limit(&self.marks)?;
            }
        }
        Ok(())
    }
}

pub(super) struct ImportedReport {
    docs: Docs,
    report: Report,
    targets: BTreeMap<String, (String, bool)>,
    references: Vec<(String, ImportedReference)>,
}

impl ImportedReport {
    pub fn new(paper: ReportPaper) -> Self {
        Self {
            docs: Docs::default(),
            report: Report::new(paper),
            targets: BTreeMap::new(),
            references: Vec::new(),
        }
    }

    pub fn paragraph(&mut self, paragraph: ImportedParagraph) -> Result<String, String> {
        if self.docs.paragraphs.len() == MAX_PARAGRAPHS {
            return Err(crate::docs::paragraph_limit());
        }
        let id = format!("p-{}", self.docs.paragraphs.len() + 1);
        self.add_bookmarks(paragraph.bookmarks, &id, false)?;
        if let Some(style) = paragraph.named {
            self.report.assignments.insert(id.clone(), style);
        }
        self.references.extend(
            paragraph
                .fields
                .into_iter()
                .map(|field| (id.clone(), field)),
        );
        if self.references.len() > super::super::MAX_ITEMS {
            return Err("editable report exceeds 128 cross-references".into());
        }
        self.docs.paragraphs.push(Paragraph {
            id: id.clone(),
            text: paragraph.text,
            style: paragraph.style,
            runs: paragraph.marks,
            page_break_after: paragraph.page_break,
        });
        Ok(id)
    }

    pub fn note(
        &mut self,
        paragraph: &str,
        offset: usize,
        kind: ReportNoteKind,
        text: String,
    ) -> Result<(), String> {
        let ordinal = self.report.notes.len() + 1;
        if ordinal > super::super::MAX_ITEMS {
            return Err("editable report exceeds 128 notes".into());
        }
        self.report.notes.insert(
            format!("note-{ordinal:03}"),
            ReportNote {
                paragraph: paragraph.into(),
                offset,
                kind,
                text,
            },
        );
        Ok(())
    }

    pub fn index_mark(&mut self, paragraph: &str, term: String) -> Result<(), String> {
        let ordinal = self.report.index_marks.len() + 1;
        if ordinal > super::super::index::MAX_MARKS {
            return Err("editable DOCX report exceeds 256 index marks".into());
        }
        self.report.index_marks.insert(
            format!("index-{ordinal:03}"),
            super::super::ReportIndexMark {
                paragraph: paragraph.into(),
                term,
            },
        );
        Ok(())
    }

    pub fn index_title(&mut self, title: String) {
        self.report.index = Some(super::super::ReportIndex { title });
    }

    pub fn contents(&mut self, contents: crate::docs::report::ReportContents) {
        self.report.contents = Some(contents);
    }

    pub fn watermark(&mut self, watermark: Option<super::super::ReportWatermark>) {
        self.report.watermark = watermark;
    }

    pub fn previous(&self) -> Option<&str> {
        self.docs
            .paragraphs
            .last()
            .map(|paragraph| paragraph.id.as_str())
    }

    pub fn page_break(&mut self) -> Result<(), String> {
        self.docs
            .paragraphs
            .last_mut()
            .ok_or("page break needs a preceding paragraph")?
            .page_break_after = true;
        Ok(())
    }

    pub fn section(
        &mut self,
        mut section: ReportSection,
        start: Option<String>,
    ) -> Result<(), String> {
        section.start = start;
        let id = if section.start.is_none() {
            "main".into()
        } else {
            format!("section-{}", self.report.sections.len())
        };
        if self.report.sections.len() >= super::super::MAX_ITEMS {
            return Err("editable report exceeds 128 sections".into());
        }
        self.report.sections.insert(id, section);
        Ok(())
    }

    pub fn style(&mut self, style_id: &str, style: ReportStyle) -> Result<String, String> {
        if self.report.styles.len() >= super::super::MAX_ITEMS
            && !self.report.styles.contains_key(style_id)
        {
            return Err("editable report exceeds 128 named styles".into());
        }
        self.report.styles.insert(style_id.into(), style);
        Ok(style_id.into())
    }

    pub fn table(&mut self, table: ReportTable, bookmarks: Vec<String>) -> Result<(), String> {
        let ordinal = self.report.table_order.len() + 1;
        if ordinal > super::super::MAX_ITEMS {
            return Err("editable report exceeds 128 tables".into());
        }
        let id = format!("table-{ordinal}");
        self.add_bookmarks(bookmarks, &id, true)?;
        self.report.table_order.push(id.clone());
        self.report.tables.insert(id, table);
        Ok(())
    }

    fn add_bookmarks(
        &mut self,
        bookmarks: Vec<String>,
        id: &str,
        table: bool,
    ) -> Result<(), String> {
        for bookmark in bookmarks {
            if bookmark.len() > 256 || bookmark.is_empty() || self.targets.len() == 8192 {
                return Err("invalid or excessive editable document bookmarks".into());
            }
            if self.targets.insert(bookmark, (id.into(), table)).is_some() {
                return Err("duplicate editable document bookmark".into());
            }
        }
        Ok(())
    }

    pub fn finish(mut self, with_report: bool) -> Result<Docs, String> {
        if with_report {
            for (index, (paragraph, field)) in self.references.into_iter().enumerate() {
                let (target, table) = self.targets.get(&field.target).ok_or_else(|| {
                    format!("unresolved cross-reference bookmark {:?}", field.target)
                })?;
                let id = format!("reference-{}", index + 1);
                self.report.reference_order.push(id.clone());
                self.report.references.insert(
                    id,
                    ReportReference {
                        paragraph,
                        target: target.clone(),
                        table: *table,
                        format: field.format,
                        prefix: String::new(),
                        suffix: field.suffix,
                    },
                );
            }
            self.docs.report = Some(self.report);
        } else if !self.references.is_empty()
            || !self.report.tables.is_empty()
            || !self.report.styles.is_empty()
        {
            return Err("structured content requires an editable report".into());
        }
        self.docs.validate()?;
        Ok(self.docs)
    }
}
