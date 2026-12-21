use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Publication;
use crate::Document;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PublicationNumberStyle {
    #[default]
    Arabic,
    UpperRoman,
    LowerRoman,
    UpperLetters,
    LowerLetters,
    ArabicLeadingZero,
    ArabicThreeDigits,
    ArabicFourDigits,
}

impl PublicationNumberStyle {
    pub(super) fn format(self, number: u32) -> String {
        match self {
            Self::Arabic => number.to_string(),
            Self::ArabicLeadingZero => format!("{number:02}"),
            Self::ArabicThreeDigits => format!("{number:03}"),
            Self::ArabicFourDigits => format!("{number:04}"),
            Self::UpperLetters | Self::LowerLetters => {
                let first = if self == Self::UpperLetters {
                    b'A'
                } else {
                    b'a'
                };
                let number = number - 1;
                char::from(first + (number % 26) as u8)
                    .to_string()
                    .repeat((number / 26 + 1) as usize)
            }
            Self::UpperRoman | Self::LowerRoman if number < 4000 => {
                let mut output = String::new();
                let mut remaining = number;
                for (value, text) in [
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
                    while remaining >= value {
                        output.push_str(text);
                        remaining -= value;
                    }
                }
                if self == Self::LowerRoman {
                    output.make_ascii_lowercase();
                }
                output
            }
            _ => number.to_string(),
        }
    }

