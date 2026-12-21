use std::{collections::BTreeMap, fmt::Write as _};

use super::{
    super::{ReportAlign, ReportFont, ReportNumbering, ReportReferenceFormat, ReportStyle},
    Docs, ReportSource, XML_HEADER, package, style_id, text,
};
use crate::docs::{Marks, Paragraph, ParagraphStyle, SOFT_LINE_BREAK};

mod read;
pub(super) use read::read;

const MIME: &str = "application/vnd.oasis.opendocument.text";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
const MANIFEST: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";
const CAPTION: &str = "LirisTableCaption";

pub(super) fn write(docs: &Docs) -> Result<Vec<u8>, String> {
    if !docs.review.is_empty() {
        return Err("ODT export requires resolving review changes and comments first".into());
    }
    if docs
        .report
        .as_ref()
        .is_some_and(|report| report.watermark.is_some())
    {
        return Err(
            "ODT cannot preserve report watermarks; export editable DOCX or print PDF".into(),
        );
    }
    let source = docs
        .report
        .as_ref()
        .map(|_| ReportSource::new(docs, false))
        .transpose()?;
    let namespaces = format!(
        "xmlns:office=\"{OFFICE}\" xmlns:style=\"{STYLE}\" xmlns:text=\"{TEXT}\" xmlns:table=\"{TABLE}\" xmlns:fo=\"{FO}\" office:version=\"1.3\""
    );
    let mut auto = BTreeMap::new();
    let mut body = String::new();
    let mut styles = String::new();
    let mut page_layouts = String::new();
    let mut masters = String::new();
    let mut section_indexes = BTreeMap::new();
    for builtin in [
        ParagraphStyle::Normal,
        ParagraphStyle::Heading1,
        ParagraphStyle::Heading2,
        ParagraphStyle::Heading3,
        ParagraphStyle::Quote,
    ] {
        let style = ReportStyle {
            name: builtin.word_id().into(),
            ..ReportStyle::preset(builtin)
        };
        named_style(&mut styles, builtin.word_id(), &style)?;
    }
    if let Some(source) = &source {
        for (id, style) in &source.report.styles {
            named_style(&mut styles, &style_id(id), style)?;
        }
        for (id, name, size, leading, color) in [
            (CAPTION, "Table caption", 11.0, 15.0, "#204752"),
            ("LirisTableCell", "Table cell", 10.0, 13.0, "#20262c"),
            ("LirisRunning", "Running text", 9.0, 12.0, "#5b6370"),
        ] {
            named_style(
                &mut styles,
                id,
                &ReportStyle {
                    name: name.into(),
                    size,
                    leading,
                    after: 0.0,
                    color: color.into(),
                    ..ReportStyle::default()
                },
            )?;
        }
        for (index, (_, section)) in source.sections.iter().enumerate() {
            let paper = &source.report.paper;
            let (width, height, margin) = (paper.width, paper.height, paper.margin);
            let format = numbering(section.numbering);
            let number = if format.is_empty() { "1" } else { format };
            let id = index + 1;
            let has_header = !section.header.is_empty();
            let has_footer =
                !matches!(section.numbering, ReportNumbering::None) || !section.footer.is_empty();
            let top = margin - if has_header { 20.0 } else { 0.0 };
            let bottom = margin - if has_footer { 20.0 } else { 0.0 };
            let _ = write!(
                page_layouts,
                "<style:page-layout style:name=\"LirisLayout{id}\"><style:page-layout-properties fo:page-width=\"{width}pt\" fo:page-height=\"{height}pt\" fo:margin-top=\"{top}pt\" fo:margin-bottom=\"{bottom}pt\" fo:margin-left=\"{margin}pt\" fo:margin-right=\"{margin}pt\" style:num-format=\"{number}\"/>"
            );
            if has_header {
                page_layouts.push_str("<style:header-style><style:header-footer-properties fo:min-height=\"12pt\" fo:margin-bottom=\"8pt\"/></style:header-style>");
            }
            if has_footer {
                page_layouts.push_str("<style:footer-style><style:header-footer-properties fo:min-height=\"12pt\" fo:margin-top=\"8pt\"/></style:footer-style>");
            }
            page_layouts.push_str("</style:page-layout>");
            let _ = write!(
                masters,
                "<style:master-page style:name=\"LirisPage{id}\" style:page-layout-name=\"LirisLayout{id}\">"
            );
            if has_header {
                running(&mut masters, "header", &section.header, number)?;
            }
            if has_footer {
                running(
                    &mut masters,
                    "footer",
                    &super::docx::footer(section),
                    number,
                )?;
            }
            masters.push_str("</style:master-page>");
            let anchor = section.start.as_deref().unwrap_or(&docs.paragraphs[0].id);
            section_indexes.insert(anchor, (id, section.start_number));
        }
    }
    let mut mark_styles = BTreeMap::new();
    for paragraph in &docs.paragraphs {
        let base = source
            .as_ref()
            .and_then(|source| source.style(paragraph))
            .map(style_id)
            .unwrap_or_else(|| paragraph.style.word_id().into());
        let style = if let Some(&(index, restart)) = section_indexes.get(paragraph.id.as_str()) {
            let name = format!("LirisSection{index}");
            let restart = restart
                .map(|number| number.to_string())
                .unwrap_or_else(|| "auto".into());
            let break_before = if index == 1 {
                ""
            } else {
                " fo:break-before=\"page\""
            };
            let break_after = if paragraph.page_break_after {
                " fo:break-after=\"page\""
            } else {
                ""
            };
            let style = format!(
                "<style:style style:name=\"{name}\" style:family=\"paragraph\" style:parent-style-name=\"{base}\" style:master-page-name=\"LirisPage{index}\"><style:paragraph-properties style:page-number=\"{restart}\"{break_before}{break_after}/></style:style>"
            );
            auto.insert(name.clone(), style);
            name
        } else if paragraph.page_break_after {
            let name = format!("{base}BreakAfter");
            auto.entry(name.clone()).or_insert_with(|| format!("<style:style style:name=\"{name}\" style:family=\"paragraph\" style:parent-style-name=\"{base}\"><style:paragraph-properties fo:break-after=\"page\"/></style:style>"));
            name
        } else {
            base
        };
        let (tag, level) = match paragraph.style {
            ParagraphStyle::Heading1 => ("h", " text:outline-level=\"1\""),
            ParagraphStyle::Heading2 => ("h", " text:outline-level=\"2\""),
            ParagraphStyle::Heading3 => ("h", " text:outline-level=\"3\""),
            _ => ("p", ""),
        };
        let _ = write!(body, "<text:{tag} text:style-name=\"{style}\"{level}>");
        if let Some(source) = &source {
            let _ = write!(
                body,
                "<text:bookmark-start text:name=\"{}\"/>",
                source.anchor(paragraph)
            );
        }
        para(&mut body, paragraph, &mut mark_styles)?;
        if let Some(source) = &source {
            let _ = write!(
                body,
                "<text:bookmark-end text:name=\"{}\"/>",
                source.anchor(paragraph)
            );
            for (reference, target, value) in source.references(paragraph) {
                literal(&mut body, &reference.prefix)?;
                let format = if matches!(reference.format, ReportReferenceFormat::Page) {
                    "page"
                } else {
                    "text"
                };
                let _ = write!(
                    body,
                    "<text:bookmark-ref text:reference-format=\"{format}\" text:ref-name=\"{target}\">"
                );
                literal(&mut body, value)?;
                body.push_str("</text:bookmark-ref>");
                literal(&mut body, &reference.suffix)?;
            }
        }
        let _ = write!(body, "</text:{tag}>");
        if let Some(source) = &source {
            for id in &source.report.table_order {
                let table = &source.report.tables[id];
                if table.after == paragraph.id {
                    let bookmark = &source.table_marks[id.as_str()];
                    let _ = write!(
                        body,
                        "<text:p text:style-name=\"{CAPTION}\"><text:bookmark-start text:name=\"{bookmark}\"/>"
                    );
                    literal(&mut body, &table.caption)?;
                    let _ = write!(
                        body,
                        "<text:bookmark-end text:name=\"{bookmark}\"/></text:p>"
                    );
                    let width = source.report.paper.width - 2.0 * source.report.paper.margin;
                    write_table(&mut body, &mut auto, table, bookmark, width)?;
                }
            }
        }
    }
    if body.is_empty() {
        body.push_str("<text:p/>");
    }
    let mut auto = auto.into_values().collect::<String>();
    auto.extend(mark_styles.into_values());
    let content = format!(
        "{XML_HEADER}<office:document-content {namespaces}><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"
    );
    let styles = format!(
        "{XML_HEADER}<office:document-styles {namespaces}><office:styles>{styles}</office:styles><office:automatic-styles>{page_layouts}</office:automatic-styles><office:master-styles>{masters}</office:master-styles></office:document-styles>"
    );
    let manifest = format!(
        "{XML_HEADER}<manifest:manifest xmlns:manifest=\"{MANIFEST}\" manifest:version=\"1.3\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{MIME}\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/><manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>"
    );
    package(
        [
            ("content.xml".into(), content),
            ("styles.xml".into(), styles),
            ("META-INF/manifest.xml".into(), manifest),
        ],
        Some(MIME),
    )
}

