use std::{collections::BTreeMap, fmt::Write as _};

use super::{
    super::{
        ReportAlign, ReportFont, ReportNoteKind, ReportNumbering, ReportPaper,
        ReportReferenceFormat, ReportSection, ReportStyle,
    },
    Docs, Paragraph, ReportSource, XML_HEADER, package, style_id, text,
};
use crate::docs::{
    Marks,
    docx::{WORD, write_run},
};

mod contents;
mod index;
mod notes;
mod read;
mod watermark;
pub(in crate::docs) use read::read_docx;

const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CONTENT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const TYPES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const CAPTION: &str = "LirisTableCaption";

pub(in crate::docs) fn write_docx(docs: &Docs, index_fields: bool) -> Result<Vec<u8>, String> {
    let source = ReportSource::new(docs, index_fields)?;
    let mut xml =
        format!("{XML_HEADER}<w:document xmlns:w=\"{WORD}\" xmlns:r=\"{OFFICE}\"><w:body>");
    let mut styles = style_sheet(&source)?;
    let contents = contents::PreparedContents::new(&source);
    if let Some(contents) = &contents {
        contents::declare_styles(&mut styles);
        if contents.settings.before.is_none() {
            contents.write(&mut xml)?;
        }
    }
    let mut parts = Vec::new();
    let mut rels = format!(
        "{XML_HEADER}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"styles\" Type=\"{OFFICE}/styles\" Target=\"styles.xml\"/>"
    );
    let mut content = format!(
        "{XML_HEADER}<Types xmlns=\"{CONTENT}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"{TYPES}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{TYPES}.styles+xml\"/>"
    );
    let mut counter = 0;
    for (index, (_, section)) in source.sections.iter().enumerate() {
        for (kind, value) in [
            ("header", section.header.clone()),
            ("footer", footer(section)),
        ] {
            let id = index + 1;
            let name = format!("{kind}{id}.xml");
            let tag = if kind == "header" { "hdr" } else { "ftr" };
            let _ = write!(
                rels,
                "<Relationship Id=\"{kind}{id}\" Type=\"{OFFICE}/{kind}\" Target=\"{name}\"/>"
            );
            let _ = write!(
                content,
                "<Override PartName=\"/word/{name}\" ContentType=\"{TYPES}.{kind}+xml\"/>"
            );
            let watermark = source
                .report
                .watermark
                .as_ref()
                .filter(|_| kind == "header");
            let namespaces = if watermark.is_some() {
                format!(
                    " xmlns:v=\"{}\" xmlns:o=\"{}\"",
                    watermark::VML,
                    watermark::OFFICE_VML
                )
            } else {
                String::new()
            };
            let mut part = format!(
                "{XML_HEADER}<w:{tag} xmlns:w=\"{WORD}\"{namespaces}><w:p><w:pPr><w:pStyle w:val=\"LirisRunning\"/></w:pPr>"
            );
            running(&mut part, &value)?;
            if let Some(watermark) = watermark {
                watermark::write(&mut part, watermark, &source.report.paper)?;
            }
            let _ = write!(part, "</w:p></w:{tag}>");
            parts.push((format!("word/{name}"), part));
        }
    }
    let mut note_bodies = BTreeMap::<_, Vec<_>>::new();
    let mut note_refs = BTreeMap::new();
    for paragraph in &docs.paragraphs {
        let refs = source.report.notes_at(&paragraph.id);
        if !refs.is_empty() {
            note_refs.insert(
                paragraph.id.as_str(),
                refs.into_iter()
                    .map(|(_, note)| {
                        let bodies = note_bodies.entry(note.kind).or_default();
                        bodies.push(note);
                        (note.offset, note.kind, bodies.len())
                    })
                    .collect::<Vec<_>>(),
            );
        }
    }
    if !note_bodies.is_empty() {
        parts.push(notes::settings(
            note_bodies.keys().copied(),
            &mut rels,
            &mut content,
        ));
    }
    for (kind, bodies) in note_bodies {
        parts.push(notes::write_part(kind, &bodies, &mut rels, &mut content)?);
    }
    let mut section_index = 0;
    for paragraph in &docs.paragraphs {
        let (_, section) = source.sections[section_index];
        if source
            .sections
            .get(section_index + 1)
            .is_some_and(|(_, next)| next.start.as_deref() == Some(&paragraph.id))
        {
            xml.push_str("<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/><w:rPr><w:sz w:val=\"2\"/></w:rPr>");
            write_section(&mut xml, &source.report.paper, section, section_index + 1);
            xml.push_str("</w:pPr></w:p>");
            section_index += 1;
        }
        if let Some(contents) = &contents
            && contents.settings.before.as_deref() == Some(&paragraph.id)
        {
            contents.write(&mut xml)?;
        }
        let mut style = source
            .style(paragraph)
            .map(style_id)
            .unwrap_or_else(|| paragraph.style.word_id().into());
        if paragraph.style != crate::docs::ParagraphStyle::Normal
            && source.style(paragraph).is_some()
        {
            let custom = &source.report.styles[source.style(paragraph).expect("named style")];
            let id = format!("{style}{}", paragraph.style.word_id());
            if !styles.contains_key(&id) {
                styles.insert(id.clone(), named_style(&id, custom, Some(paragraph.style))?);
            }
            style = id;
        }
        let _ = write!(xml, "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
        begin_mark(&mut xml, source.anchor(paragraph), &mut counter);
        let paragraph_mark = counter;
        if index_fields {
            for mark in source
                .report
                .index_marks
                .values()
                .filter(|mark| mark.paragraph == paragraph.id)
            {
                index::write_xe(&mut xml, &mark.term)?;
            }
        }
        let heading_mark = contents
            .as_ref()
            .and_then(|contents| contents.heading_bookmark(&mut xml, &paragraph.id, &mut counter));
        let refs = note_refs
            .get(paragraph.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        paragraph_body(&mut xml, paragraph, refs)?;
        if let Some(heading_mark) = heading_mark {
            end_mark(&mut xml, heading_mark);
        }
        end_mark(&mut xml, paragraph_mark);
        for (reference, target, cached) in source.references(paragraph) {
            write_run(&mut xml, &reference.prefix, Marks::default())?;
            let code = if matches!(reference.format, ReportReferenceFormat::Page) {
                "PAGEREF"
            } else {
                "REF"
            };
            field(&mut xml, &format!("{code} {target}"), cached)?;
            write_run(&mut xml, &reference.suffix, Marks::default())?;
        }
        if paragraph.page_break_after {
            xml.push_str("<w:r><w:br w:type=\"page\"/></w:r>");
        }
        xml.push_str("</w:p>");
        for id in &source.report.table_order {
            let table = &source.report.tables[id];
            if table.after == paragraph.id {
                let bookmark = &source.table_marks[id.as_str()];
                let _ = write!(
                    xml,
                    "<w:p><w:pPr><w:pStyle w:val=\"{CAPTION}\"/><w:keepNext/></w:pPr>"
                );
                begin_mark(&mut xml, bookmark, &mut counter);
                write_run(&mut xml, &table.caption, Marks::default())?;
                end_mark(&mut xml, counter);
                xml.push_str("</w:p>");
                let paper = &source.report.paper;
                write_table(&mut xml, table, paper.width - 2.0 * paper.margin)?;
            }
        }
    }
    if let Some((settings, index)) = source.report.index.as_ref().zip(source.index.as_ref()) {
        index::write_index(&mut xml, &settings.title, index)?;
    }
    write_section(
        &mut xml,
        &source.report.paper,
        source.sections[section_index].1,
        section_index + 1,
    );
    xml.push_str("</w:body></w:document>");
    rels.push_str("</Relationships>");
    content.push_str("</Types>");
    parts.extend([
        ("[Content_Types].xml".into(),content),
        ("_rels/.rels".into(),format!("{XML_HEADER}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"document\" Type=\"{OFFICE}/officeDocument\" Target=\"word/document.xml\"/></Relationships>")),
        ("word/document.xml".into(),xml),
        ("word/_rels/document.xml.rels".into(),rels),
        ("word/styles.xml".into(),format!("{XML_HEADER}<w:styles xmlns:w=\"{WORD}\">{}</w:styles>",styles.into_values().collect::<String>())),
    ]);
    package(parts, None)
}

fn paragraph_body(
    xml: &mut String,
    paragraph: &Paragraph,
    refs: &[(usize, ReportNoteKind, usize)],
) -> Result<(), String> {
    if paragraph.runs.is_empty() && refs.is_empty() {
        return write_run(xml, &paragraph.text, Marks::default()).map(|_| ());
    }
    let offsets = paragraph
        .text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(paragraph.text.len()))
        .collect::<Vec<_>>();
    let mut refs = refs.iter().peekable();
    let mut write_segment = |start, end, marks| -> Result<(), String> {
        let mut cursor = start;
        while let Some(&&(offset, kind, number)) = refs.peek() {
            if offset > end {
                break;
            }
            write_run(
                xml,
                &paragraph.text[offsets[cursor]..offsets[offset]],
                marks,
            )?;
            notes::write_reference(xml, kind, number);
            refs.next();
            cursor = offset;
        }
        write_run(xml, &paragraph.text[offsets[cursor]..offsets[end]], marks).map(|_| ())
    };
    let mut cursor = 0;
    for run in &paragraph.runs {
        write_segment(cursor, run.start, Marks::default())?;
        write_segment(run.start, run.end, run.marks())?;
        cursor = run.end;
    }
    write_segment(cursor, offsets.len() - 1, Marks::default())
}

fn begin_mark(xml: &mut String, name: &str, counter: &mut usize) {
    *counter += 1;
    let _ = write!(
        xml,
        "<w:bookmarkStart w:id=\"{counter}\" w:name=\"{name}\"/>"
    );
}

fn end_mark(xml: &mut String, counter: usize) {
    let _ = write!(xml, "<w:bookmarkEnd w:id=\"{counter}\"/>");
}

fn field(xml: &mut String, code: &str, result: &str) -> Result<(), String> {
    let code = text(code)?;
    let _ = write!(xml, "<w:fldSimple w:instr=\" {code} \" w:dirty=\"true\">");
    write_run(xml, result, Marks::default())?;
    xml.push_str("</w:fldSimple>");
    Ok(())
}

pub(super) fn footer(section: &ReportSection) -> String {
    if matches!(section.numbering, ReportNumbering::None)
        || section.hide_automatic_page_number
        || section.footer.contains("{page}")
    {
        section.footer.clone()
    } else if section.footer.is_empty() {
        "{page}".into()
    } else {
        format!("{}   ·   {{page}}", section.footer)
    }
}

fn running(xml: &mut String, mut text: &str) -> Result<(), String> {
    while let Some((before, after)) = text.split_once("{page}") {
        write_run(xml, before, Marks::default())?;
        field(xml, "PAGE", "1")?;
        text = after;
    }
    write_run(xml, text, Marks::default())?;
    Ok(())
}

fn write_section(xml: &mut String, paper: &ReportPaper, section: &ReportSection, id: usize) {
    let fmt = match section.numbering {
        ReportNumbering::Decimal | ReportNumbering::None => "decimal",
        ReportNumbering::UpperRoman => "upperRoman",
        ReportNumbering::LowerRoman => "lowerRoman",
        ReportNumbering::UpperLetter => "upperLetter",
        ReportNumbering::LowerLetter => "lowerLetter",
    };
    let _ = write!(
        xml,
        "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"header{id}\"/><w:footerReference w:type=\"default\" r:id=\"footer{id}\"/><w:type w:val=\"nextPage\"/><w:pgSz w:w=\"{}\" w:h=\"{}\"/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"240\" w:footer=\"200\" w:gutter=\"0\"/><w:pgNumType w:fmt=\"{fmt}\"",
        twips(paper.width),
        twips(paper.height),
        twips(paper.margin),
        twips(paper.margin),
        twips(paper.margin),
        twips(paper.margin),
    );
    if let Some(start) = section.start_number {
        let _ = write!(xml, " w:start=\"{start}\"");
    }
    xml.push_str("/></w:sectPr>");
}

fn write_table(
    xml: &mut String,
    table: &super::super::ReportTable,
    width: f32,
) -> Result<(), String> {
    let columns = table.rows[0].len();
    let column_width = twips(width / columns as f32);
    let _ = write!(
        xml,
        "<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/><w:tblBorders>",
        twips(width)
    );
    for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(
            xml,
            "<w:{edge} w:val=\"single\" w:sz=\"4\" w:color=\"90A3AA\"/>"
        );
    }
    xml.push_str("</w:tblBorders><w:tblCellMar><w:left w:w=\"100\" w:type=\"dxa\"/><w:right w:w=\"100\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>");
    for _ in 0..columns {
        let _ = write!(xml, "<w:gridCol w:w=\"{column_width}\"/>");
    }
    xml.push_str("</w:tblGrid>");
    for (index, row) in table.rows.iter().enumerate() {
        let header = index == 0 && table.header;
        let _ = write!(
            xml,
            "<w:tr><w:trPr><w:cantSplit/><w:trHeight w:val=\"{}\" w:hRule=\"atLeast\"/>",
            twips(table.row_height)
        );
        if header {
            xml.push_str("<w:tblHeader/>");
        }
        xml.push_str("</w:trPr>");
        for cell in row {
            let _ = write!(
                xml,
                "<w:tc><w:tcPr><w:tcW w:w=\"{column_width}\" w:type=\"dxa\"/>"
            );
            if header {
                xml.push_str("<w:shd w:val=\"clear\" w:fill=\"EFF6F7\"/>");
            }
            xml.push_str("</w:tcPr><w:p><w:pPr><w:pStyle w:val=\"LirisTableCell\"/></w:pPr>");
            write_run(
                xml,
                cell,
                Marks {
                    bold: header.then_some(true),
                    ..Marks::default()
                },
            )?;
            xml.push_str("</w:p></w:tc>");
        }
        xml.push_str("</w:tr>");
    }
    xml.push_str("</w:tbl>");
    Ok(())
}

