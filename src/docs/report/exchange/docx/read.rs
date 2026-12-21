use std::collections::{BTreeMap, HashSet};

use roxmltree::Node;

use super::{CAPTION, CONTENT, OFFICE, RELS, TYPES, WORD, contents, index, notes, watermark};
use crate::docs::{
    Docs, ParagraphStyle,
    docx::{import_run, import_run_after_leading_page_break},
    report::{
        ReportAlign, ReportFont, ReportNoteKind, ReportNumbering, ReportPaper,
        ReportReferenceFormat, ReportSection, ReportStyle, ReportTable, ReportWatermark,
        exchange::{
            Archive,
            import::{ImportedParagraph, ImportedReference, ImportedReport},
            xml,
        },
    },
};

const STRICT_WORD: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

pub(in crate::docs) fn read_docx(bytes: &[u8], index_fields: bool) -> Result<Option<Docs>, String> {
    let mut archive = Archive::read(bytes, allowed)?;
    let body = archive.part("word/document.xml")?;
    let doc = xml(&body)?;
    let ns = match doc.root_element().tag_name().namespace() {
        Some(WORD) => WORD,
        Some(STRICT_WORD) => STRICT_WORD,
        _ => return Err("unsupported DOCX document namespace".into()),
    };
    let body = child(doc.root_element(), ns, "body").ok_or("missing DOCX main body")?;
    let imported_contents = contents::scan(body, ns)?;
    let has_contents = imported_contents.is_some();
    if !index_fields
        && !has_contents
        && !body.descendants().any(|node| {
            node.is_element()
                && node.tag_name().namespace() == Some(ns)
                && matches!(
                    node.tag_name().name(),
                    "tbl"
                        | "headerReference"
                        | "footerReference"
                        | "fldSimple"
                        | "footnoteReference"
                        | "endnoteReference"
                )
        })
        && !archive.contains("word/footnotes.xml")
        && !archive.contains("word/endnotes.xml")
    {
        return Ok(None);
    }
    notes::check_custom_marks(body, ns)?;
    let (declared_notes, declared_running) = validate_types(&archive.part("[Content_Types].xml")?)?;
    validate_root(&archive.part("_rels/.rels")?)?;
    let relationships = archive.part("word/_rels/document.xml.rels")?;
    let (parts, linked_notes) = validate_story(&relationships)?;
    let mut note_bodies = BTreeMap::new();
    for kind in [ReportNoteKind::Footnote, ReportNoteKind::Endnote] {
        let part = format!("word/{}s.xml", kind.word_tag());
        let present = archive.contains(&part);
        if present != declared_notes.contains(&kind) || present != linked_notes.contains(&kind) {
            return Err(
                "DOCX notes need matching parts, content types and internal relationships".into(),
            );
        }
        if present {
            let contents = notes::read_part(&archive.part(&part)?, ns, kind)?;
            note_bodies.extend(contents.into_iter().map(|(id, text)| ((kind, id), text)));
        }
    }
    if !note_bodies.is_empty() && archive.contains("word/settings.xml") {
        let source = archive.part("word/settings.xml")?;
        let settings = xml(&source)?;
        let root = settings.root_element();
        if !root.has_tag_name((ns, "settings")) {
            return Err("invalid DOCX settings root".into());
        }
        for property in elements(root).filter(|item| {
            item.has_tag_name((ns, "footnotePr")) || item.has_tag_name((ns, "endnotePr"))
        }) {
            notes::check_numbering(property, ns)?;
        }
    }
    let mut running = BTreeMap::new();
    for (id, (kind, path)) in &parts {
        let story = read_running(&archive.part(path)?, ns, kind)?;
        if story.watermark.is_some() && !declared_running.contains(path) {
            return Err("DOCX watermark header needs a matching content type".into());
        }
        running.insert(id.as_str(), story);
    }
    let styles = if archive.contains("word/styles.xml") {
        archive.part("word/styles.xml")?
    } else {
        format!("<w:styles xmlns:w=\"{ns}\"/>")
    };
    let sheet = xml(&styles)?;
    let mut styles = Styles::new(&sheet, ns);
    let mut layouts = Vec::new();
    let mut blocks = elements(body).peekable();
    while let Some(block) = blocks.next() {
        if block.has_tag_name((ns, "sectPr")) {
            if blocks.peek().is_some() {
                return Err("final DOCX section properties must be last".into());
            }
            layouts.push(block);
        } else if let Some(section) =
            child(block, ns, "pPr").and_then(|properties| child(properties, ns, "sectPr"))
        {
            layouts.push(section);
        }
    }
    let mut geometries = layouts
        .into_iter()
        .map(|section| read_section(section, ns, &running, has_contents))
        .collect::<Result<Vec<_>, _>>()?;
    if geometries.is_empty() {
        geometries.push(SectionLayout::default());
    }
    let paper = geometries[0].paper.clone();
    if geometries.iter().any(|layout| {
        let candidate = &layout.paper;
        (candidate.width, candidate.height, candidate.margin)
            != (paper.width, paper.height, paper.margin)
    }) {
        return Err("DOCX sections must share page dimensions and margins".into());
    }
    let mut active_watermark = None;
    let mut first_watermark = None;
    let mut inherited_header = String::new();
    for (index, layout) in geometries.iter_mut().enumerate() {
        if layout.header_defined {
            active_watermark = layout.watermark.take();
            inherited_header.clone_from(&layout.section.header);
        } else if active_watermark.is_some() {
            if inherited_header.contains("{page}") {
                return Err(
                    "DOCX inherited watermark headers with page fields are unsupported".into(),
                );
            }
            layout.section.header.clone_from(&inherited_header);
        }
        if index == 0 {
            first_watermark.clone_from(&active_watermark);
        } else if first_watermark != active_watermark {
            return Err("DOCX watermark must be the same on every section".into());
        }
    }
    if first_watermark.is_none() && running.values().any(|story| story.watermark.is_some()) {
        return Err("DOCX watermark header is not used by the document".into());
    }
    if first_watermark.is_some() && archive.contains("word/settings.xml") {
        let settings_source = archive.part("word/settings.xml")?;
        let settings = xml(&settings_source)?;
        if !settings.root_element().has_tag_name((ns, "settings"))
            || child(settings.root_element(), ns, "evenAndOddHeaders").is_some_and(|node| {
                !matches!(node.attribute((ns, "val")), Some("false" | "0" | "off"))
            })
        {
            return Err("DOCX watermark does not support different even and odd headers".into());
        }
    }
    let mut report = ImportedReport::new(paper);
    report.watermark(first_watermark);
    styles.declare_native(&mut report)?;
    let mut geometries = geometries.into_iter();
    report.section(geometries.next().expect("main section").section, None)?;
    let mut start_section = false;
    let mut has_index = false;
    let mut external_index_cache = Vec::new();
    let mut place_contents = false;
    let mut contents_before = None;
    let mut contents_bookmarks = BTreeMap::new();
    let mut blocks = elements(body).peekable();
    while let Some(block) = blocks.next() {
        if block.tag_name().namespace() != Some(ns) {
            return Err("unsupported namespace in DOCX story".into());
        }
        if imported_contents
            .as_ref()
            .is_some_and(|contents| contents.node == block)
        {
            place_contents = true;
            continue;
        }
        match block.tag_name().name() {
            "p" => {
                let parsed = parse_paragraph(block, ns, &mut styles, &mut report, index_fields)?;
                let boundary =
                    child(block, ns, "pPr").is_some_and(|node| child(node, ns, "sectPr").is_some());
                if parsed.index_title {
                    if parsed.caption
                        || boundary
                        || start_section
                        || place_contents
                        || report.previous().is_none()
                    {
                        return Err(
                            "Only one final DOCX INDEX paragraph with a title is supported".into(),
                        );
                    }
                    // Some writers put the generated index in separate list paragraphs.
                    // Consume only the recognized structure and verify every row after pagination.
                    while blocks
                        .peek()
                        .is_some_and(|node| node.has_tag_name((ns, "p")))
                    {
                        let node = blocks.next().expect("index cache paragraph");
                        if elements(node).next().is_none()
                            && blocks
                                .peek()
                                .is_none_or(|next| next.has_tag_name((ns, "sectPr")))
                            && !external_index_cache.is_empty()
                        {
                            break;
                        }
                        if external_index_cache.len() == 2 * crate::docs::report::index::MAX_MARKS {
                            return Err("DOCX index cache exceeds the supported row count".into());
                        }
                        external_index_cache.push(index_cache_paragraph(node, ns)?);
                    }
                    if blocks
                        .peek()
                        .is_some_and(|node| !node.has_tag_name((ns, "sectPr")))
                    {
                        return Err(
                            "DOCX INDEX must follow the last authored body paragraph".into()
                        );
                    }
                    report.index_title(parsed.content.text);
                    has_index = true;
                    continue;
                }
                if parsed.caption {
                    if !parsed.index_terms.is_empty() {
                        return Err("DOCX XE markers in table captions are unsupported".into());
                    }
                    if !parsed.notes.is_empty() {
                        return Err("DOCX note anchors in table captions are unsupported".into());
                    }
                    if place_contents {
                        return Err("DOCX table of contents must precede a body paragraph".into());
                    }
                    if start_section || boundary {
                        return Err("DOCX section cannot start at a table caption".into());
                    }
                    let table = blocks
                        .next()
                        .filter(|node| node.has_tag_name((ns, "tbl")))
                        .ok_or("DOCX report caption must precede its table")?;
                    let after = previous(&mut report)?;
                    let bookmarks = parsed.content.bookmarks;
                    let table = parse_table(table, ns, after, parsed.content.text)?;
                    report.table(table, bookmarks)?;
                    continue;
                }
                if boundary
                    && parsed.content.text.is_empty()
                    && parsed.content.fields.is_empty()
                    && parsed.content.bookmarks.is_empty()
                    && parsed.notes.is_empty()
                    && parsed.index_terms.is_empty()
                {
                    if place_contents {
                        return Err(
                            "DOCX table of contents cannot precede a standalone section break"
                                .into(),
                        );
                    }
                    start_section = true;
                    continue;
                }
                if has_contents {
                    let level = parsed.content.style.heading_level();
                    if parsed.content.named.is_some()
                        && level.is_some()
                        && imported_contents
                            .as_ref()
                            .is_some_and(|contents| !contents.includes_outline)
                    {
                        return Err(
                            "DOCX contents that exclude named outline headings are unsupported"
                                .into(),
                        );
                    }
                    for bookmark in parsed.contents_bookmarks {
                        if contents_bookmarks.insert(bookmark, level).is_some() {
                            return Err("duplicate DOCX report bookmark".into());
                        }
                    }
                }
                let is_start = report.previous().is_none() && !start_section;
                if parsed.page_before && place_contents {
                    return Err(
                        "DOCX table of contents cannot precede a paragraph-level page break".into(),
                    );
                }
                if parsed.page_before && report.previous().is_some() {
                    report.page_break()?;
                }
                let id = report.paragraph(parsed.content)?;
                if place_contents {
                    if !is_start {
                        contents_before = Some(id.clone());
                    }
                    place_contents = false;
                }
                for term in parsed.index_terms {
                    report.index_mark(&id, term)?;
                    has_index = true;
                }
                for (offset, kind, number) in parsed.notes {
                    let text = note_bodies
                        .remove(&(kind, number))
                        .ok_or("missing or duplicate DOCX note reference")?;
                    report.note(&id, offset, kind, text)?;
                }
                if start_section {
                    report.section(
                        geometries
                            .next()
                            .ok_or("DOCX section break lacks final section properties")?
                            .section,
                        Some(id),
                    )?;
                }
                start_section = boundary;
            }
            "tbl" => {
                if place_contents {
                    return Err("DOCX table of contents must precede a body paragraph".into());
                }
                if start_section {
                    return Err("DOCX section cannot start at a table".into());
                }
                let after = previous(&mut report)?;
                report.table(parse_table(block, ns, after, String::new())?, Vec::new())?;
            }
            "sectPr" => (),
            _ => {
                return Err(format!(
                    "unsupported DOCX report block {}",
                    block.tag_name().name()
                ));
            }
        }
    }
    if start_section || geometries.next().is_some() {
        return Err("DOCX section requires a following paragraph anchor".into());
    }
    if !note_bodies.is_empty() {
        return Err("DOCX note body has no supported main-text anchor".into());
    }
    if let Some(mut contents) = imported_contents {
        if place_contents {
            return Err("DOCX table of contents must have a following body paragraph".into());
        }
        contents.validate_targets(&contents_bookmarks)?;
        contents.settings.before = contents_before;
        report.contents(contents.settings);
    }
    if index_fields && !has_index {
        return Err("The DOCX has no supported XE or INDEX fields".into());
    }
    let docs = report.finish(true)?;
    if !external_index_cache.is_empty() {
        let report = docs.report()?;
        let layout =
            crate::docs::report::layout::paginate(report, &docs.paragraphs)?.read(report, None)?;
        let expected = layout
            .index
            .as_ref()
            .map(index::cache_lines)
            .unwrap_or_default();
        if external_index_cache != expected {
            return Err("Trailing DOCX index cache differs from the regenerated native rows; no authored paragraphs were discarded".into());
        }
    }
    Ok(Some(docs))
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        "[Content_Types].xml"
            | "_rels/.rels"
            | "word/document.xml"
            | "word/_rels/document.xml.rels"
            | "word/styles.xml"
            | "word/settings.xml"
            | "word/footnotes.xml"
            | "word/endnotes.xml"
            | "word/fontTable.xml"
            | "word/theme/theme1.xml"
            | "word/numbering.xml"
            | "word/stylesWithEffects.xml"
            | "word/webSettings.xml"
            | "docProps/app.xml"
            | "docProps/core.xml"
            | "docProps/custom.xml"
    ) || name
        .strip_prefix("word/")
        .is_some_and(|part| running_path(part, "header") || running_path(part, "footer"))
}

