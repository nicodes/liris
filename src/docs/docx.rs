use std::fmt::Write;

use roxmltree::{Document as Xml, Node, ParsingOptions};

use super::{
    Docs, Document, MAX_DOCS_RUNS, MAX_PARAGRAPH_BYTES, MAX_PARAGRAPHS, Marks, Paragraph,
    ParagraphStyle, Run, SOFT_LINE_BREAK, TXT_IMPORT_MAX_BYTES, check_limit, paragraph_limit,
    runs_limit, validate_text,
};

mod package;
mod review;
use package::{Package, write_package};

/// Maximum supported DOCX package size, in bytes.
pub const DOCX_IMPORT_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAIN_PART: &str = "word/document.xml";
pub(super) const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_WORD: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
const MAX_STORY_XML: usize = 8 * 1024 * 1024;
const MAX_STORY_NODES: u32 = 300_000;

impl Document {
    /// Imports the main DOCX story as editable paragraphs with supported paragraph styles.
    pub fn from_docx(bytes: &[u8]) -> Result<Self, String> {
        let attempt = || -> Result<Docs, String> {
            let mut package = Package::open(bytes)?;
            let xml = package.read(MAIN_PART, MAX_STORY_XML)?;
            let story = parse_xml(&xml, MAX_STORY_NODES)?;
            let (mut docs, anchors) = import_story(&story)?;
            review::import_comments(&mut package, &mut docs, anchors)?;
            docs.validate()?;
            Ok(docs)
        };
        let docs = match attempt() {
            Ok(docs) => docs,
            Err(error) => match super::report::exchange::read_docx(bytes, false) {
                Ok(Some(docs)) => docs,
                Ok(None) => return Err(error),
                Err(report_error) => {
                    return Err(format!("{error}. Editable report import: {report_error}"));
                }
            },
        };
        let mut document = Self::new_docs()?;
        document.docs = Some(docs);
        Ok(document)
    }

    /// Imports the supported editable paragraph-index profile from a DOCX.
    pub fn from_indexed_docx(bytes: &[u8]) -> Result<Self, String> {
        let docs = super::report::exchange::read_docx(bytes, true)?
            .ok_or("DOCX does not have a supported report index")?;
        let mut document = Self::new_docs()?;
        document.docs = Some(docs);
        Ok(document)
    }

    /// Explicitly exports supported report index terms and a live INDEX field.
    pub fn export_indexed_docx(&self) -> Result<Vec<u8>, String> {
        super::report::exchange::write_docx(self.docs()?, true)
    }

    /// Writes a standalone DOCX package containing text and paragraph styles.
    pub fn export_docx(&self) -> Result<Vec<u8>, String> {
        let docs = self.docs()?;
        if docs.report.is_some() {
            return super::report::exchange::write_docx(docs, false);
        }
        if docs.review.changes.is_empty()
            && docs
                .review
                .comments
                .iter()
                .all(|thread| thread.anchor.detached)
        {
            return write_package(&document_xml(docs)?, &style_xml(), None);
        }
        let (xml, comments) = review::export(docs)?;
        write_package(
            &xml,
            &style_xml(),
            comments
                .as_ref()
                .map(|(body, extended)| (body.as_str(), extended.as_str())),
        )
    }
}

fn parse_xml(text: &str, nodes_limit: u32) -> Result<Xml<'_>, String> {
    Xml::parse_with_options(
        text,
        ParsingOptions {
            nodes_limit,
            ..ParsingOptions::default()
        },
    )
    .map_err(|error| format!("invalid DOCX XML: {error}"))
}

fn unsupported(node: Node<'_, '_>) -> String {
    format!("unsupported DOCX element {}", node.tag_name().name())
}

fn elements<'a, 'input>(
    node: Node<'a, 'input>,
) -> impl Iterator<Item = Result<Node<'a, 'input>, String>> {
    node.children().filter_map(move |child| {
        if child.is_element() {
            Some(Ok(child))
        } else if child.is_text()
            && child.text().is_some_and(|text| {
                !text
                    .bytes()
                    .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            })
        {
            Some(Err(format!(
                "unexpected text in DOCX {}",
                node.tag_name().name()
            )))
        } else {
            None
        }
    })
}

