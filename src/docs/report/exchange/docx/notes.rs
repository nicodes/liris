use std::{collections::BTreeMap, fmt::Write as _};

use roxmltree::Node;

use super::{OFFICE, TYPES, WORD, XML_HEADER};
use crate::docs::{
    Marks, SOFT_LINE_BREAK,
    docx::{import_run, write_run},
    report::{ReportNote, ReportNoteKind, exchange::xml},
};

impl ReportNoteKind {
    pub(super) fn word_tag(self) -> &'static str {
        match self {
            Self::Footnote => "footnote",
            Self::Endnote => "endnote",
        }
    }

    fn numbering(self) -> &'static str {
        match self {
            Self::Footnote => "decimal",
            Self::Endnote => "lowerRoman",
        }
    }

    fn word_style(self) -> &'static str {
        match self {
            Self::Footnote => "FootnoteReference",
            Self::Endnote => "EndnoteReference",
        }
    }

    pub(super) fn from_word_tag(tag: &str) -> Option<Self> {
        match tag {
            "footnoteReference" => Some(Self::Footnote),
            "endnoteReference" => Some(Self::Endnote),
            _ => None,
        }
    }
}

pub(super) fn settings(
    kinds: impl IntoIterator<Item = ReportNoteKind>,
    rels: &mut String,
    content: &mut String,
) -> (String, String) {
    let _ = write!(
        rels,
        "<Relationship Id=\"settings\" Type=\"{OFFICE}/settings\" Target=\"settings.xml\"/>"
    );
    let _ = write!(
        content,
        "<Override PartName=\"/word/settings.xml\" ContentType=\"{TYPES}.settings+xml\"/>"
    );
    let mut xml = format!("{XML_HEADER}<w:settings xmlns:w=\"{WORD}\">");
    for kind in kinds {
        let tag = kind.word_tag();
        let format = kind.numbering();
        let _ = write!(
            xml,
            "<w:{tag}Pr><w:numFmt w:val=\"{format}\"/><w:{tag} w:id=\"-1\"/><w:{tag} w:id=\"0\"/></w:{tag}Pr>"
        );
    }
    xml.push_str("</w:settings>");
    ("word/settings.xml".into(), xml)
}

pub(super) fn write_reference(xml: &mut String, kind: ReportNoteKind, number: usize) {
    let tag = kind.word_tag();
    let _ = write!(
        xml,
        "<w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:{tag}Reference w:id=\"{number}\"/></w:r>"
    );
}

pub(super) fn write_part(
    kind: ReportNoteKind,
    notes: &[&ReportNote],
    rels: &mut String,
    content: &mut String,
) -> Result<(String, String), String> {
    let tag = kind.word_tag();
    let name = format!("{tag}s.xml");
    let _ = write!(
        rels,
        "<Relationship Id=\"{tag}s\" Type=\"{OFFICE}/{tag}s\" Target=\"{name}\"/>"
    );
    let _ = write!(
        content,
        "<Override PartName=\"/word/{name}\" ContentType=\"{TYPES}.{tag}s+xml\"/>"
    );
    let mut xml = format!("{XML_HEADER}<w:{tag}s xmlns:w=\"{WORD}\">");
    for (id, separator) in [(-1, "separator"), (0, "continuationSeparator")] {
        let _ = write!(
            xml,
            "<w:{tag} w:type=\"{separator}\" w:id=\"{id}\"><w:p><w:r><w:{separator}/></w:r></w:p></w:{tag}>"
        );
    }
    for (index, note) in notes.iter().enumerate() {
        let _ = write!(xml, "<w:{tag} w:id=\"{}\">", index + 1);
        for (paragraph, text) in note.text.split('\n').enumerate() {
            xml.push_str("<w:p>");
            if paragraph == 0 {
                let _ = write!(
                    xml,
                    "<w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:{tag}Ref/><w:tab/></w:r>"
                );
            }
            write_run(&mut xml, text, Marks::default())?;
            xml.push_str("</w:p>");
        }
        let _ = write!(xml, "</w:{tag}>");
    }
    let _ = write!(xml, "</w:{tag}s>");
    Ok((format!("word/{name}"), xml))
}

fn children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

pub(super) fn reference(
    run: Node<'_, '_>,
    ns: &str,
) -> Result<Option<(ReportNoteKind, i32)>, String> {
    let Some((mark, kind)) = children(run).find_map(|item| {
        let tag = item.tag_name();
        tag.namespace().filter(|name| *name == ns)?;
        ReportNoteKind::from_word_tag(tag.name()).map(|kind| (item, kind))
    }) else {
        return Ok(None);
    };
    if children(mark).next().is_some()
        || children(run).any(|node| node != mark && !reference_properties(node, ns, kind))
    {
        return Err("unsupported content in DOCX note reference run".into());
    }
    Ok(Some((kind, id(mark, ns)?)))
}

pub(super) fn check_custom_marks(body: Node<'_, '_>, ns: &str) -> Result<(), String> {
    if body.descendants().any(|node| {
        let tag = node.tag_name();
        tag.namespace() == Some(ns)
            && ReportNoteKind::from_word_tag(tag.name()).is_some()
            && node
                .attribute((ns, "customMarkFollows"))
                .is_some_and(|v| !matches!(v, "0" | "false"))
    }) {
        return Err("custom DOCX note marks are unsupported".into());
    }
    Ok(())
}

fn reference_properties(node: Node<'_, '_>, ns: &str, kind: ReportNoteKind) -> bool {
    node.has_tag_name((ns, "rPr"))
        && children(node).all(|property| {
            (property.has_tag_name((ns, "rStyle"))
                && property.attribute((ns, "val")) == Some(kind.word_style()))
                || (property.has_tag_name((ns, "vertAlign"))
                    && property.attribute((ns, "val")) == Some("superscript"))
        })
}

