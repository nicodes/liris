use std::collections::{BTreeMap, HashSet};

use roxmltree::Node;

use super::{CAPTION, FO, MANIFEST, MIME, OFFICE, STYLE, TABLE, TEXT};
use crate::docs::{
    Docs, Marks, ParagraphStyle, SOFT_LINE_BREAK,
    report::{
        ReportAlign, ReportFont, ReportNumbering, ReportPaper, ReportReferenceFormat,
        ReportSection, ReportStyle, ReportTable,
        exchange::{
            Archive,
            import::{ImportedParagraph, ImportedReference, ImportedReport},
            xml,
        },
    },
};

type Element<'a> = Node<'a, 'a>;
type StyleMap<'a> = BTreeMap<(&'a str, &'a str), Element<'a>>;

pub(in crate::docs::report::exchange) fn read(bytes: &[u8]) -> Result<Docs, String> {
    let mut file = Archive::read(bytes, allowed)?;
    if file.part("mimetype")? != MIME {
        return Err("unsupported ODT MIME type".into());
    }
    validate_manifest(&file.part("META-INF/manifest.xml")?)?;
    let content = file.part("content.xml")?;
    let styles = file.part("styles.xml")?;
    let content = xml(&content)?;
    let styles = xml(&styles)?;
    let root = content.root_element();
    if !root.has_tag_name((OFFICE, "document-content"))
        || !styles
            .root_element()
            .has_tag_name((OFFICE, "document-styles"))
    {
        return Err("invalid ODT content or styles root".into());
    }
    let story = child(root, OFFICE, "body")
        .and_then(|body| child(body, OFFICE, "text"))
        .ok_or("missing ODT text story")?;
    let mut style = Styles::collect(root, styles.root_element())?;
    for root in [root, styles.root_element()] {
        if child(root, OFFICE, "scripts").is_some_and(|scripts| elements(scripts).next().is_some())
        {
            return Err("active ODT content is unsupported".into());
        }
    }
    let mut modes = style.modes()?;
    let mut with_report = !modes.is_empty()
        || elements(story).any(|node| {
            node.tag_name().namespace() == Some(TABLE)
                || node
                    .descendants()
                    .any(|child| child.has_tag_name((TEXT, "bookmark-ref")))
        });
    let paper = modes
        .values()
        .next()
        .map_or_else(ReportPaper::default, |(paper, _)| paper.clone());
    if modes.values().any(|(mode, _)| {
        (mode.height - paper.height).abs() > 0.15
            || (mode.width - paper.width).abs() > 0.15
            || (mode.margin - paper.margin).abs() > 0.15
    }) {
        return Err("ODT report sections must share physical dimensions and margins".into());
    }
    let mut report = ImportedReport::new(paper);
    with_report |= style.declare_native(&mut report)?;
    let mut sections = 0;
    let mut nodes = elements(story).peekable();
    let mut used_masters = HashSet::new();
    while let Some(node) = nodes.next() {
        if node.has_tag_name((TEXT, "p")) || node.has_tag_name((TEXT, "h")) {
            let paragraph_style = node.attribute((TEXT, "style-name")).unwrap_or("Standard");
            let mode = style.paragraph(paragraph_style)?;
            let mut paragraph = read_paragraph(node, &style)?;
            if mode.caption {
                if mode.master.is_some()
                    || mode.before
                    || mode.after
                    || !paragraph.fields.is_empty()
                {
                    return Err("unsupported layout or fields on an ODT table caption".into());
                }
                let table = nodes
                    .next()
                    .filter(|node| node.has_tag_name((TABLE, "table")))
                    .ok_or("ODT report caption must precede its table")?;
                let anchor = previous(&mut report)?;
                report.table(
                    parse_table(table, &style, anchor, paragraph.text)?,
                    paragraph.bookmarks,
                )?;
                with_report = true;
                continue;
            }
            if mode.before && mode.master.is_none() && report.previous().is_some() {
                report.page_break()?;
            }
            paragraph.page_break = mode.after;
            paragraph.style = if node.has_tag_name((TEXT, "h")) {
                match node.attribute((TEXT, "outline-level")).unwrap_or("1") {
                    "1" => ParagraphStyle::Heading1,
                    "2" => ParagraphStyle::Heading2,
                    "3" => ParagraphStyle::Heading3,
                    _ => return Err("ODT report supports three heading levels".into()),
                }
            } else {
                mode.builtin.unwrap_or_default()
            };
            if let Some(name) = mode.named {
                let id = style.import_style(name, &mut report)?;
                paragraph.named = Some(id);
                with_report = true;
            }
            let was_empty = report.previous().is_none();
            let id = report.paragraph(paragraph)?;
            if let Some(master) = mode.master {
                used_masters.insert(master);
                let (_, mut section) = modes
                    .get(master)
                    .cloned()
                    .ok_or_else(|| format!("unknown ODT page style {master:?}"))?;
                section.start_number = mode.restart;
                report.section(section, if was_empty { None } else { Some(id) })?;
                sections += 1;
            }
        } else if node.has_tag_name((TABLE, "table")) {
            let anchor = previous(&mut report)?;
            report.table(
                parse_table(node, &style, anchor, String::new())?,
                Vec::new(),
            )?;
            with_report = true;
        } else {
            return Err(format!(
                "unsupported ODT story element {}",
                node.tag_name().name()
            ));
        }
    }
    if sections == 0
        && let Some((_, section)) = modes
            .remove("Standard")
            .or_else(|| (modes.len() == 1).then(|| modes.pop_first().expect("single master").1))
    {
        report.section(section, None)?;
    } else if sections > 0
        && let Some((_, section)) = modes.get("Standard")
        && !used_masters.contains("Standard")
    {
        report.section(section.clone(), None)?;
    }
    report.finish(with_report)
}