fn import_story(xml: &Xml<'_>) -> Result<(Docs, review::Anchors), String> {
    let root = xml.root_element();
    let ns = root
        .tag_name()
        .namespace()
        .filter(|ns| matches!(*ns, WORD | STRICT_WORD))
        .ok_or("unsupported DOCX document namespace")?;
    if !root.has_tag_name((ns, "document")) {
        return Err(unsupported(root));
    }
    let mut children = elements(root);
    let body = children
        .next()
        .transpose()?
        .filter(|node| node.has_tag_name((ns, "body")))
        .ok_or("DOCX document requires a main story body")?;
    if children.next().transpose()?.is_some() {
        return Err("unsupported DOCX content outside the main body".into());
    }
    let mut docs = Docs::default();
    let mut review = review::StoryReview::default();
    let mut total = 0;
    let mut total_runs = 0;
    let mut section = false;
    for child in elements(body) {
        let child = child?;
        if section {
            return Err("DOCX section properties must be last in the body".into());
        }
        if child.has_tag_name((ns, "sectPr")) {
            check_properties(
                child,
                ns,
                &[
                    "type",
                    "pgSz",
                    "pgMar",
                    "paperSrc",
                    "lnNumType",
                    "pgNumType",
                    "cols",
                    "formProt",
                    "vAlign",
                    "noEndnote",
                    "titlePg",
                    "textDirection",
                    "bidi",
                    "rtlGutter",
                    "docGrid",
                ],
            )?;
            section = true;
        } else if child.has_tag_name((ns, "p")) {
            if docs.paragraphs.len() == MAX_PARAGRAPHS {
                return Err(paragraph_limit());
            }
            let id = format!("p-{}", docs.paragraphs.len() + 1);
            let paragraph = if review::has_review_markup(child, ns) {
                review.paragraph(child, ns, id, &mut docs.review)?
            } else {
                import_paragraph(child, ns, id)?
            };
            total += paragraph.text.len();
            total_runs += paragraph.runs.len();
            if total_runs > MAX_DOCS_RUNS {
                return Err(runs_limit());
            }
            if total > TXT_IMPORT_MAX_BYTES {
                return Err(format!(
                    "document text exceeds {TXT_IMPORT_MAX_BYTES} UTF-8 bytes"
                ));
            }
            docs.paragraphs.push(paragraph);
        } else {
            return Err(unsupported(child));
        }
    }
    Ok((docs, review.anchors))
}

fn import_paragraph(node: Node<'_, '_>, ns: &str, id: String) -> Result<Paragraph, String> {
    let mut style = ParagraphStyle::Normal;
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut end = 0;
    let mut page_break_after = false;
    for (index, child) in elements(node).enumerate() {
        let child = child?;
        if page_break_after {
            return Err("unsupported DOCX content after a paragraph page break".into());
        }
        if index == 0 && child.has_tag_name((ns, "pPr")) {
            style = paragraph_style(child, ns)?;
        } else if child.has_tag_name((ns, "r")) {
            let previous_bytes = text.len();
            let marks = import_run(child, ns, &mut text, &mut page_break_after)?;
            let start = end;
            end += text[previous_bytes..].chars().count();
            Run::append(&mut runs, start, end, marks);
            check_limit(&runs)?;
        } else {
            return Err(unsupported(child));
        }
    }
    validate_text(&text)?;
    Ok(Paragraph {
        id,
        text,
        style,
        runs,
        page_break_after,
    })
}

fn paragraph_style(node: Node<'_, '_>, ns: &str) -> Result<ParagraphStyle, String> {
    paragraph_style_filtered(node, ns, None)
}