fn id(node: Node<'_, '_>, ns: &str) -> Result<i32, String> {
    node.attribute((ns, "id"))
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| "invalid DOCX note ID".into())
}

pub(super) fn read_part(
    source: &str,
    ns: &str,
    kind: ReportNoteKind,
) -> Result<BTreeMap<i32, String>, String> {
    let doc = xml(source)?;
    let root = doc.root_element();
    let tag = kind.word_tag();
    let plural = format!("{tag}s");
    if !root.has_tag_name((ns, plural.as_str())) {
        return Err("invalid DOCX note story root".into());
    }
    let mut notes = BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for note in children(root) {
        if !note.has_tag_name((ns, tag)) {
            return Err("unsupported DOCX note story item".into());
        }
        let number = id(note, ns)?;
        if !seen.insert(number) {
            return Err("duplicate DOCX note ID".into());
        }
        match note.attribute((ns, "type")) {
            Some("separator" | "continuationSeparator") => {
                read_separator(note, ns)?;
                continue;
            }
            Some("normal") | None => (),
            _ => return Err("unsupported DOCX note separator or notice".into()),
        }
        if notes.len() >= super::super::super::MAX_ITEMS {
            return Err("DOCX report has too many notes".into());
        }
        notes.insert(number, read_body(note, ns, kind)?);
    }
    Ok(notes)
}

fn read_separator(node: Node<'_, '_>, ns: &str) -> Result<(), String> {
    let expected = node.attribute((ns, "type")).expect("separator kind");
    let tags = node.descendants().filter(Node::is_element).skip(1);
    let mut count = 0;
    for element in tags {
        if element.has_tag_name((ns, expected)) {
            count += 1;
        } else if element.tag_name().namespace() != Some(ns)
            || !matches!(element.tag_name().name(), "p" | "pPr" | "spacing" | "r")
        {
            return Err("custom DOCX note separator content is unsupported".into());
        }
    }
    if count != 1
        || node
            .descendants()
            .any(|item| item.is_text() && item.text().is_some_and(|s| !s.trim().is_empty()))
    {
        return Err("custom DOCX note separator content is unsupported".into());
    }
    Ok(())
}

fn read_body(node: Node<'_, '_>, ns: &str, kind: ReportNoteKind) -> Result<String, String> {
    let mark = format!("{}Ref", kind.word_tag());
    let style = match kind {
        ReportNoteKind::Footnote => "FootnoteText",
        ReportNoteKind::Endnote => "EndnoteText",
    };
    let mut text = String::new();
    let mut has_mark = false;
    let mut paragraphs = 0;
    for paragraph in children(node) {
        if !paragraph.has_tag_name((ns, "p")) || paragraphs == 32 {
            return Err("complex DOCX note body is unsupported; use plain paragraphs".into());
        }
        if paragraphs > 0 {
            text.push('\n');
        }
        for item in children(paragraph) {
            if item.has_tag_name((ns, "pPr"))
                && children(item).all(|property| {
                    property.has_tag_name((ns, "pStyle"))
                        && property.attribute((ns, "val")) == Some(style)
                })
            {
                continue;
            }
            if !item.has_tag_name((ns, "r")) {
                return Err("complex DOCX note body is unsupported; use plain paragraphs".into());
            }
            if children(item).any(|node| node.has_tag_name((ns, mark.as_str()))) {
                let mut contents =
                    children(item).filter(|node| !reference_properties(*node, ns, kind));
                if paragraphs != 0
                    || has_mark
                    || !text.is_empty()
                    || !contents.next().is_some_and(|node| {
                        node.has_tag_name((ns, mark.as_str())) && children(node).next().is_none()
                    })
                    || contents.next().is_some_and(|node| {
                        !node.has_tag_name((ns, "tab")) || children(node).next().is_some()
                    })
                    || contents.next().is_some()
                {
                    return Err("unsupported DOCX note body numbering".into());
                }
                has_mark = true;
                continue;
            }
            let mut value = String::new();
            let mut page_break = false;
            let marks = import_run(item, ns, &mut value, &mut page_break)?;
            if !marks.is_empty()
                || page_break
                || children(item).any(|node| node.has_tag_name((ns, "rPr")))
            {
                return Err("formatted or paginated DOCX note bodies are unsupported".into());
            }
            text.push_str(&value.replace(SOFT_LINE_BREAK, "\n"));
            if text.len() > 4096 {
                return Err("DOCX note body exceeds 4096 bytes".into());
            }
        }
        paragraphs += 1;
    }
    if !has_mark {
        return Err("DOCX note body is missing its automatic number".into());
    }
    Ok(text)
}

pub(super) fn check_numbering(node: Node<'_, '_>, ns: &str) -> Result<(), String> {
    let kind = if node.has_tag_name((ns, "footnotePr")) {
        ReportNoteKind::Footnote
    } else {
        ReportNoteKind::Endnote
    };
    let position = if kind == ReportNoteKind::Footnote {
        "pageBottom"
    } else {
        "docEnd"
    };
    for property in children(node) {
        let value = property.attribute((ns, "val"));
        let supported = property.tag_name().namespace() == Some(ns)
            && match property.tag_name().name() {
                "pos" => value == Some(position),
                "numFmt" => value == Some(kind.numbering()),
                "numStart" => value == Some("1"),
                "numRestart" => value == Some("continuous"),
                tag if tag == kind.word_tag() => matches!(id(property, ns), Ok(-1 | 0)),
                _ => false,
            };
        if !supported || children(property).next().is_some() {
            return Err(
                "unsupported DOCX note numbering or placement; use continuous decimal footnotes and lower-Roman endnotes"
                    .into(),
            );
        }
    }
    Ok(())
}