    pub(super) fn idml(self) -> &'static str {
        match self {
            Self::Arabic => "Arabic",
            Self::UpperRoman => "UpperRoman",
            Self::LowerRoman => "LowerRoman",
            Self::UpperLetters => "UpperLetters",
            Self::LowerLetters => "LowerLetters",
            Self::ArabicLeadingZero => "SingleLeadingZeros",
            Self::ArabicThreeDigits => "DoubleLeadingZeros",
            Self::ArabicFourDigits => "TripleLeadingZeros",
        }
    }

    pub(super) fn from_idml(name: &str) -> Option<Self> {
        [
            Self::Arabic,
            Self::UpperRoman,
            Self::LowerRoman,
            Self::UpperLetters,
            Self::LowerLetters,
            Self::ArabicLeadingZero,
            Self::ArabicThreeDigits,
            Self::ArabicFourDigits,
        ]
        .into_iter()
        .find(|style| style.idml() == name)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PublicationSection {
    pub start: Option<u32>,
    pub style: PublicationNumberStyle,
    pub prefix: String,
    pub include_prefix: bool,
    pub marker: String,
}

impl PublicationSection {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self
            .start
            .is_some_and(|start| !(1..=99_999).contains(&start))
        {
            return Err("Section start must be from 1 through 99999, or null to continue".into());
        }
        if self.prefix.len() > 8
            || !self
                .prefix
                .bytes()
                .all(|byte| (b' '..=b'~').contains(&byte) && !matches!(byte, b'+' | b','))
        {
            return Err(
                "Section prefix supports up to 8 printable ASCII characters without + or comma"
                    .into(),
            );
        }
        if self.marker.chars().count() > 128 || self.marker.chars().any(char::is_control) {
            return Err("Section marker supports up to 128 printable characters".into());
        }
        Ok(())
    }

    fn label(&self, number: u32) -> String {
        let body = self.style.format(number);
        if self.include_prefix {
            format!("{}{body}", self.prefix)
        } else {
            body
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PublicationSectionEdit {
    Set {
        page: String,
        section: PublicationSection,
    },
    Remove {
        page: String,
    },
}

#[derive(Debug, Serialize)]
pub struct PublicationNumbering {
    pub default_start: u32,
    pub sections: BTreeMap<String, PublicationSection>,
    pub pages: Vec<PublicationNumberedPage>,
}

#[derive(Debug, Serialize)]
pub struct PublicationNumberedPage {
    pub page: String,
    pub name: String,
    pub position: usize,
    pub section: Option<String>,
    pub number: u32,
    pub label: String,
    pub folio: Option<String>,
}

impl Publication {
    pub(super) fn validate_sections(&self) -> Result<(), String> {
        for (id, section) in &self.sections {
            self.page_index(id)?;
            section.validate()?;
        }
        for index in 0..self.pages.len() {
            let (number, section) = self.section_at(index);
            if section.as_ref().is_some_and(|(_, section)| {
                number > 99_999
                    || (matches!(
                        section.style,
                        PublicationNumberStyle::UpperLetters | PublicationNumberStyle::LowerLetters
                    ) && number > 208)
            }) {
                return Err(
                    "Section labels must stay within 99999, or 208 for repeated-letter numbering"
                        .into(),
                );
            }
        }
        Ok(())
    }

    fn section_at(&self, index: usize) -> (u32, Option<(&str, &PublicationSection)>) {
        let mut number = self.start_number;
        let mut current = None;
        for (position, page) in self.pages.iter().take(index + 1).enumerate() {
            if position > 0 {
                number += 1;
            }
            if let Some(section) = self.sections.get(&page.id) {
                if let Some(start) = section.start {
                    number = start;
                }
                current = Some((page.id.as_str(), section));
            }
        }
        (number, current)
    }

    pub(super) fn logical_number(&self, index: usize) -> u32 {
        self.section_at(index).0
    }

    pub(super) fn logical_label(&self, index: usize) -> String {
        let (number, section) = self.section_at(index);
        section.map_or_else(|| number.to_string(), |(_, section)| section.label(number))
    }

    pub(super) fn folio_label(&self, index: usize) -> Option<String> {
        self.folio(index).map(|number| {
            if matches!(self.pages[index].folio, super::Folio::Number(_)) {
                number.to_string()
            } else {
                self.logical_label(index)
            }
        })
    }

    fn numbered(&self) -> PublicationNumbering {
        PublicationNumbering {
            default_start: self.start_number,
            sections: self.sections.clone(),
            pages: self
                .pages
                .iter()
                .enumerate()
                .map(|(index, page)| {
                    let (number, section) = self.section_at(index);
                    PublicationNumberedPage {
                        page: page.id.clone(),
                        name: page.name.clone(),
                        position: index + 1,
                        section: section.map(|(id, _)| id.into()),
                        number,
                        label: self.logical_label(index),
                        folio: self.folio_label(index),
                    }
                })
                .collect(),
        }
    }

    fn update_sections(&mut self, edit: PublicationSectionEdit) -> Result<(), String> {
        match edit {
            PublicationSectionEdit::Set { page, section } => {
                self.page_index(&page)?;
                section.validate()?;
                if self.sections.get(&page) == Some(&section) {
                    return Err("This numbering section already matches the saved settings".into());
                }
                self.sections.insert(page, section);
            }
            PublicationSectionEdit::Remove { page } => {
                if self.sections.remove(&page).is_none() {
                    return Err("Selected page has no numbering section to remove".into());
                }
            }
        }
        self.validate_sections()
    }
}

impl Document {
    pub fn read_publication_numbering(&self) -> Result<PublicationNumbering, String> {
        Ok(self
            .publication
            .as_ref()
            .ok_or("project has no publication")?
            .numbered())
    }

    pub fn preview_publication_numbering(
        &self,
        edit: PublicationSectionEdit,
    ) -> Result<PublicationNumbering, String> {
        let mut layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?
            .clone();
        layout.update_sections(edit)?;
        Ok(layout.numbered())
    }

    pub(crate) fn edit_publication_numbering(
        &mut self,
        edit: PublicationSectionEdit,
    ) -> Result<(), String> {
        let mut layout = self
            .publication
            .as_ref()
            .ok_or("project has no publication")?
            .clone();
        layout.update_sections(edit)?;
        self.publication = Some(layout);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn book() -> Document {
        let mut document = Document::new(200, 200).unwrap();
        document
            .edit(&[json!({"op":"publication","edit":{
                "action":"start","width_mm":42,"height_mm":55,"facing":true,"start_side":"right",
            }})])
            .unwrap();
        for index in 2..=6 {
            document.edit(&[json!({"op":"publication","edit":{
                "action":"add_page","id":format!("p{index}"),"name":format!("Page {index}"),"parent":"parent-a",
            }})]).unwrap();
        }
        document
    }

    fn set(
        page: &str,
        start: Option<u32>,
        style: PublicationNumberStyle,
        prefix: &str,
    ) -> PublicationSectionEdit {
        PublicationSectionEdit::Set {
            page: page.into(),
            section: PublicationSection {
                start,
                style,
                prefix: prefix.into(),
                include_prefix: !prefix.is_empty(),
                marker: "Proof & field notes".into(),
            },
        }
    }

    fn labels(book: &Document) -> Vec<String> {
        book.read_publication_numbering()
            .unwrap()
            .pages
            .into_iter()
            .map(|page| page.label)
            .collect()
    }

    #[test]
    fn page_labels_follow_resets_continuations_and_the_saved_order() {
        let mut book = book();
        let spreads = book.publication_info().unwrap()["spreads"].clone();
        let before = book.publication_page_preview_png("page-1").unwrap();
        let edit = set("page-1", Some(1), PublicationNumberStyle::LowerRoman, "F-");
        let preview = book.preview_publication_numbering(edit.clone()).unwrap();
        assert_eq!(preview.pages[1].label, "F-ii");
        assert_eq!(labels(&book), ["1", "2", "3", "4", "5", "6"]);
        book.edit_publication_numbering(edit).unwrap();
        book.edit_publication_numbering(set("p3", Some(8), PublicationNumberStyle::Arabic, "B-"))
            .unwrap();
        book.edit_publication_numbering(set("p5", None, PublicationNumberStyle::UpperLetters, ""))
            .unwrap();
        assert_eq!(labels(&book), ["F-i", "F-ii", "B-8", "B-9", "J", "K"]);
        assert_eq!(book.publication_info().unwrap()["spreads"], spreads);
        assert_ne!(book.publication_page_preview_png("page-1").unwrap(), before);
        let (pdf, _) = book
            .publication_proof(Default::default(), || false)
            .unwrap();
        let proof = String::from_utf8_lossy(&pdf);
        assert!(proof.contains("/PageLabels"));
        assert!(proof.contains("0 << /P <462d69> >>"));
        assert!(proof.contains("4 << /P <4a> >>"));
        book.edit(&[
            json!({"op":"publication","edit":{"action":"set_page","id":"p3","folio":"hidden"}}),
        ])
        .unwrap();
        assert_eq!(labels(&book)[2], "B-8");
        assert_eq!(
            book.read_publication_numbering().unwrap().pages[2].folio,
            None
        );
        assert!(
            book.edit(&[json!({"op":"publication","edit":{"action":"remove_page","id":"p3"}})])
                .is_err()
        );
        book.edit_publication_numbering(PublicationSectionEdit::Remove { page: "p3".into() })
            .unwrap();
        assert_eq!(labels(&book), ["F-i", "F-ii", "F-iii", "F-iv", "E", "F"]);
    }

    #[test]
    fn idml_reopens_supported_section_style_and_metadata() {
        let mut book = book();
        book.edit_publication_numbering(set(
            "page-1",
            Some(7),
            PublicationNumberStyle::ArabicThreeDigits,
            "F-",
        ))
        .unwrap();
        book.edit_publication_numbering(set("p4", None, PublicationNumberStyle::LowerRoman, "C-"))
            .unwrap();
        let (bytes, _) = book.export_idml(true).unwrap();
        let reopened = crate::PreparedIdml::read(&bytes)
            .unwrap()
            .document(true)
            .unwrap();
        assert_eq!(labels(&book), labels(&reopened));
        let model = reopened.read_publication_numbering().unwrap();
        assert_eq!(model.sections["page-4"].marker, "Proof & field notes");
        assert_eq!(model.sections["page-4"].start, None);
        assert_eq!(PublicationNumberStyle::UpperLetters.format(28), "BB");
        assert_eq!(PublicationNumberStyle::UpperRoman.format(4000), "4000");
    }
}