fn previous(report: &mut ImportedReport) -> Result<String, String> {
    if let Some(id) = report.previous() {
        return Ok(id.into());
    }
    report.paragraph(ImportedParagraph::default())
}

fn allowed(name: &str) -> bool {
    matches!(
        name,
        "mimetype"
            | "META-INF/manifest.xml"
            | "content.xml"
            | "styles.xml"
            | "meta.xml"
            | "settings.xml"
    )
}

fn validate_manifest(source: &str) -> Result<(), String> {
    let manifest = xml(source)?;
    let root = manifest.root_element();
    if !root.has_tag_name((MANIFEST, "manifest")) {
        return Err("invalid ODT manifest".into());
    }
    let mut entries = HashSet::new();
    for item in elements(root) {
        if !item.has_tag_name((MANIFEST, "file-entry")) || elements(item).next().is_some() {
            return Err("encrypted or active ODT content is unsupported".into());
        }
        let name = item
            .attribute((MANIFEST, "full-path"))
            .ok_or("missing ODT manifest path")?;
        if !entries.insert(name) {
            return Err("duplicate ODT manifest path".into());
        }
        let kind = item
            .attribute((MANIFEST, "media-type"))
            .ok_or("missing ODT manifest MIME type")?;
        if name == "/" && kind == MIME
            || matches!(
                name,
                "content.xml" | "styles.xml" | "meta.xml" | "settings.xml"
            ) && kind == "text/xml"
        {
            continue;
        }
        return Err(format!("unsupported ODT manifest entry {name:?}"));
    }
    if !entries.contains("/") || !entries.contains("content.xml") || !entries.contains("styles.xml")
    {
        return Err("ODT manifest is missing required entries".into());
    }
    Ok(())
}

fn read_paragraph(node: Element<'_>, styles: &Styles<'_>) -> Result<ImportedParagraph, String> {
    let mut paragraph = ImportedParagraph::default();
    let mut endings = HashSet::new();
    walk(
        node,
        styles,
        Marks::default(),
        0,
        &mut paragraph,
        &mut endings,
    )?;
    if endings.len() != paragraph.bookmarks.len()
        || paragraph
            .bookmarks
            .iter()
            .any(|name| !endings.contains(name))
    {
        return Err("editable ODT bookmark ranges must begin and end within one paragraph".into());
    }
    Ok(paragraph)
}