fn paragraph_style_filtered<'a>(
    node: Node<'a, 'a>,
    ns: &str,
    ignored: Option<Node<'a, 'a>>,
) -> Result<ParagraphStyle, String> {
    let mut style = None;
    for child in elements(node) {
        let child = child?;
        if Some(child) == ignored {
            continue;
        }
        if child.has_tag_name((ns, "pStyle")) && style.is_none() {
            require_leaf(child)?;
            let id = child
                .attribute((ns, "val"))
                .ok_or("DOCX paragraph style requires a name")?;
            style = Some(match id {
                "Normal" => ParagraphStyle::Normal,
                "Heading1" => ParagraphStyle::Heading1,
                "Heading2" => ParagraphStyle::Heading2,
                "Heading3" => ParagraphStyle::Heading3,
                "Quote" => ParagraphStyle::Quote,
                _ => return Err(format!("unsupported DOCX paragraph style {id:?}")),
            });
        } else if child.has_tag_name((ns, "rPr")) {
            check_properties(child, ns, RUN_FORMAT)?;
        } else if child.has_tag_name((ns, "tabs")) {
            check_properties(child, ns, &["tab"])?;
        } else if child.has_tag_name((ns, "pBdr")) {
            check_properties(
                child,
                ns,
                &["top", "left", "bottom", "right", "between", "bar"],
            )?;
        } else {
            check_property(
                child,
                ns,
                &[
                    "keepNext",
                    "keepLines",
                    "pageBreakBefore",
                    "widowControl",
                    "suppressLineNumbers",
                    "shd",
                    "spacing",
                    "ind",
                    "contextualSpacing",
                    "mirrorIndents",
                    "jc",
                    "textDirection",
                    "textAlignment",
                    "outlineLvl",
                    "bidi",
                    "snapToGrid",
                ],
            )?;
        }
    }
    Ok(style.unwrap_or_default())
}

const RUN_FORMAT: &[&str] = &[
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "bdr",
    "shd",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "noProof",
    "snapToGrid",
];

pub(super) fn import_run(
    node: Node<'_, '_>,
    ns: &str,
    text: &mut String,
    page_break_after: &mut bool,
) -> Result<Marks, String> {
    import_run_content(node, ns, text, page_break_after, false, None, false)
}

pub(super) fn import_run_after_leading_page_break(
    node: Node<'_, '_>,
    ns: &str,
    text: &mut String,
    page_break_after: &mut bool,
) -> Result<Marks, String> {
    import_run_content(node, ns, text, page_break_after, false, None, true)
}

fn import_run_content<'a>(
    node: Node<'a, 'a>,
    ns: &str,
    text: &mut String,
    page_break_after: &mut bool,
    deleted: bool,
    ignored: Option<Node<'a, 'a>>,
    ignore_initial_page_break: bool,
) -> Result<Marks, String> {
    let mut marks = Marks::default();
    for (index, child) in elements(node).enumerate() {
        let child = child?;
        if *page_break_after {
            return Err("unsupported DOCX content after a paragraph page break".into());
        }
        if index == 0 && child.has_tag_name((ns, "rPr")) {
            marks = run_marks_filtered(child, ns, ignored)?;
        } else if child.has_tag_name((ns, "tab")) {
            require_leaf(child)?;
            append_text(text, "\t")?;
        } else if child.has_tag_name((ns, "br")) {
            require_leaf(child)?;
            if child
                .attribute((ns, "clear"))
                .is_some_and(|clear| clear != "none")
            {
                return Err("unsupported DOCX line break clearance".into());
            }
            match child.attribute((ns, "type")) {
                None | Some("textWrapping") => {
                    append_text(text, SOFT_LINE_BREAK.encode_utf8(&mut [0; 4]))?;
                }
                Some("page") => {
                    let initial = index == 0
                        || (index == 1
                            && node
                                .first_element_child()
                                .is_some_and(|item| item.has_tag_name((ns, "rPr"))));
                    *page_break_after = !(ignore_initial_page_break && initial);
                }
                _ => return Err("unsupported DOCX break type".into()),
            }
        } else if child.has_tag_name((ns, if deleted { "delText" } else { "t" })) {
            for nested in child.children() {
                if nested.is_element() {
                    return Err(unsupported(nested));
                }
                if let Some(value) = nested.text().filter(|_| nested.is_text()) {
                    append_text(text, value)?;
                }
            }
        } else {
            return Err(unsupported(child));
        }
    }
    Ok(marks)
}