fn numbering(numbering: ReportNumbering) -> &'static str {
    match numbering {
        ReportNumbering::Decimal => "1",
        ReportNumbering::LowerRoman => "i",
        ReportNumbering::UpperRoman => "I",
        ReportNumbering::LowerLetter => "a",
        ReportNumbering::UpperLetter => "A",
        ReportNumbering::None => "",
    }
}

fn named_style(xml: &mut String, id: &str, style: &ReportStyle) -> Result<(), String> {
    let name = text(&style.name)?;
    let (font, weight) = match style.font {
        ReportFont::Sans => ("DejaVu Sans", "normal"),
        ReportFont::Serif => ("DejaVu Serif", "bold"),
    };
    let align = match style.align {
        ReportAlign::Left => "left",
        ReportAlign::Center => "center",
        ReportAlign::Right => "right",
    };
    let keep = if id == CAPTION {
        " fo:keep-with-next=\"always\""
    } else {
        ""
    };
    let _ = write!(
        xml,
        "<style:style style:name=\"{id}\" style:display-name=\"{name}\" style:family=\"paragraph\"><style:paragraph-properties fo:line-height=\"{}pt\" fo:margin-bottom=\"{}pt\" fo:text-align=\"{align}\"{keep}/><style:text-properties fo:font-family=\"{font}\" fo:font-weight=\"{weight}\" fo:font-size=\"{}pt\" fo:color=\"{}\"/></style:style>",
        style.leading, style.after, style.size, style.color
    );
    Ok(())
}