fn walk(
    node: Element<'_>,
    styles: &Styles<'_>,
    marks: Marks,
    depth: usize,
    paragraph: &mut ImportedParagraph,
    endings: &mut HashSet<String>,
) -> Result<(), String> {
    if depth > 32 {
        return Err("ODT text span nesting exceeds 32 levels".into());
    }
    for part in node.children() {
        if let Some(value) = part.text().filter(|_| part.is_text()) {
            paragraph.push(value, marks)?;
            continue;
        }
        if !part.is_element() {
            continue;
        }
        if part.tag_name().namespace() != Some(TEXT) {
            return Err("unsupported namespace in editable ODT text".into());
        }
        match part.tag_name().name() {
            "s" => {
                let count = bounded_count(part, TEXT, "c", 4096)?;
                paragraph.push(&" ".repeat(count), marks)?;
            }
            "line-break" => paragraph.push(SOFT_LINE_BREAK.encode_utf8(&mut [0; 4]), marks)?,
            "tab" => paragraph.push("\t", marks)?,
            "span" => {
                let name = part
                    .attribute((TEXT, "style-name"))
                    .ok_or("ODT span lacks a style")?;
                let nested = styles.marks(name, marks, 0)?;
                walk(part, styles, nested, depth + 1, paragraph, endings)?;
            }
            "bookmark-start" | "bookmark" => {
                let name = part
                    .attribute((TEXT, "name"))
                    .ok_or("ODT bookmark is missing its name")?
                    .to_owned();
                if paragraph.bookmarks.contains(&name) {
                    return Err("duplicate ODT bookmark".into());
                }
                if part.has_tag_name((TEXT, "bookmark")) {
                    endings.insert(name.clone());
                }
                paragraph.bookmarks.push(name);
            }
            "bookmark-end" => {
                let name = part
                    .attribute((TEXT, "name"))
                    .ok_or("ODT bookmark is missing its name")?;
                if !endings.insert(name.into()) {
                    return Err("duplicate ODT bookmark end".into());
                }
            }
            "bookmark-ref" | "reference-ref" => {
                let target = part
                    .attribute((TEXT, "ref-name"))
                    .ok_or("ODT reference is missing its target")?;
                let format = match part.attribute((TEXT, "reference-format")).unwrap_or("text") {
                    "page" => ReportReferenceFormat::Page,
                    "text" => ReportReferenceFormat::Text,
                    _ => return Err("unsupported ODT cross-reference format".into()),
                };
                if elements(part).next().is_some() {
                    return Err("unsupported ODT reference field content".into());
                }
                paragraph.fields.push(ImportedReference {
                    target: target.into(),
                    format,
                    suffix: String::new(),
                });
            }
            _ => {
                return Err(format!(
                    "unsupported editable ODT text element {}",
                    part.tag_name().name()
                ));
            }
        }
    }
    Ok(())
}

