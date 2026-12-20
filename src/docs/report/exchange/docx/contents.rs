use std::{collections::BTreeMap, fmt::Write as _};

use super::{ReportSource, begin_mark, twips};
use crate::docs::{
    Marks,
    docx::write_run,
    report::{ContentsLeader, ContentsRead, ReportContents},
};

mod read;
pub(super) use read::scan;

pub(super) const EMPTY_RESULT: &str = "No table of contents entries found.";
const HEADING_STYLE: &str = "TOCHeading";

pub(super) struct PreparedContents<'a> {
    pub settings: &'a ReportContents,
    contents: &'a ContentsRead,
    bookmarks: BTreeMap<&'a str, String>,
    width: f32,
}

impl<'a> PreparedContents<'a> {
    pub(super) fn new(source: &'a ReportSource<'_>) -> Option<Self> {
        let settings = source.report.contents.as_ref()?;
        let contents = source
            .contents
            .as_ref()
            .expect("contents resolved for DOCX");
        let bookmarks = contents
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.paragraph.as_str(),
                    format!("_Toc{}", source.paragraph_marks[entry.paragraph.as_str()]),
                )
            })
            .collect();
        Some(Self {
            settings,
            contents,
            bookmarks,
            width: source.report.paper.width - 2.0 * source.report.paper.margin,
        })
    }

    pub(super) fn heading_bookmark(
        &self,
        xml: &mut String,
        paragraph: &str,
        counter: &mut usize,
    ) -> Option<usize> {
        let target = self.bookmarks.get(paragraph)?;
        begin_mark(xml, target, counter);
        Some(*counter)
    }

    pub(super) fn write(&self, xml: &mut String) -> Result<(), String> {
        xml.push_str("<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val=\"Table of Contents\"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>");
        if !self.settings.title.is_empty() {
            let _ = write!(
                xml,
                "<w:p><w:pPr><w:pStyle w:val=\"{HEADING_STYLE}\"/></w:pPr>"
            );
            write_run(xml, &self.settings.title, Marks::default())?;
            xml.push_str("</w:p>");
        }
        let levels = self.settings.levels;
        let mut instruction = format!(r#"TOC \o "1-{levels}" \h \z \u"#);
        if !self.settings.page_numbers {
            let _ = write!(instruction, r#" \n "1-{levels}""#);
        }
        if self.contents.entries.is_empty() {
            self.begin_row(xml, 1);
            field_start(xml, &instruction, true);
            write_run(xml, EMPTY_RESULT, Marks::default())?;
            field_end(xml);
            xml.push_str("</w:p>");
        }
        for (index, entry) in self.contents.entries.iter().enumerate() {
            self.begin_row(xml, entry.level);
            if index == 0 {
                field_start(xml, &instruction, true);
            }
            let target = &self.bookmarks[entry.paragraph.as_str()];
            let _ = write!(xml, "<w:hyperlink w:anchor=\"{target}\" w:history=\"1\">");
            write_run(xml, &entry.title, Marks::default())?;
            if self.settings.page_numbers {
                xml.push_str("<w:r><w:tab/></w:r>");
                field_start(xml, &format!("PAGEREF {target} \\h"), false);
                write_run(xml, &entry.label, Marks::default())?;
                field_end(xml);
            }
            xml.push_str("</w:hyperlink>");
            if index + 1 == self.contents.entries.len() {
                field_end(xml);
            }
            xml.push_str("</w:p>");
        }
        xml.push_str("</w:sdtContent></w:sdt>");
        Ok(())
    }

    fn begin_row(&self, xml: &mut String, level: u8) {
        let leader = match self.settings.leader {
            ContentsLeader::Dot => "dot",
            ContentsLeader::Hyphen => "hyphen",
            ContentsLeader::Underscore => "underscore",
            ContentsLeader::None => "none",
        };
        let _ = write!(
            xml,
            "<w:p><w:pPr><w:pStyle w:val=\"TOC{level}\"/><w:keepLines/><w:tabs><w:tab w:val=\"right\" w:leader=\"{leader}\" w:pos=\"{}\"/></w:tabs></w:pPr>",
            twips(self.width)
        );
    }
}

fn field_start(xml: &mut String, instruction: &str, dirty: bool) {
    let dirty = if dirty { " w:dirty=\"true\"" } else { "" };
    let _ = write!(
        xml,
        "<w:r><w:fldChar w:fldCharType=\"begin\"{dirty}/></w:r><w:r><w:instrText xml:space=\"preserve\"> {instruction} </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>"
    );
}

fn field_end(xml: &mut String) {
    xml.push_str("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
}

pub(super) fn declare_styles(styles: &mut BTreeMap<String, String>) {
    styles.insert(HEADING_STYLE.into(),format!(
        "<w:style w:type=\"paragraph\" w:styleId=\"{HEADING_STYLE}\"><w:name w:val=\"TOC Heading\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:after=\"160\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"40\"/></w:rPr></w:style>"
    ));
    for level in 1..=3 {
        styles.insert(format!("TOC{level}"),format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"TOC{level}\"><w:name w:val=\"toc {level}\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"40\" w:line=\"280\" w:lineRule=\"exact\"/><w:ind w:left=\"{}\"/></w:pPr><w:rPr><w:sz w:val=\"20\"/></w:rPr></w:style>",
            (level-1)*280
        ));
    }
}