fn twips(value: f32) -> u32 {
    (value * 20.0).round() as u32
}

fn named_style(
    id: &str,
    style: &ReportStyle,
    builtin: Option<crate::docs::ParagraphStyle>,
) -> Result<String, String> {
    let name = text(&style.name)?;
    let (face, bold) = match style.font {
        ReportFont::Sans => ("DejaVu Sans", ""),
        ReportFont::Serif => ("DejaVu Serif", "<w:b/>"),
    };
    let align = match style.align {
        ReportAlign::Left => "left",
        ReportAlign::Center => "center",
        ReportAlign::Right => "right",
    };
    let color = style.color[1..].to_ascii_uppercase();
    let outline = match builtin {
        Some(crate::docs::ParagraphStyle::Heading1) => "<w:outlineLvl w:val=\"0\"/>",
        Some(crate::docs::ParagraphStyle::Heading2) => "<w:outlineLvl w:val=\"1\"/>",
        Some(crate::docs::ParagraphStyle::Heading3) => "<w:outlineLvl w:val=\"2\"/>",
        _ => "",
    };
    let default = if id == "Normal" {
        " w:default=\"1\""
    } else {
        ""
    };
    Ok(format!(
        "<w:style w:type=\"paragraph\"{default} w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:pPr><w:spacing w:before=\"0\" w:after=\"{}\" w:line=\"{}\" w:lineRule=\"exact\"/><w:jc w:val=\"{align}\"/>{outline}</w:pPr><w:rPr><w:rFonts w:ascii=\"{face}\" w:hAnsi=\"{face}\"/>{bold}<w:color w:val=\"{color}\"/><w:sz w:val=\"{}\"/></w:rPr></w:style>",
        twips(style.after),
        twips(style.leading),
        (style.size * 2.0).round(),
    ))
}