fn running(xml: &mut String, tag: &str, mut value: &str, number: &str) -> Result<(), String> {
    let _ = write!(
        xml,
        "<style:{tag}><text:p text:style-name=\"LirisRunning\">"
    );
    while let Some((before, after)) = value.split_once("{page}") {
        literal(xml, before)?;
        let _ = write!(
            xml,
            "<text:page-number text:select-page=\"current\" style:num-format=\"{number}\">1</text:page-number>"
        );
        value = after;
    }
    literal(xml, value)?;
    let _ = write!(xml, "</text:p></style:{tag}>");
    Ok(())
}

fn para(
    xml: &mut String,
    paragraph: &Paragraph,
    styles: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let offsets = paragraph
        .text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(paragraph.text.len()))
        .collect::<Vec<_>>();
    let mut cursor = 0;
    for run in &paragraph.runs {
        let (start, end) = (offsets[run.start], offsets[run.end]);
        literal(xml, &paragraph.text[cursor..start])?;
        span(xml, &paragraph.text[start..end], run.marks(), styles)?;
        cursor = end;
    }
    literal(xml, &paragraph.text[cursor..])
}

fn span(
    xml: &mut String,
    value: &str,
    marks: Marks,
    styles: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    if marks.is_empty() {
        return literal(xml, value);
    }
    let state = |mark| match mark {
        None => 'x',
        Some(true) => '1',
        Some(false) => '0',
    };
    let name = format!(
        "LirisM{}{}{}{}",
        state(marks.bold),
        state(marks.italic),
        state(marks.underline),
        state(marks.strike)
    );
    styles.entry(name.clone()).or_insert_with(|| {
        let mut properties = String::new();
        for (mark,key,on,off) in [
            (marks.bold,"fo:font-weight","bold","normal"),
            (marks.italic,"fo:font-style","italic","normal"),
            (marks.underline,"style:text-underline-style","solid","none"),
            (marks.strike,"style:text-line-through-style","solid","none"),
        ] {
            if let Some(mark) = mark {
                let _ = write!(properties," {key}=\"{}\"",if mark {on} else {off});
            }
        }
        format!("<style:style style:name=\"{name}\" style:family=\"text\"><style:text-properties{properties}/></style:style>")
    });
    let _ = write!(xml, "<text:span text:style-name=\"{name}\">");
    literal(xml, value)?;
    xml.push_str("</text:span>");
    Ok(())
}