fn run_marks_filtered<'a>(
    node: Node<'a, 'a>,
    ns: &str,
    ignored: Option<Node<'a, 'a>>,
) -> Result<Marks, String> {
    let mut marks = Marks::default();
    for child in elements(node) {
        let child = child?;
        if Some(child) == ignored {
            continue;
        }
        check_property(child, ns, RUN_FORMAT)?;
        let property = child.tag_name().name();
        let target = match property {
            "b" => &mut marks.bold,
            "i" => &mut marks.italic,
            "u" => &mut marks.underline,
            "strike" => &mut marks.strike,
            _ => continue,
        };
        if target.is_some() {
            return Err(format!("duplicate DOCX inline property {property}"));
        }
        let value = child.attribute((ns, "val"));
        *target = Some(if property == "u" {
            match value {
                Some("single") => true,
                Some("none") => false,
                _ => return Err("unsupported DOCX underline; expected single or none".into()),
            }
        } else {
            match value {
                None | Some("1" | "true" | "on") => true,
                Some("0" | "false" | "off") => false,
                _ => {
                    return Err(format!(
                        "unsupported DOCX inline toggle value for {property}"
                    ));
                }
            }
        });
    }
    Ok(marks)
}

fn append_text(text: &mut String, part: &str) -> Result<(), String> {
    if text.len() + part.len() > MAX_PARAGRAPH_BYTES {
        return Err(format!(
            "paragraph text exceeds {MAX_PARAGRAPH_BYTES} UTF-8 bytes"
        ));
    }
    text.push_str(part);
    Ok(())
}

fn check_properties(node: Node<'_, '_>, ns: &str, allowed: &[&str]) -> Result<(), String> {
    for child in elements(node) {
        check_property(child?, ns, allowed)?;
    }
    Ok(())
}

fn check_property(node: Node<'_, '_>, ns: &str, allowed: &[&str]) -> Result<(), String> {
    if node.tag_name().namespace() != Some(ns) || !allowed.contains(&node.tag_name().name()) {
        return Err(unsupported(node));
    }
    require_leaf(node)
}

fn require_leaf(node: Node<'_, '_>) -> Result<(), String> {
    if let Some(child) = elements(node).next().transpose()? {
        return Err(unsupported(child));
    }
    Ok(())
}

impl ParagraphStyle {
    pub(super) fn word_id(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Heading1 => "Heading1",
            Self::Heading2 => "Heading2",
            Self::Heading3 => "Heading3",
            Self::Quote => "Quote",
        }
    }
}

fn document_xml(docs: &Docs) -> Result<String, String> {
    let mut xml = format!("{XML_HEADER}<w:document xmlns:w=\"{WORD}\"><w:body>");
    let mut nodes: usize = 5;
    for paragraph in &docs.paragraphs {
        xml.push_str("<w:p>");
        nodes += 1;
        if !matches!(paragraph.style, ParagraphStyle::Normal) {
            let _ = write!(
                xml,
                "<w:pPr><w:pStyle w:val=\"{}\"/></w:pPr>",
                paragraph.style.word_id()
            );
            nodes += 2;
        }
        let mut chars = paragraph
            .text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain([paragraph.text.len()]);
        let mut previous_scalar = 0;
        let mut previous_byte = chars.next().unwrap_or(0);
        for run in &paragraph.runs {
            let start_byte = if run.start == previous_scalar {
                previous_byte
            } else {
                chars
                    .nth(run.start - previous_scalar - 1)
                    .ok_or("invalid DOCX run start")?
            };
            let end_byte = chars
                .nth(run.end - run.start - 1)
                .ok_or("invalid DOCX run end")?;
            nodes += write_run(
                &mut xml,
                &paragraph.text[previous_byte..start_byte],
                Marks::default(),
            )?;
            nodes += write_run(&mut xml, &paragraph.text[start_byte..end_byte], run.marks())?;
            previous_scalar = run.end;
            previous_byte = end_byte;
        }
        nodes += write_run(&mut xml, &paragraph.text[previous_byte..], Marks::default())?;
        if paragraph.page_break_after {
            xml.push_str("<w:r><w:br w:type=\"page\"/></w:r>");
            nodes += 2;
        }
        xml.push_str("</w:p>");
        if xml.len() > MAX_STORY_XML || nodes > MAX_STORY_NODES as usize {
            return Err("DOCX paragraph markup exceeds the XML export limit".into());
        }
    }
    xml.push_str("</w:body></w:document>");
    if xml.len() > MAX_STORY_XML {
        return Err("DOCX paragraph markup exceeds the XML export limit".into());
    }
    Ok(xml)
}

pub(super) fn write_run(xml: &mut String, text: &str, marks: Marks) -> Result<usize, String> {
    write_run_content(xml, text, marks, false)
}