fn style_sheet(source: &ReportSource<'_>) -> Result<BTreeMap<String, String>, String> {
    use crate::docs::ParagraphStyle::{Heading1, Heading2, Heading3, Normal, Quote};
    let mut out = BTreeMap::new();
    for builtin in [Normal, Heading1, Heading2, Heading3, Quote] {
        let mut style = ReportStyle::preset(builtin);
        style.name = builtin.word_id().into();
        let id = builtin.word_id();
        out.insert(id.into(), named_style(id, &style, Some(builtin))?);
    }
    for (id, style) in &source.report.styles {
        let key = style_id(id);
        out.insert(key.clone(), named_style(&key, style, None)?);
    }
    for (id, name, size, leading, color, bold) in [
        (CAPTION, "Table caption", 11.0, 15.0, "#204752", true),
        ("LirisTableCell", "Table cell", 10.0, 13.0, "#20262c", false),
        ("LirisRunning", "Running text", 9.0, 12.0, "#5b6370", false),
    ] {
        let style = ReportStyle {
            name: name.into(),
            size,
            leading,
            after: 0.0,
            color: color.into(),
            ..ReportStyle::default()
        };
        let mut xml = named_style(id, &style, None)?;
        if bold {
            xml = xml.replace("<w:color", "<w:b/><w:color");
        }
        out.insert(id.into(), xml);
    }
    Ok(out)
}