fn literal(xml: &mut String, value: &str) -> Result<(), String> {
    let mut start = 0;
    let mut chars = value.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if !matches!(ch, ' ' | '\t' | SOFT_LINE_BREAK) {
            continue;
        }
        xml.push_str(&text(&value[start..index])?);
        start = index + ch.len_utf8();
        match ch {
            ' ' => {
                while let Some(&(i, ' ')) = chars.peek() {
                    start = i + 1;
                    chars.next();
                }
                let spaces = start - index;
                if spaces == 1 {
                    xml.push_str("<text:s/>");
                } else {
                    let _ = write!(xml, "<text:s text:c=\"{spaces}\"/>");
                }
            }
            '\t' => xml.push_str("<text:tab/>"),
            SOFT_LINE_BREAK => xml.push_str("<text:line-break/>"),
            _ => unreachable!(),
        }
    }
    xml.push_str(&text(&value[start..])?);
    Ok(())
}

fn write_table(
    xml: &mut String,
    styles: &mut BTreeMap<String, String>,
    table: &super::super::ReportTable,
    name: &str,
    width: f32,
) -> Result<(), String> {
    let columns = table.rows[0].len();
    let cell_width = width / columns as f32;
    let height = table.row_height;
    styles.insert(format!("{name}Width"),format!("<style:style style:name=\"{name}Width\" style:family=\"table\"><style:table-properties style:width=\"{width}pt\" table:align=\"left\"/></style:style>"));
    styles.insert(format!("{name}Column"),format!("<style:style style:name=\"{name}Column\" style:family=\"table-column\"><style:table-column-properties style:column-width=\"{cell_width}pt\"/></style:style>"));
    styles.insert(format!("{name}Row"),format!("<style:style style:name=\"{name}Row\" style:family=\"table-row\"><style:table-row-properties style:min-row-height=\"{height}pt\" fo:keep-together=\"always\"/></style:style>"));
    let _ = write!(
        xml,
        "<table:table table:name=\"{name}\" table:style-name=\"{name}Width\"><table:table-column table:style-name=\"{name}Column\" table:number-columns-repeated=\"{columns}\"/>"
    );
    if table.header {
        xml.push_str("<table:table-header-rows>");
    }
    for (index, row) in table.rows.iter().enumerate() {
        let _ = write!(xml, "<table:table-row table:style-name=\"{name}Row\">");
        for cell in row {
            xml.push_str("<table:table-cell office:value-type=\"string\"><text:p text:style-name=\"LirisTableCell\">");
            literal(xml, cell)?;
            xml.push_str("</text:p></table:table-cell>");
        }
        xml.push_str("</table:table-row>");
        if table.header && index == 0 {
            xml.push_str("</table:table-header-rows>");
        }
    }
    xml.push_str("</table:table>");
    Ok(())
}