fn parse_table(
    node: Element<'_>,
    styles: &Styles<'_>,
    after: String,
    caption: String,
) -> Result<ReportTable, String> {
    let mut height = None;
    let mut header = false;
    let mut rows = Vec::new();
    for item in elements(node) {
        if item.has_tag_name((TABLE, "table-column")) {
            bounded_count(item, TABLE, "number-columns-repeated", 16)?;
            continue;
        }
        if item.has_tag_name((TABLE, "table-header-rows")) {
            if header || !rows.is_empty() {
                return Err("ODT table header must be first".into());
            }
            header = true;
            let mut headers = elements(item);
            let row = headers.next().ok_or("ODT table header is empty")?;
            if headers.next().is_some()
                || row
                    .attribute((TABLE, "number-rows-repeated"))
                    .is_some_and(|n| n != "1")
            {
                return Err("editable ODT tables support one repeating header row".into());
            }
            table_row(row, styles, &mut height, &mut rows)?;
        } else {
            table_row(item, styles, &mut height, &mut rows)?;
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

fn table_row(
    node: Element<'_>,
    styles: &Styles<'_>,
    height: &mut Option<f32>,
    rows: &mut Vec<Vec<String>>,
) -> Result<(), String> {
    if !node.has_tag_name((TABLE, "table-row")) {
        return Err("unsupported ODT table element".into());
    }
    let row_style = node
        .attribute((TABLE, "style-name"))
        .and_then(|name| styles.styles.get(&("table-row", name)).copied());
    let height_property = row_style.and_then(|node| child(node, STYLE, "table-row-properties"));
    if height_property.is_some_and(|node| node.attribute((STYLE, "row-height")).is_some()) {
        return Err("exact-height ODT table rows are unsupported".into());
    }
    let row_height = height_property
        .and_then(|node| node.attribute((STYLE, "min-row-height")))
        .map(length)
        .transpose()?
        .unwrap_or(22.0);
    if height.is_some_and(|value| value != row_height) {
        return Err("editable ODT table needs one minimum row height".into());
    }
    *height = Some(row_height);
    let mut cells = Vec::new();
    for cell in elements(node) {
        if !cell.has_tag_name((TABLE, "table-cell"))
            || cell.attribute((TABLE, "formula")).is_some()
            || ["number-columns-spanned", "number-rows-spanned"]
                .iter()
                .any(|key| cell.attribute((TABLE, *key)).is_some_and(|n| n != "1"))
            || cell
                .attribute((OFFICE, "value-type"))
                .is_some_and(|kind| kind != "string")
        {
            return Err("merged, numerical and formula ODT table cells are unsupported".into());
        }
        let mut text = String::new();
        for (index, p) in elements(cell).enumerate() {
            if !p.has_tag_name((TEXT, "p")) {
                return Err("nested ODT tables and objects are unsupported".into());
            }
            let paragraph = read_paragraph(p, styles)?;
            if !paragraph.bookmarks.is_empty() || !paragraph.fields.is_empty() {
                return Err("content references inside ODT table cells are unsupported".into());
            }
            if index > 0 {
                text.push(SOFT_LINE_BREAK);
            }
            text.push_str(&paragraph.text);
        }
        let count = bounded_count(cell, TABLE, "number-columns-repeated", 16)?;
        if cells.len() + count > 16 || text.len() > super::super::super::MAX_CELL_BYTES {
            return Err("ODT table exceeds report cell or column limits".into());
        }
        cells.extend(std::iter::repeat_n(text, count));
    }
    let count = bounded_count(
        node,
        TABLE,
        "number-rows-repeated",
        super::super::super::MAX_CELLS,
    )?;
    if cells.is_empty() || (rows.len() + count) * cells.len() > super::super::super::MAX_CELLS {
        return Err("ODT table exceeds report cell limit".into());
    }
    rows.extend(std::iter::repeat_n(cells, count));
    Ok(())
}

struct ParagraphMode<'a> {
    named: Option<&'a str>,
    builtin: Option<ParagraphStyle>,
    master: Option<&'a str>,
    restart: Option<usize>,
    before: bool,
    after: bool,
    caption: bool,
}

struct Styles<'a> {
    styles: StyleMap<'a>,
    layouts: BTreeMap<&'a str, Element<'a>>,
    masters: BTreeMap<&'a str, Element<'a>>,
    mapped: BTreeMap<&'a str, String>,
}

impl<'a> Styles<'a> {
    fn collect(content: Element<'a>, styles: Element<'a>) -> Result<Self, String> {
        let mut result = Self {
            styles: BTreeMap::new(),
            layouts: BTreeMap::new(),
            masters: BTreeMap::new(),
            mapped: BTreeMap::new(),
        };
        for root in [styles, content] {
            for group in elements(root).filter(|group| {
                matches!(
                    group.tag_name().name(),
                    "styles" | "automatic-styles" | "master-styles"
                )
            }) {
                for node in elements(group) {
                    if let Some(name) = node.attribute((STYLE, "name")) {
                        match node.tag_name().name() {
                            "style" => {
                                let family = node
                                    .attribute((STYLE, "family"))
                                    .ok_or("missing ODT style family")?;
                                if result.styles.insert((family, name), node).is_some() {
                                    return Err("duplicate ODT style".into());
                                }
                            }
                            "page-layout" => {
                                if result.layouts.insert(name, node).is_some() {
                                    return Err("duplicate ODT page layout".into());
                                }
                            }
                            "master-page" => {
                                if result.masters.insert(name, node).is_some() {
                                    return Err("duplicate ODT master page".into());
                                }
                            }
                            _ => (),
                        }
                    }
                }
            }
        }
        Ok(result)
    }

    fn paragraph(&self, start: &'a str) -> Result<ParagraphMode<'a>, String> {
        let mut result = ParagraphMode {
            named: None,
            builtin: None,
            master: None,
            restart: None,
            before: false,
            after: false,
            caption: false,
        };
        let mut key = start;
        for _ in 0..16 {
            result.caption |= key == CAPTION;
            if let Some(builtin) = builtin(key) {
                result.builtin = Some(builtin);
                return Ok(result);
            }
            let node = self
                .styles
                .get(&("paragraph", key))
                .copied()
                .ok_or_else(|| format!("unknown ODT paragraph style {key:?}"))?;
            result.master = result
                .master
                .or(node.attribute((STYLE, "master-page-name")));
            if let Some(props) = child(node, STYLE, "paragraph-properties") {
                result.before |= props.attribute((FO, "break-before")) == Some("page");
                result.after |= props.attribute((FO, "break-after")) == Some("page");
                if result.restart.is_none() {
                    result.restart = props
                        .attribute((STYLE, "page-number"))
                        .filter(|value| *value != "auto")
                        .map(str::parse)
                        .transpose()
                        .map_err(|_| "invalid ODT page number restart")?;
                }
            }
            if node
                .parent()
                .is_some_and(|parent| parent.has_tag_name((OFFICE, "styles")))
            {
                result.named = Some(key);
                return Ok(result);
            }
            if let Some(parent) = node.attribute((STYLE, "parent-style-name")) {
                key = parent;
            } else {
                return Ok(result);
            }
        }
        Err("ODT paragraph style inheritance is too deep or cyclic".into())
    }

    fn declare_native(&mut self, report: &mut ImportedReport) -> Result<bool, String> {
        for &(family, key) in self.styles.keys() {
            if family == "paragraph"
                && let Some(id) = super::super::decode_style_id(key)
            {
                report.style(&id, self.style(key, 0)?)?;
                self.mapped.insert(key, id);
            }
        }
        Ok(!self.mapped.is_empty())
    }

    fn import_style(
        &mut self,
        key: &'a str,
        report: &mut ImportedReport,
    ) -> Result<String, String> {
        if let Some(id) = self.mapped.get(key) {
            return Ok(id.clone());
        }
        let style = self.style(key, 0)?;
        let id = (self.mapped.len() + 1..)
            .map(|index| format!("import-style-{index}"))
            .find(|key| !self.mapped.values().any(|used| used == key))
            .expect("available style ID");
        let id = report.style(&id, style)?;
        self.mapped.insert(key, id.clone());
        Ok(id)
    }

    fn style(&self, key: &str, depth: usize) -> Result<ReportStyle, String> {
        if depth == 16 {
            return Err("ODT style inheritance is too deep or cyclic".into());
        }
        let node = self
            .styles
            .get(&("paragraph", key))
            .copied()
            .ok_or("missing ODT style")?;
        let mut style = if let Some(parent) = node
            .attribute((STYLE, "parent-style-name"))
            .filter(|name| self.styles.contains_key(&("paragraph", *name)))
        {
            self.style(parent, depth + 1)?
        } else {
            ReportStyle::default()
        };
        style.name = node
            .attribute((STYLE, "display-name"))
            .unwrap_or(key)
            .into();
        if let Some(props) = child(node, STYLE, "text-properties") {
            if let Some(size) = props.attribute((FO, "font-size")) {
                style.size = length(size)?;
            }
            if let Some(color) = props.attribute((FO, "color")) {
                style.color = color.into();
            }
            if props
                .attribute((FO, "font-family"))
                .or_else(|| props.attribute((STYLE, "font-name")))
                .is_some_and(|family| {
                    matches!(
                        family,
                        "DejaVu Serif" | "Times New Roman" | "Liberation Serif" | "Georgia"
                    )
                })
            {
                style.font = ReportFont::Serif;
            }
        }
        if let Some(props) = child(node, STYLE, "paragraph-properties") {
            if let Some(align) = props.attribute((FO, "text-align")) {
                style.align = match align {
                    "left" | "start" => ReportAlign::Left,
                    "right" | "end" => ReportAlign::Right,
                    "center" => ReportAlign::Center,
                    _ => return Err("unsupported ODT paragraph alignment".into()),
                };
            }
            if let Some(after) = props.attribute((FO, "margin-bottom")) {
                style.after = length(after)?;
            }
            if let Some(line) = props.attribute((FO, "line-height")) {
                style.leading = if let Some(line) = line.strip_suffix('%') {
                    let ratio = line
                        .parse::<f32>()
                        .map_err(|_| "invalid ODT proportional line spacing")?;
                    style.size * ratio / 100.0
                } else {
                    length(line)?
                };
            }
        }
        style.leading = style.leading.max(style.size);
        Ok(style)
    }

    fn marks(&self, key: &str, mut marks: Marks, depth: usize) -> Result<Marks, String> {
        if depth == 16 {
            return Err("ODT text style inheritance is too deep or cyclic".into());
        }
        let node = self
            .styles
            .get(&("text", key))
            .copied()
            .ok_or_else(|| format!("unknown ODT text style {key:?}"))?;
        if let Some(parent) = node.attribute((STYLE, "parent-style-name")) {
            marks = self.marks(parent, marks, depth + 1)?;
        }
        if let Some(props) = child(node, STYLE, "text-properties") {
            for (key, value, on, off, mark) in [
                (FO, "font-weight", "bold", "normal", &mut marks.bold),
                (FO, "font-style", "italic", "normal", &mut marks.italic),
                (
                    STYLE,
                    "text-underline-style",
                    "solid",
                    "none",
                    &mut marks.underline,
                ),
                (
                    STYLE,
                    "text-line-through-style",
                    "solid",
                    "none",
                    &mut marks.strike,
                ),
            ] {
                if let Some(value) = props.attribute((key, value)) {
                    if value == on {
                        *mark = Some(true);
                    } else if value == off {
                        *mark = Some(false);
                    } else {
                        return Err("ODT uses an unsupported character formatting value".into());
                    }
                }
            }
        }
        Ok(marks)
    }

    fn modes(&self) -> Result<BTreeMap<&'a str, (ReportPaper, ReportSection)>, String> {
        self.masters
            .iter()
            .map(|(&name, &node)| {
                let layout = node
                    .attribute((STYLE, "page-layout-name"))
                    .and_then(|id| self.layouts.get(id).copied())
                    .ok_or("missing ODT physical page layout")?;
                let properties = child(layout, STYLE, "page-layout-properties")
                    .ok_or("missing ODT page layout properties")?;
                let points = |key| {
                    properties
                        .attribute((FO, key))
                        .ok_or_else(|| "missing ODT page size or margin".to_owned())
                        .and_then(length)
                };
                let width = points("page-width")?;
                let height = points("page-height")?;
                let left = points("margin-left")?;
                let right = points("margin-right")?;
                let top = points("margin-top")?;
                let bottom = points("margin-bottom")?;
                if (right - left).abs() > 0.15
                    || !body_margin(layout, "header-style", "margin-bottom", top, left)?
                    || !body_margin(layout, "footer-style", "margin-top", bottom, left)?
                {
                    return Err("ODT report body margins must be equal on all four edges".into());
                }
                let header = running(node, "header")?;
                let footer = running(node, "footer")?;
                let numbering = if !header.contains("{page}") && !footer.contains("{page}") {
                    ReportNumbering::None
                } else {
                    match properties.attribute((STYLE, "num-format")).unwrap_or("1") {
                        "1" => ReportNumbering::Decimal,
                        "i" => ReportNumbering::LowerRoman,
                        "I" => ReportNumbering::UpperRoman,
                        "a" => ReportNumbering::LowerLetter,
                        "A" => ReportNumbering::UpperLetter,
                        _ => return Err("unsupported ODT page label format".into()),
                    }
                };
                Ok((
                    name,
                    (
                        ReportPaper {
                            width,
                            height,
                            margin: left,
                        },
                        ReportSection {
                            header,
                            footer,
                            numbering,
                            ..ReportSection::default()
                        },
                    ),
                ))
            })
            .collect()
    }
}

fn body_margin(
    layout: Element<'_>,
    group: &str,
    gap: &str,
    margin: f32,
    expected: f32,
) -> Result<bool, String> {
    let Some(properties) =
        child(layout, STYLE, group).and_then(|node| child(node, STYLE, "header-footer-properties"))
    else {
        return Ok((margin - expected).abs() <= 0.15);
    };
    let height = properties
        .attribute((FO, "min-height"))
        .or_else(|| properties.attribute((SVG, "height")))
        .map(length)
        .transpose()?
        .unwrap_or(0.0);
    let gap = properties
        .attribute((FO, gap))
        .map(length)
        .transpose()?
        .unwrap_or(0.0);
    let matches = |value: f32| (value - expected).abs() <= 0.15;
    // Some editors serialize the running area's full extent as its minimum height.
    Ok(matches(margin + height + gap)
        || (properties.attribute((STYLE, "dynamic-spacing")) == Some("false")
            && matches(margin + height)))
}
const SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";

fn running(master: Element<'_>, kind: &str) -> Result<String, String> {
    let Some(node) = child(master, STYLE, kind) else {
        return Ok(String::new());
    };
    let mut result = String::new();
    let mut lines = elements(node);
    if let Some(p) = lines.next() {
        if !p.has_tag_name((TEXT, "p")) || lines.next().is_some() {
            return Err("editable ODT running text supports one paragraph".into());
        }
        for item in p.children() {
            if item.is_text() {
                result.push_str(item.text().unwrap_or(""));
            } else if item.has_tag_name((TEXT, "s")) {
                result.push_str(&" ".repeat(bounded_count(item, TEXT, "c", 256)?));
            } else if item.has_tag_name((TEXT, "page-number"))
                && matches!(
                    item.attribute((TEXT, "select-page")),
                    None | Some("current")
                )
            {
                result.push_str("{page}");
            } else if item.is_element() {
                return Err("unsupported ODT running text element".into());
            }
        }
    }
    Ok(result)
}

fn length(value: &str) -> Result<f32, String> {
    let (text, ratio) = [
        ("pt", 1.0),
        ("in", 72.0),
        ("cm", 72.0 / 2.54),
        ("mm", 72.0 / 25.4),
        ("pc", 12.0),
    ]
    .into_iter()
    .find_map(|(unit, ratio)| Some((value.strip_suffix(unit)?, ratio)))
    .or_else(|| (value == "0").then_some((value, 1.0)))
    .ok_or_else(|| format!("unsupported point measure {value:?}"))?;
    let value = text
        .parse::<f32>()
        .map_err(|_| "invalid ODT point measure")?
        * ratio;
    if (0.0..=4000.0).contains(&value) {
        Ok(value)
    } else {
        Err("ODT point measure is outside its limit".into())
    }
}

fn builtin(name: &str) -> Option<ParagraphStyle> {
    match name {
        "Normal" | "Standard" => Some(ParagraphStyle::Normal),
        "Heading1" | "Heading_20_1" => Some(ParagraphStyle::Heading1),
        "Heading2" | "Heading_20_2" => Some(ParagraphStyle::Heading2),
        "Heading3" | "Heading_20_3" => Some(ParagraphStyle::Heading3),
        "Quote" | "Quotations" => Some(ParagraphStyle::Quote),
        _ => None,
    }
}

fn bounded_count(node: Element<'_>, ns: &str, key: &str, max: usize) -> Result<usize, String> {
    let count = node
        .attribute((ns, key))
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "invalid ODT repeat count")?
        .unwrap_or(1);
    if (1..=max).contains(&count) {
        Ok(count)
    } else {
        Err("ODT repeat count exceeds its supported limit".into())
    }
}

fn child<'a>(node: Element<'a>, ns: &str, name: &str) -> Option<Element<'a>> {
    elements(node).find(|child| child.has_tag_name((ns, name)))
}
fn elements(node: Element<'_>) -> impl Iterator<Item = Element<'_>> {
    node.children().filter(Node::is_element)
}