fn write_run_content(
    xml: &mut String,
    text: &str,
    marks: Marks,
    deleted: bool,
) -> Result<usize, String> {
    if text.is_empty() {
        return Ok(0);
    }
    let mut nodes = 1;
    xml.push_str("<w:r>");
    if !marks.is_empty() {
        xml.push_str("<w:rPr>");
        nodes += 1 + write_run_properties(xml, marks);
        xml.push_str("</w:rPr>");
    }
    nodes += write_run_text(xml, text, deleted)?;
    xml.push_str("</w:r>");
    Ok(nodes)
}

fn write_run_properties(xml: &mut String, marks: Marks) -> usize {
    let mut nodes = 0;
    for (tag, enabled) in [
        ("b", marks.bold),
        ("i", marks.italic),
        ("strike", marks.strike),
    ] {
        if let Some(enabled) = enabled {
            if enabled {
                let _ = write!(xml, "<w:{tag}/>");
            } else {
                let _ = write!(xml, "<w:{tag} w:val=\"0\"/>");
            }
            nodes += 1;
        }
    }
    if let Some(underline) = marks.underline {
        let val = if underline { "single" } else { "none" };
        let _ = write!(xml, "<w:u w:val=\"{val}\"/>");
        nodes += 1;
    }
    nodes
}

fn write_run_text(xml: &mut String, text: &str, deleted: bool) -> Result<usize, String> {
    let mut nodes = 0;
    let mut start = 0;
    for (index, ch) in text.match_indices(['\t', SOFT_LINE_BREAK]) {
        nodes += write_text(xml, &text[start..index], deleted)?;
        xml.push_str(if ch == "\t" { "<w:tab/>" } else { "<w:br/>" });
        nodes += 1;
        start = index + ch.len();
    }
    nodes += write_text(xml, &text[start..], deleted)?;
    Ok(nodes)
}

fn write_text(xml: &mut String, text: &str, deleted: bool) -> Result<usize, String> {
    if text.is_empty() {
        return Ok(0);
    }
    let tag = if deleted { "delText" } else { "t" };
    let _ = write!(xml, "<w:{tag} xml:space=\"preserve\">");
    escape_xml_text(xml, text)?;
    let _ = write!(xml, "</w:{tag}>");
    Ok(2)
}

fn escape_xml_text(xml: &mut String, text: &str) -> Result<(), String> {
    for ch in text.chars() {
        match ch {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '\u{fffe}' | '\u{ffff}' => {
                return Err("paragraph contains a character unsupported in DOCX XML".into());
            }
            _ => xml.push(ch),
        }
    }
    Ok(())
}