fn running_path(name: &str, kind: &str) -> bool {
    name.strip_prefix(kind)
        .and_then(|name| name.strip_suffix(".xml"))
        .is_some_and(|digits| {
            !digits.is_empty()
                && digits.len() <= 6
                && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn validate_types(source: &str) -> Result<(HashSet<ReportNoteKind>, HashSet<String>), String> {
    let doc = xml(source)?;
    let root = doc.root_element();
    if !root.has_tag_name((CONTENT, "Types")) {
        return Err("invalid DOCX content types root".into());
    }
    let mut seen = HashSet::new();
    let mut main = false;
    let mut notes = HashSet::new();
    let mut running = HashSet::new();
    for node in elements(root) {
        let mime = node
            .attribute("ContentType")
            .ok_or("missing DOCX content type")?;
        if mime.to_ascii_lowercase().contains("macro") {
            return Err("active DOCX content is unsupported".into());
        }
        if node.has_tag_name((CONTENT, "Override")) {
            let path = node
                .attribute("PartName")
                .and_then(|value| value.strip_prefix('/'))
                .ok_or("invalid DOCX content part")?;
            if !allowed(path) || !seen.insert(path.to_ascii_lowercase()) {
                return Err("unknown or duplicate DOCX content part".into());
            }
            if path == "word/document.xml" {
                if mime != format!("{TYPES}.document.main+xml") {
                    return Err("unsupported DOCX main story MIME type".into());
                }
                main = true;
            }
            if let Some(part) = path.strip_prefix("word/") {
                for kind in ["header", "footer"] {
                    if running_path(part, kind) && mime == format!("{TYPES}.{kind}+xml") {
                        running.insert(path.to_owned());
                    }
                }
            }
            if let Some(kind) = note_part(path) {
                if mime != format!("{TYPES}.{}s+xml", kind.word_tag()) {
                    return Err("unsupported DOCX note story MIME type".into());
                }
                notes.insert(kind);
            }
        } else if !node.has_tag_name((CONTENT, "Default")) {
            return Err("invalid DOCX content entry".into());
        }
    }
    if !main {
        return Err("missing DOCX main story MIME type".into());
    }
    Ok((notes, running))
}

fn note_part(path: &str) -> Option<ReportNoteKind> {
    match path {
        "word/footnotes.xml" => Some(ReportNoteKind::Footnote),
        "word/endnotes.xml" => Some(ReportNoteKind::Endnote),
        _ => None,
    }
}

fn relations<'a>(root: Node<'a, 'a>) -> Result<Vec<(&'a str, &'a str, &'a str)>, String> {
    if !root.has_tag_name((RELS, "Relationships")) {
        return Err("invalid DOCX relationships root".into());
    }
    let mut seen = HashSet::new();
    elements(root)
        .map(|node| {
            if !node.has_tag_name((RELS, "Relationship"))
                || !matches!(node.attribute("TargetMode"), None | Some("Internal"))
            {
                return Err("external or unsupported DOCX relationship".into());
            }
            let id = node.attribute("Id").ok_or("missing DOCX relationship ID")?;
            if id.is_empty() || !seen.insert(id) {
                return Err("duplicate or invalid DOCX relationship ID".into());
            }
            let kind = node
                .attribute("Type")
                .ok_or("missing DOCX relationship type")?;
            let kind = kind
                .strip_prefix(OFFICE)
                .or_else(|| kind.strip_prefix(STRICT_REL))
                .or_else(|| kind.strip_prefix(RELS))
                .and_then(|value| value.strip_prefix('/'))
                .ok_or("unknown DOCX relationship URI")?;
            let target = node
                .attribute("Target")
                .ok_or("missing DOCX relationship target")?;
            Ok((id, kind, target))
        })
        .collect()
}

fn validate_root(source: &str) -> Result<(), String> {
    let doc = xml(source)?;
    let mut main = false;
    for (_, kind, target) in relations(doc.root_element())? {
        let valid = match kind {
            "officeDocument" if !main => {
                main = target.trim_start_matches('/') == "word/document.xml";
                main
            }
            "metadata/core-properties" | "extended-properties" | "custom-properties" => {
                allowed(target.trim_start_matches('/'))
                    && target.trim_start_matches('/').starts_with("docProps/")
            }
            _ => false,
        };
        if !valid {
            return Err(format!("unsupported DOCX root relationship {kind:?}"));
        }
    }
    if !main {
        return Err("missing DOCX main document relationship".into());
    }
    Ok(())
}

type RunningParts = BTreeMap<String, (String, String)>;

fn validate_story(source: &str) -> Result<(RunningParts, HashSet<ReportNoteKind>), String> {
    let doc = xml(source)?;
    let mut running = BTreeMap::new();
    let mut notes = HashSet::new();
    for (id, kind, target) in relations(doc.root_element())? {
        let path = target
            .strip_prefix('/')
            .map(str::to_owned)
            .unwrap_or_else(|| format!("word/{target}"));
        if !allowed(&path) {
            return Err(format!(
                "unsupported DOCX story relationship target {target:?}"
            ));
        }
        match kind {
            "header" | "footer" if running_path(path.strip_prefix("word/").unwrap_or(""), kind) => {
                running.insert(id.into(), (kind.into(), path));
            }
            "styles" if path == "word/styles.xml" => (),
            "footnotes" | "endnotes" => {
                let kind = note_part(&path)
                    .filter(|candidate| kind.strip_suffix('s') == Some(candidate.word_tag()))
                    .ok_or("invalid DOCX note relationship target")?;
                if !notes.insert(kind) {
                    return Err("duplicate DOCX note relationship".into());
                }
            }
            "settings" | "fontTable" | "theme" | "numbering" | "stylesWithEffects"
            | "webSettings" => (),
            _ => return Err(format!("unsupported DOCX story relationship {kind:?}")),
        }
    }
    Ok((running, notes))
}

#[derive(Default)]
struct RunningStory {
    kind: String,
    text: String,
    watermark: Option<ReportWatermark>,
}

fn read_running(source: &str, ns: &str, kind: &str) -> Result<RunningStory, String> {
    let doc = xml(source)?;
    let root = doc.root_element();
    if !root.has_tag_name((ns, if kind == "header" { "hdr" } else { "ftr" })) {
        return Err("invalid DOCX running text part".into());
    }
    let is_pict = |node: &Node<'_, '_>| node.has_tag_name((ns, "pict"));
    if root.descendants().any(|node| {
        node.is_element()
            && ((node.tag_name().namespace() == Some(ns)
                && matches!(node.tag_name().name(), "drawing" | "object" | "hyperlink"))
                || node
                    .attributes()
                    .any(|attribute| matches!(attribute.namespace(), Some(OFFICE | STRICT_REL)))
                || (node.tag_name().namespace() == Some(watermark::VML)
                    && !node.ancestors().any(|ancestor| is_pict(&ancestor))))
    }) {
        return Err("unsupported drawing or relationship in DOCX running text".into());
    }
    let picts = root.descendants().filter(is_pict).count();
    if picts > 1 || (picts == 1 && kind != "header") {
        return Err("DOCX supports one text watermark per default header".into());
    }
    let mut story = RunningStory {
        kind: kind.into(),
        ..RunningStory::default()
    };
    let mut paragraphs = 0;
    let mut running_paragraphs = 0;
    for paragraph in elements(root) {
        paragraphs += 1;
        if !paragraph.has_tag_name((ns, "p")) || paragraphs > 1 + picts {
            return Err(
                "DOCX running text supports one paragraph and an optional watermark paragraph"
                    .into(),
            );
        }
        let mut value = String::new();
        let mut nodes = elements(paragraph);
        while let Some(node) = nodes.next() {
            if node.has_tag_name((ns, "pPr")) {
                continue;
            }
            if let Some(instruction) = field_instruction(node, ns, &mut nodes)? {
                if instruction.code.trim() != "PAGE" {
                    return Err("DOCX running text supports the PAGE field".into());
                }
                value.push_str("{page}");
            } else if node.has_tag_name((ns, "r")) {
                if let Some(drawing) = child(node, ns, "pict") {
                    if story.watermark.is_some()
                        || elements(node).any(|item| {
                            item != drawing
                                && (!item.has_tag_name((ns, "rPr"))
                                    || elements(item)
                                        .any(|property| !property.has_tag_name((ns, "noProof"))))
                        })
                    {
                        return Err("unsupported DOCX watermark run".into());
                    }
                    story.watermark = Some(watermark::read(drawing)?);
                } else {
                    let mut page_break = false;
                    import_run(node, ns, &mut value, &mut page_break)?;
                    if page_break {
                        return Err("page breaks are unsupported in DOCX running text".into());
                    }
                }
            } else {
                return Err("unsupported DOCX running text element".into());
            }
        }
        if !value.is_empty() {
            running_paragraphs += 1;
            story.text = value;
        }
    }
    if running_paragraphs > 1 || usize::from(story.watermark.is_some()) != picts {
        return Err("unsupported DOCX running text or watermark placement".into());
    }
    Ok(story)
}

#[derive(Default)]
struct SectionLayout {
    paper: ReportPaper,
    section: ReportSection,
    header_defined: bool,
    watermark: Option<ReportWatermark>,
}

fn read_section(
    node: Node<'_, '_>,
    ns: &str,
    running: &BTreeMap<&str, RunningStory>,
    preserve_logical_labels: bool,
) -> Result<SectionLayout, String> {
    let mut layout = SectionLayout::default();
    let (paper, section) = (&mut layout.paper, &mut layout.section);
    let mut footer_defined = false;
    for property in elements(node) {
        if property.tag_name().namespace() != Some(ns) {
            return Err("unsupported DOCX section namespace".into());
        }
        match property.tag_name().name() {
            "headerReference" | "footerReference" => {
                if attr(property, ns, "type")? != "default" {
                    return Err(
                        "DOCX running text supports default headers and footers only".into(),
                    );
                }
                let id = property
                    .attribute((OFFICE, "id"))
                    .or_else(|| property.attribute((STRICT_REL, "id")))
                    .ok_or("running text lacks a DOCX relationship")?;
                let story = running.get(id).ok_or("missing DOCX running text part")?;
                if property.has_tag_name((ns, "headerReference")) {
                    if layout.header_defined || story.kind != "header" {
                        return Err("duplicate or mismatched DOCX default header reference".into());
                    }
                    layout.header_defined = true;
                    layout.watermark.clone_from(&story.watermark);
                    section.header.clone_from(&story.text);
                } else {
                    if footer_defined || story.kind != "footer" {
                        return Err("duplicate or mismatched DOCX default footer reference".into());
                    }
                    footer_defined = true;
                    section.footer.clone_from(&story.text);
                }
            }
            "pgSz" => {
                paper.width = number::<u32>(property, ns, "w")? as f32 / 20.0;
                paper.height = number::<u32>(property, ns, "h")? as f32 / 20.0;
            }
            "pgMar" => {
                let points = number::<u32>(property, ns, "top")?;
                for edge in ["right", "bottom", "left"] {
                    if number::<u32>(property, ns, edge)? != points {
                        return Err("DOCX report margins must be equal on all four edges".into());
                    }
                }
                if property
                    .attribute((ns, "gutter"))
                    .is_some_and(|value| value != "0")
                {
                    return Err("DOCX report gutter margins are unsupported".into());
                }
                paper.margin = points as f32 / 20.0;
            }
            "pgNumType" => {
                section.numbering = match property.attribute((ns, "fmt")).unwrap_or("decimal") {
                    "decimal" => ReportNumbering::Decimal,
                    "upperRoman" => ReportNumbering::UpperRoman,
                    "lowerRoman" => ReportNumbering::LowerRoman,
                    "upperLetter" => ReportNumbering::UpperLetter,
                    "lowerLetter" => ReportNumbering::LowerLetter,
                    _ => return Err("unsupported DOCX page numbering format".into()),
                };
                section.start_number = property
                    .attribute((ns, "start"))
                    .map(str::parse)
                    .transpose()
                    .map_err(|_| "invalid DOCX starting page number")?;
            }
            "footnotePr" | "endnotePr" => notes::check_numbering(property, ns)?,
            "type" if attr(property, ns, "val")? == "nextPage" => (),
            "cols" if matches!(property.attribute((ns, "num")), None | Some("1")) => (),
            _ => {
                return Err(format!(
                    "unsupported DOCX section property {}",
                    property.tag_name().name()
                ));
            }
        }
    }
    if preserve_logical_labels {
        section.hide_automatic_page_number = !section.footer.contains("{page}");
    } else if !section.header.contains("{page}") && !section.footer.contains("{page}") {
        section.numbering = ReportNumbering::None;
    }
    Ok(layout)
}

struct Parsed {
    content: ImportedParagraph,
    caption: bool,
    page_before: bool,
    notes: Vec<(usize, ReportNoteKind, i32)>,
    contents_bookmarks: Vec<String>,
    index_title: bool,
    index_terms: Vec<String>,
}

fn parse_paragraph(
    node: Node<'_, '_>,
    ns: &str,
    styles: &mut Styles<'_>,
    report: &mut ImportedReport,
    index_fields: bool,
) -> Result<Parsed, String> {
    let mut content = ImportedParagraph::default();
    let mut caption = false;
    let mut page_before = false;
    let mut note_refs = Vec::new();
    let mut index_title = false;
    let mut index_terms: Vec<String> = Vec::new();
    let mut starts = BTreeMap::new();
    let mut ends = HashSet::new();
    let mut nodes = elements(node);
    while let Some(item) = nodes.next() {
        if index_title {
            return Err("The DOCX INDEX field must end its title paragraph".into());
        }
        if let Some(instruction) = field_instruction(item, ns, &mut nodes)? {
            let keyword = instruction.code.split_whitespace().next();
            if matches!(keyword, Some("XE" | "INDEX")) {
                if !index_fields {
                    return Err(
                        "Use explicit editable index DOCX import to preserve XE and INDEX fields"
                            .into(),
                    );
                }
                if keyword == Some("XE") {
                    if instruction.visible_result
                        || content.page_break
                        || index_terms.len() == crate::docs::report::index::MAX_MARKS
                    {
                        return Err("Unsupported visible XE result, anchor after a page break, or too many markers".into());
                    }
                    index_terms.push(index::parse_xe(&instruction.code)?.into());
                } else {
                    if !index::supported_index(&instruction.code)
                        || content.text.is_empty()
                        || !content.fields.is_empty()
                        || !content.marks.is_empty()
                        || !starts.is_empty()
                        || !ends.is_empty()
                        || !index_terms.is_empty()
                        || !note_refs.is_empty()
                        || content.page_break
                    {
                        return Err("Only a plain title and a standard final DOCX INDEX field are supported".into());
                    }
                    index_title = true;
                }
                continue;
            }
            let parts = instruction.code.split_whitespace().collect::<Vec<_>>();
            let (format, target) = match parts.as_slice() {
                ["PAGEREF", target] | ["PAGEREF", target, "\\h"] => {
                    (ReportReferenceFormat::Page, *target)
                }
                ["REF", target] | ["REF", target, "\\h"] => (ReportReferenceFormat::Text, *target),
                _ => {
                    return Err(
                        "DOCX report supports static PAGEREF and REF bookmark fields only".into(),
                    );
                }
            };
            content.fields.push(ImportedReference {
                target: target.into(),
                format,
                suffix: String::new(),
            });
            continue;
        }
        if item.tag_name().namespace() != Some(ns) {
            return Err("unsupported namespace in DOCX paragraph".into());
        }
        match item.tag_name().name() {
            "pPr" => {
                for item in elements(item) {
                    match item.tag_name().name() {
                        "pStyle" => {
                            let style = attr(item, ns, "val")?;
                            caption = style == CAPTION;
                            if !caption {
                                styles.apply(style, report, &mut content)?;
                            }
                        }
                        "pageBreakBefore" => {
                            page_before =
                                !matches!(item.attribute((ns, "val")), Some("0" | "false"))
                        }
                        "sectPr" | "spacing" | "rPr" | "keepNext" | "keepLines"
                        | "widowControl" => (),
                        _ => {
                            return Err(format!(
                                "unsupported editable DOCX paragraph property {}",
                                item.tag_name().name()
                            ));
                        }
                    }
                }
            }
            "r" => {
                if content.page_break {
                    return Err("DOCX page break must end its paragraph".into());
                }
                if let Some((kind, number)) = notes::reference(item, ns)? {
                    if !content.fields.is_empty() {
                        return Err(
                            "DOCX note anchors after bookmark reference fields are unsupported"
                                .into(),
                        );
                    }
                    note_refs.push((content.scalars(), kind, number));
                    continue;
                }
                let mut run = String::new();
                let mut run_items = elements(item).filter(|part| !part.has_tag_name((ns, "rPr")));
                let starts_with_break = run_items.next().is_some_and(|part| {
                    part.has_tag_name((ns, "br")) && part.attribute((ns, "type")) == Some("page")
                });
                let leading_break = content.text.is_empty()
                    && content.fields.is_empty()
                    && note_refs.is_empty()
                    && starts_with_break
                    && (run_items.next().is_some()
                        || node
                            .children()
                            .skip_while(|candidate| *candidate != item)
                            .skip(1)
                            .filter(|candidate| candidate.has_tag_name((ns, "r")))
                            .any(|run| {
                                elements(run).any(|part| {
                                    part.has_tag_name((ns, "t")) || part.has_tag_name((ns, "tab"))
                                })
                            }));
                let marks = if leading_break {
                    if page_before {
                        return Err(
                            "multiple leading DOCX paragraph page breaks are unsupported".into(),
                        );
                    }
                    page_before = true;
                    import_run_after_leading_page_break(
                        item,
                        ns,
                        &mut run,
                        &mut content.page_break,
                    )?
                } else {
                    import_run(item, ns, &mut run, &mut content.page_break)?
                };
                content.push(&run, marks)?;
            }
            "bookmarkStart" => {
                let id = attr(item, ns, "id")?;
                if starts.insert(id, attr(item, ns, "name")?).is_some() {
                    return Err("duplicate DOCX bookmark start".into());
                }
            }
            "bookmarkEnd" => {
                if !ends.insert(attr(item, ns, "id")?) {
                    return Err("duplicate DOCX bookmark end".into());
                }
            }
            _ => {
                return Err(format!(
                    "unsupported editable DOCX paragraph element {}",
                    item.tag_name().name()
                ));
            }
        }
    }
    if starts.len() != ends.len() || starts.keys().any(|start| !ends.contains(start)) {
        return Err("editable DOCX bookmarks must start and end in one paragraph".into());
    }
    let contents_bookmarks = starts.values().map(|name| (*name).to_owned()).collect();
    content.bookmarks = starts
        .into_values()
        .filter(|name| !name.starts_with('_'))
        .map(str::to_owned)
        .collect();
    Ok(Parsed {
        content,
        caption,
        page_before,
        notes: note_refs,
        contents_bookmarks,
        index_title,
        index_terms,
    })
}

struct FieldInstruction {
    code: String,
    visible_result: bool,
}

fn index_cache_paragraph(node: Node<'_, '_>, ns: &str) -> Result<String, String> {
    let unsupported = || "Unsupported authored content follows the DOCX INDEX field".to_owned();
    let mut elements = elements(node);
    let properties = elements
        .next()
        .filter(|item| item.has_tag_name((ns, "pPr")))
        .ok_or_else(unsupported)?;
    let properties = properties
        .children()
        .filter(|item| item.is_element())
        .collect::<Vec<_>>();
    let [style, indent] = properties.as_slice() else {
        return Err(unsupported());
    };
    if !style.has_tag_name((ns, "pStyle"))
        || style.attribute((ns, "val")) != Some("ListEntry")
        || !indent.has_tag_name((ns, "ind"))
        || indent.attribute((ns, "left")) != Some("360")
        || indent.attribute((ns, "hanging")) != Some("360")
        || style.attributes().len() != 1
        || indent.attributes().len() != 2
        || properties
            .iter()
            .any(|property| property.children().any(|child| child.is_element()))
    {
        return Err(unsupported());
    }
    let mut text = String::new();
    for run in elements {
        if !run.has_tag_name((ns, "r"))
            || run
                .children()
                .any(|item| item.is_element() && !item.has_tag_name((ns, "t")))
        {
            return Err(unsupported());
        }
        let mut breaks = false;
        let marks = import_run(run, ns, &mut text, &mut breaks)?;
        if breaks || !marks.is_empty() {
            return Err(unsupported());
        }
    }
    if text.is_empty() || text.len() > 4096 {
        return Err(unsupported());
    }
    Ok(text)
}

fn field_instruction<'a, 'b>(
    first: Node<'a, 'b>,
    ns: &str,
    following: &mut impl Iterator<Item = Node<'a, 'b>>,
) -> Result<Option<FieldInstruction>, String> {
    if first.has_tag_name((ns, "fldSimple")) {
        let mut visible_result = false;
        for cached in elements(first) {
            visible_result |= validate_cached_field_run(cached, ns)?;
        }
        let code = attr(first, ns, "instr")?;
        if code.len() > 512 {
            return Err("DOCX field instruction exceeds its limit".into());
        }
        return Ok(Some(FieldInstruction {
            code: code.into(),
            visible_result,
        }));
    }
    if !first.has_tag_name((ns, "r")) {
        return Ok(None);
    }
    let Some(marker) = child(first, ns, "fldChar") else {
        return Ok(None);
    };
    if attr(marker, ns, "fldCharType")? != "begin" || run_payload(first, ns)?.len() != 1 {
        return Err("unexpected DOCX field boundary".into());
    }
    let mut instruction = String::new();
    let mut cached = false;
    let mut visible_result = false;
    for run in following {
        if !run.has_tag_name((ns, "r")) {
            return Err("unsupported DOCX field content".into());
        }
        let payload = run_payload(run, ns)?;
        if let [item] = payload.as_slice()
            && item.has_tag_name((ns, "fldChar"))
        {
            match attr(*item, ns, "fldCharType")? {
                "separate" if !cached => {
                    cached = true;
                    continue;
                }
                "end" if !instruction.trim().is_empty() => {
                    return Ok(Some(FieldInstruction {
                        code: instruction,
                        visible_result,
                    }));
                }
                _ => return Err("unsupported nested or malformed DOCX fields".into()),
            }
        }
        if cached {
            visible_result |= validate_cached_field_run(run, ns)?;
        } else {
            for item in payload {
                if !item.has_tag_name((ns, "instrText")) || elements(item).next().is_some() {
                    return Err("invalid DOCX field instruction".into());
                }
                instruction.push_str(item.text().unwrap_or(""));
                if instruction.len() > 512 {
                    return Err("DOCX field instruction exceeds its limit".into());
                }
            }
        }
    }
    Err("unterminated DOCX field".into())
}

fn run_payload<'a, 'b>(run: Node<'a, 'b>, ns: &str) -> Result<Vec<Node<'a, 'b>>, String> {
    let payload = elements(run)
        .filter(|item| !item.has_tag_name((ns, "rPr")))
        .collect::<Vec<_>>();
    if payload.len() > 128 {
        return Err("DOCX field run exceeds its element limit".into());
    }
    Ok(payload)
}

fn validate_cached_field_run(run: Node<'_, '_>, ns: &str) -> Result<bool, String> {
    if !run.has_tag_name((ns, "r")) {
        return Err("unsupported DOCX cached field result".into());
    }
    let mut page_break = false;
    let mut text = String::new();
    import_run(run, ns, &mut text, &mut page_break)?;
    if page_break {
        return Err("DOCX field result contains a page break".into());
    }
    Ok(!text.is_empty())
}

fn parse_table(
    node: Node<'_, '_>,
    ns: &str,
    after: String,
    caption: String,
) -> Result<ReportTable, String> {
    let mut rows = Vec::new();
    let mut header = false;
    let mut height = None;
    for row in elements(node) {
        if row.has_tag_name((ns, "tblPr")) || row.has_tag_name((ns, "tblGrid")) {
            continue;
        }
        if !row.has_tag_name((ns, "tr")) {
            return Err("unsupported DOCX table content".into());
        }
        let mut cells = Vec::new();
        let mut row_height = 22.0;
        for cell in elements(row) {
            if cell.has_tag_name((ns, "trPr")) {
                for property in elements(cell) {
                    match property.tag_name().name() {
                        "tblHeader" if rows.is_empty() => {
                            header = !matches!(property.attribute((ns, "val")), Some("0" | "false"))
                        }
                        "trHeight"
                            if matches!(
                                property.attribute((ns, "hRule")),
                                None | Some("atLeast")
                            ) =>
                        {
                            row_height = number::<u32>(property, ns, "val")? as f32 / 20.0
                        }
                        "cantSplit" => (),
                        _ => {
                            return Err(
                                "unsupported DOCX table row property or multiple header rows"
                                    .into(),
                            );
                        }
                    }
                }
                continue;
            }
            if !cell.has_tag_name((ns, "tc")) {
                return Err("unsupported DOCX table row content".into());
            }
            let mut value = String::new();
            let mut paragraphs = 0;
            for item in elements(cell) {
                if item.has_tag_name((ns, "tcPr")) {
                    if elements(item).any(|property| {
                        !matches!(
                            property.tag_name().name(),
                            "tcW" | "shd" | "tcMar" | "tcBorders" | "vAlign"
                        )
                    }) {
                        return Err(
                            "merged, spanned and advanced DOCX table cells are unsupported".into(),
                        );
                    }
                    continue;
                }
                if !item.has_tag_name((ns, "p")) {
                    return Err("nested DOCX tables and objects are unsupported".into());
                }
                if paragraphs > 0 {
                    value.push(crate::docs::SOFT_LINE_BREAK);
                }
                paragraphs += 1;
                for run in elements(item) {
                    if run.has_tag_name((ns, "pPr")) {
                        continue;
                    }
                    if !run.has_tag_name((ns, "r")) {
                        return Err("editable DOCX table cells support plain text runs only".into());
                    }
                    let mut page = false;
                    import_run(run, ns, &mut value, &mut page)?;
                    if page {
                        return Err("page breaks in DOCX table cells are unsupported".into());
                    }
                }
            }
            cells.push(value);
        }
        if height.is_some_and(|value| value != row_height) {
            return Err("editable DOCX table needs one minimum row height".into());
        }
        height = Some(row_height);
        rows.push(cells);
        if rows.len() > super::super::super::MAX_CELLS {
            return Err("DOCX table exceeds the report cell budget".into());
        }
    }
    Ok(ReportTable {
        after,
        caption,
        header,
        row_height: height.unwrap_or(22.0),
        rows,
    })
}

struct Styles<'a> {
    ns: &'a str,
    styles: BTreeMap<&'a str, Node<'a, 'a>>,
    maps: BTreeMap<String, String>,
}

impl<'a> Styles<'a> {
    fn new(sheet: &'a roxmltree::Document<'a>, ns: &'a str) -> Self {
        Self {
            ns,
            styles: elements(sheet.root_element())
                .filter(|node| {
                    node.has_tag_name((ns, "style"))
                        && node.attribute((ns, "type")) == Some("paragraph")
                })
                .filter_map(|node| Some((node.attribute((ns, "styleId"))?, node)))
                .collect(),
            maps: BTreeMap::new(),
        }
    }

    fn declare_native(&mut self, report: &mut ImportedReport) -> Result<(), String> {
        for (&key, &node) in &self.styles {
            if let Some(id) = super::super::decode_style_id(key) {
                report.style(&id, self.read(node, 0)?)?;
                self.maps.insert(key.into(), id);
            }
        }
        Ok(())
    }

    fn apply(
        &mut self,
        id: &str,
        report: &mut ImportedReport,
        paragraph: &mut ImportedParagraph,
    ) -> Result<(), String> {
        paragraph.style = match id {
            "Normal" => ParagraphStyle::Normal,
            "Heading1" => ParagraphStyle::Heading1,
            "Heading2" => ParagraphStyle::Heading2,
            "Heading3" => ParagraphStyle::Heading3,
            "Quote" => ParagraphStyle::Quote,
            _ => {
                let base = ["Heading1", "Heading2", "Heading3", "Quote"]
                    .into_iter()
                    .find_map(|suffix| {
                        let candidate = id.strip_suffix(suffix)?;
                        (super::super::decode_style_id(candidate).is_some()
                            && self.maps.contains_key(candidate))
                        .then_some(candidate)
                    })
                    .unwrap_or(id);
                if let Some(native) = self.maps.get(base) {
                    paragraph.named = Some(native.clone());
                } else {
                    let node = *self
                        .styles
                        .get(id)
                        .ok_or_else(|| format!("unsupported DOCX report style {id:?}"))?;
                    let style = self.read(node, 0)?;
                    let key = (self.maps.len() + 1..)
                        .map(|index| format!("import-style-{index}"))
                        .find(|key| !self.maps.values().any(|used| used == key))
                        .expect("available style ID");
                    paragraph.named = Some(report.style(&key, style)?);
                    self.maps.insert(id.into(), key);
                }
                if let Some(level) = self
                    .styles
                    .get(id)
                    .and_then(|&node| child(node, self.ns, "pPr"))
                    .and_then(|node| child(node, self.ns, "outlineLvl"))
                    .and_then(|node| node.attribute((self.ns, "val")))
                {
                    return match level {
                        "0" => {
                            paragraph.style = ParagraphStyle::Heading1;
                            Ok(())
                        }
                        "1" => {
                            paragraph.style = ParagraphStyle::Heading2;
                            Ok(())
                        }
                        "2" => {
                            paragraph.style = ParagraphStyle::Heading3;
                            Ok(())
                        }
                        _ => Err("unsupported DOCX report outline level".into()),
                    };
                }
                ParagraphStyle::Normal
            }
        };
        Ok(())
    }

    fn read(&self, node: Node<'a, 'a>, depth: usize) -> Result<ReportStyle, String> {
        if depth == 16 {
            return Err("DOCX style inheritance is too deep or cyclic".into());
        }
        let ns = self.ns;
        let mut style = if let Some(base) = child(node, ns, "basedOn")
            .and_then(|node| node.attribute((ns, "val")))
            .and_then(|base| self.styles.get(base))
        {
            self.read(*base, depth + 1)?
        } else {
            ReportStyle::default()
        };
        style.name = child(node, ns, "name")
            .and_then(|name| name.attribute((ns, "val")))
            .ok_or("editable DOCX style needs a name")?
            .into();
        if let Some(properties) = child(node, ns, "rPr") {
            if let Some(size) = child(properties, ns, "sz") {
                style.size = number::<u32>(size, ns, "val")? as f32 / 2.0;
            }
            if let Some(color) = child(properties, ns, "color")
                .and_then(|node| node.attribute((ns, "val")))
                .filter(|value| *value != "auto")
            {
                style.color = format!("#{color}");
            }
            if child(properties, ns, "rFonts")
                .and_then(|node| node.attribute((ns, "ascii")))
                .is_some_and(|face| {
                    matches!(
                        face,
                        "DejaVu Serif" | "Times New Roman" | "Liberation Serif" | "Georgia"
                    )
                })
            {
                style.font = ReportFont::Serif;
            }
        }
        if let Some(properties) = child(node, ns, "pPr") {
            if let Some(align) = child(properties, ns, "jc") {
                style.align = match attr(align, ns, "val")? {
                    "left" | "start" => ReportAlign::Left,
                    "right" | "end" => ReportAlign::Right,
                    "center" => ReportAlign::Center,
                    _ => return Err("unsupported DOCX named paragraph alignment".into()),
                };
            }
            if let Some(spacing) = child(properties, ns, "spacing") {
                if let Some(after) = spacing.attribute((ns, "after")) {
                    style.after = after
                        .parse::<u32>()
                        .map_err(|_| "invalid DOCX paragraph after space")?
                        as f32
                        / 20.0;
                }
                if let Some(line) = spacing.attribute((ns, "line")) {
                    let line = line
                        .parse::<u32>()
                        .map_err(|_| "invalid DOCX line spacing")?
                        as f32;
                    style.leading = if spacing.attribute((ns, "lineRule")) == Some("exact") {
                        line / 20.0
                    } else {
                        style.size * line / 240.0
                    };
                }
            }
        }
        style.leading = style.leading.max(style.size);
        Ok(style)
    }
}

fn previous(report: &mut ImportedReport) -> Result<String, String> {
    match report.previous() {
        Some(id) => Ok(id.into()),
        None => report.paragraph(ImportedParagraph::default()),
    }
}

fn child<'a>(node: Node<'a, 'a>, ns: &str, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|child| child.has_tag_name((ns, name)))
}

fn elements<'a, 'b>(node: Node<'a, 'b>) -> impl Iterator<Item = Node<'a, 'b>> {
    node.children().filter(Node::is_element)
}

fn attr<'a>(node: Node<'a, 'a>, ns: &str, name: &str) -> Result<&'a str, String> {
    node.attribute((ns, name))
        .ok_or_else(|| format!("missing DOCX {name} attribute"))
}

fn number<T: std::str::FromStr>(node: Node<'_, '_>, ns: &str, name: &str) -> Result<T, String> {
    attr(node, ns, name)?
        .parse()
        .map_err(|_| format!("invalid DOCX {name} attribute"))
}