fn style_xml() -> String {
    let mut xml = format!("{XML_HEADER}<w:styles xmlns:w=\"{WORD}\">");
    xml.push_str("<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>");
    for (style, name, level, size) in [
        (ParagraphStyle::Heading1, "heading 1", 0, 36),
        (ParagraphStyle::Heading2, "heading 2", 1, 30),
        (ParagraphStyle::Heading3, "heading 3", 2, 26),
    ] {
        let _ = write!(
            xml,
            "<w:style w:type=\"paragraph\" w:styleId=\"{}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"{level}\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"{size}\"/></w:rPr></w:style>",
            style.word_id()
        );
    }
    xml.push_str("<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:ind w:left=\"720\"/></w:pPr><w:rPr><w:i/></w:rPr></w:style></w:styles>");
    xml
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use serde_json::json;
    use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;

    fn original_docx(
        story: &str,
        extra: Option<(&str, &str)>,
        method: CompressionMethod,
    ) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(method);
        let required = [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="/word/document.xml"/></Relationships>"#,
            ),
            ("word/document.xml", story),
        ];
        for (name, text) in required.into_iter().chain(extra) {
            zip.start_file(name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn story(body: &str, namespace: &str) -> String {
        format!(
            r#"<doc:document xmlns:doc="{namespace}"><doc:body>{body}</doc:body></doc:document>"#
        )
    }

    #[test]
    fn docx_imports_original_stored_and_deflated_strict_and_transitional_packages() {
        let rich = concat!(
            r#"<doc:p><doc:pPr><doc:pStyle doc:val="Heading2"/><doc:spacing doc:after="120"/></doc:pPr>"#,
            r#"<doc:r><doc:rPr><doc:b/></doc:rPr><doc:t xml:space="preserve">  A&amp;B </doc:t><doc:tab/><doc:t>&lt;峰&gt; 🏔 </doc:t></doc:r></doc:p>"#,
            r#"<doc:p/><doc:sectPr><doc:pgSz doc:w="12240" doc:h="15840"/></doc:sectPr>"#,
        );
        for (namespace, method) in [
            (WORD, CompressionMethod::Stored),
            (STRICT_WORD, CompressionMethod::Deflated),
        ] {
            let bytes = original_docx(&story(rich, namespace), None, method);
            let doc = Document::from_docx(&bytes).unwrap();
            assert_eq!(doc.export_txt().unwrap(), "  A&B \t<峰> 🏔 \r\n");
            let state = doc.inspect();
            assert_eq!(state["docs"]["paragraphs"][0]["style"], "heading-2");
            assert_eq!(state["docs"]["paragraphs"][1]["text"], "");
        }
    }

    #[test]
    fn docx_export_is_deterministic_and_reopens_supported_styles_and_text() {
        let mut doc = Document::from_txt(" &<a>\t\t🔦 \r\nB\rC\n\n".as_bytes()).unwrap();
        for (index, style) in ["heading-1", "heading-2", "heading-3", "quote"]
            .iter()
            .enumerate()
        {
            doc.edit(&[json!({"op":"set_paragraph","id":format!("p-{}",index+1),"style":style})])
                .unwrap();
        }
        let bytes = doc.export_docx().unwrap();
        assert_eq!(doc.export_docx().unwrap(), bytes);
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut xml = String::new();
        zip.by_name(MAIN_PART)
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("<w:t xml:space=\"preserve\"> &amp;&lt;a&gt;</w:t><w:tab/><w:tab/>"));
        assert!(xml.contains("<w:pStyle w:val=\"Quote\"/>"));
        assert_eq!(
            Document::from_docx(&bytes).unwrap().inspect(),
            doc.inspect()
        );
        let doc = Document::new_docs().unwrap();
        assert_eq!(
            Document::from_docx(&doc.export_docx().unwrap())
                .unwrap()
                .inspect(),
            doc.inspect()
        );
    }

    #[test]
    fn docx_rejects_unsupported_story_and_external_relationships() {
        for body in [
            "<doc:tbl/>",
            "<doc:p><doc:r><doc:drawing/></doc:r></doc:p>",
            r#"<doc:p><doc:r><doc:br doc:type="column"/></doc:r></doc:p>"#,
            r#"<doc:p><doc:r><doc:t>before</doc:t><doc:br doc:type="page"/><doc:t>after</doc:t></doc:r></doc:p>"#,
            "<doc:p><doc:r><doc:t>before<doc:br/>after</doc:t></doc:r></doc:p>",
            "<doc:p><doc:pPr><doc:numPr/></doc:pPr></doc:p>",
            "<doc:p><doc:r><doc:rPr><doc:vanish/></doc:rPr><doc:t>hidden</doc:t></doc:r></doc:p>",
            "<doc:p><doc:pPr><doc:pStyle doc:val=\"Custom\"/></doc:pPr></doc:p>",
            "<doc:sectPr><doc:headerReference/></doc:sectPr>",
            "<doc:p xmlns:doc=\"urn:wrong\"/>",
        ] {
            let bytes = original_docx(&story(body, WORD), None, CompressionMethod::Stored);
            assert!(
                Document::from_docx(&bytes)
                    .unwrap_err()
                    .contains("unsupported DOCX"),
                "{body}"
            );
        }
        let external = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" TargetMode="External" Target="https://invalid.example/"/></Relationships>"#;
        let bytes = original_docx(
            &story("<doc:p/>", WORD),
            Some(("word/_rels/document.xml.rels", external)),
            CompressionMethod::Stored,
        );
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("external relationships")
        );
    }

    #[test]
    fn docx_rejects_ambiguous_broken_or_excessive_input() {
        let document = story("<doc:p/>", WORD);
        let bytes = original_docx(
            &document,
            Some(("word/Document.xml", &document)),
            CompressionMethod::Stored,
        );
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("ambiguous")
        );
        let bytes = original_docx(
            &document,
            Some(("../escape.xml", "extra")),
            CompressionMethod::Stored,
        );
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("part name")
        );
        let bytes = original_docx(
            &document,
            Some(("word/media/demo.png", "extra")),
            CompressionMethod::Stored,
        );
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("unsupported DOCX package")
        );
        let bytes = original_docx(
            &format!("<!DOCTYPE doc:document>{document}"),
            None,
            CompressionMethod::Stored,
        );
        assert!(Document::from_docx(&bytes).unwrap_err().contains("XML"));
        let bytes = original_docx(&document, None, CompressionMethod::Stored);
        assert!(Document::from_docx(&bytes[..bytes.len() - 8]).is_err());
        let long = format!(
            "<doc:p><doc:r><doc:t>{}</doc:t></doc:r></doc:p>",
            "x".repeat(MAX_PARAGRAPH_BYTES + 1)
        );
        let bytes = original_docx(&story(&long, WORD), None, CompressionMethod::Deflated);
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("paragraph text exceeds")
        );
        let bytes = original_docx(
            &story(&"<doc:p/>".repeat(MAX_PARAGRAPHS + 1), WORD),
            None,
            CompressionMethod::Deflated,
        );
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("paragraph limit")
        );
        let bytes = original_docx(
            &" ".repeat(MAX_STORY_XML + 1),
            None,
            CompressionMethod::Deflated,
        );
        assert!(
            Document::from_docx(&bytes)
                .unwrap_err()
                .contains("oversized")
        );
        assert!(Document::from_docx(&vec![0; DOCX_IMPORT_MAX_BYTES + 1]).is_err());
    }
    #[test]
    fn docx_round_trips_direct_inline_marks_and_inherited_gaps() {
        let rich = concat!(
            r#"<doc:p><doc:pPr><doc:pStyle doc:val="Heading2"/></doc:pPr>"#,
            r#"<doc:r><doc:t xml:space="preserve"> </doc:t></doc:r>"#,
            r#"<doc:r><doc:rPr><doc:b doc:val="off"/><doc:i/><doc:u doc:val="single"/><doc:strike doc:val="0"/></doc:rPr><doc:t>🏔</doc:t><doc:tab/></doc:r>"#,
            r#"<doc:r><doc:rPr><doc:b doc:val="false"/><doc:i doc:val="on"/><doc:u doc:val="single"/><doc:strike doc:val="false"/></doc:rPr><doc:t>é</doc:t></doc:r>"#,
            r#"<doc:r><doc:t xml:space="preserve"> &amp; </doc:t></doc:r>"#,
            r#"<doc:r><doc:rPr><doc:b/><doc:u doc:val="none"/><doc:strike/></doc:rPr><doc:t>!</doc:t></doc:r></doc:p>"#,
        );
        let archive = original_docx(&story(rich, STRICT_WORD), None, CompressionMethod::Deflated);
        let doc = Document::from_docx(&archive).unwrap();
        assert_eq!(doc.export_txt().unwrap(), " 🏔\té & !");
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"][0]["runs"],
            json!([
                {"start":1,"end":4,"bold":false,"italic":true,"underline":true,"strike":false},
                {"start":7,"end":8,"bold":true,"underline":false,"strike":true}
            ])
        );
        let bytes = doc.export_docx().unwrap();
        let reopened = Document::from_docx(&bytes).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        assert_eq!(reopened.export_docx().unwrap(), bytes);
    }

    #[test]
    fn docx_rejects_ambiguous_or_unsupported_inline_marks() {
        for mark in [
            r#"<doc:b/><doc:b doc:val="0"/>"#,
            r#"<doc:u doc:val="double"/>"#,
            r#"<doc:i doc:val="undefined"/>"#,
        ] {
            let body = format!(
                "<doc:p><doc:r><doc:rPr>{mark}</doc:rPr><doc:t>word</doc:t></doc:r></doc:p>"
            );
            let archive = original_docx(&story(&body, WORD), None, CompressionMethod::Stored);
            assert!(Document::from_docx(&archive).is_err(), "{mark}");
        }
    }

    #[test]
    fn round_trips_tracked_text_direct_marks_styles_and_resolved_comment_threads() {
        let mut doc =
            Document::from_txt("A café 🌿 ridge.\nPond opens.\nHeading".as_bytes()).unwrap();
        doc.edit(&[
            json!({"op":"add_comment","id":"thread-1","paragraph":"p-1","start":2,"end":6,"author":"O'Neil & \"Co\"","text":"Label this.\nThen reply."}),
            json!({"op":"reply_comment","id":"reply-1","comment":"thread-1","author":"Mira","text":"Checked."}),
            json!({"op":"resolve_comment","id":"thread-1","resolved":true}),
            json!({"op":"add_comment","id":"thread-2","paragraph":"p-1","start":10,"end":14,"author":"Mira","text":"Within the replacement"}),
            json!({"op":"propose_paragraph","id":"draft-1","paragraph":"p-1","author":"Mira","text":"A café 🌿 hillside."}),
            json!({"op":"propose_paragraph","id":"draft-2","paragraph":"p-2","author":"Lee","runs":[{"start":0,"end":4,"bold":true}]}),
            json!({"op":"propose_paragraph","id":"draft-3","paragraph":"p-3","author":"Lee","style":"heading-1"}),
        ]).unwrap();
        let bytes = doc.export_docx().unwrap();
        assert_eq!(bytes, doc.export_docx().unwrap());
        let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut xml = String::new();
        archive
            .by_name(MAIN_PART)
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        for name in [
            "w:ins",
            "w:del",
            "w:delText",
            "w:rPrChange",
            "w:pPrChange",
            "w:commentRangeStart",
        ] {
            assert!(xml.contains(name), "{name}");
        }
        let mut imported = Document::from_docx(&bytes).unwrap();
        assert_eq!(imported.export_txt().unwrap(), doc.export_txt().unwrap());
        let imported_review = imported.paragraph_review();
        assert_eq!(imported_review["changes"].as_array().unwrap().len(), 3);
        assert_eq!(imported_review["comments"][0]["author"], "O'Neil & \"Co\"");
        assert_eq!(imported_review["comments"][0]["anchor"]["quote"], "café");
        assert_eq!(imported_review["comments"][0]["resolved"], true);
        assert_eq!(
            imported_review["comments"][0]["replies"][0]["text"],
            "Checked."
        );
        assert_eq!(imported_review["comments"][1]["anchor"]["quote"], "idge");
        imported
            .edit(&[json!({"op":"decide_review","decision":"accept","all":true})])
            .unwrap();
        assert_eq!(
            imported.export_txt().unwrap(),
            "A café 🌿 hillside.\r\nPond opens.\r\nHeading"
        );
        let state = imported.inspect();
        assert_eq!(state["docs"]["paragraphs"][1]["runs"][0]["bold"], true);
        assert_eq!(state["docs"]["paragraphs"][2]["style"], "heading-1");
        assert_eq!(
            state["docs"]["review"]["comments"][1]["anchor"]["detached"],
            true
        );
        let exported = Document::from_docx(&imported.export_docx().unwrap()).unwrap();
        assert_eq!(
            exported.paragraph_review()["comments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn rejects_missing_comment_parts_and_multiple_revision_authors_in_one_paragraph() {
        for body in [
            "<doc:p><doc:ins><doc:r><doc:t>Tracked</doc:t></doc:r></doc:ins></doc:p>",
            "<doc:p><doc:commentRangeStart/></doc:p>",
            r#"<doc:p><doc:commentRangeStart doc:id="0"/><doc:r><doc:t>A</doc:t></doc:r><doc:commentRangeEnd doc:id="0"/><doc:r><doc:commentReference doc:id="0"/></doc:r></doc:p>"#,
            r#"<doc:p><doc:ins doc:id="1" doc:author="Mira"><doc:r><doc:t>A</doc:t></doc:r></doc:ins><doc:del doc:id="2" doc:author="Lee"><doc:r><doc:delText>B</doc:delText></doc:r></doc:del></doc:p>"#,
            r#"<doc:p><doc:ins doc:id="1" doc:author="Mira"><doc:hyperlink><doc:r><doc:t>A</doc:t></doc:r></doc:hyperlink></doc:ins></doc:p>"#,
        ] {
            let bytes = original_docx(&story(body, WORD), None, CompressionMethod::Stored);
            assert!(Document::from_docx(&bytes).is_err(), "{body}");
        }
    }
}
