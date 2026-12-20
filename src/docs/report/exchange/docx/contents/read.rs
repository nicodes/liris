use std::collections::{BTreeMap, BTreeSet};

use roxmltree::Node;

use super::{EMPTY_RESULT, HEADING_STYLE};
use crate::docs::report::{ContentsLeader, ReportContents};

const CACHE_LIMIT: usize = 1024;
const INSTRUCTION_LIMIT: usize = 4096;

pub(in crate::docs::report::exchange::docx) struct ImportedContents<'a, 'input> {
    pub node: Node<'a, 'input>,
    pub settings: ReportContents,
    targets: BTreeSet<String>,
    pub includes_outline: bool,
}

impl ImportedContents<'_, '_> {
    pub fn validate_targets(&self, bookmarks: &BTreeMap<String, Option<u8>>) -> Result<(), String> {
        for target in &self.targets {
            if bookmarks.get(target).and_then(|level| *level).is_none() {
                return Err(format!(
                    "DOCX contents link {target:?} does not identify a body heading"
                ));
            }
        }
        Ok(())
    }
}

pub(in crate::docs::report::exchange::docx) fn scan<'a, 'input>(
    body: Node<'a, 'input>,
    ns: &str,
) -> Result<Option<ImportedContents<'a, 'input>>, String> {
    let mut result = None;
    for block in children(body) {
        if !has_field(block, ns) {
            continue;
        }
        if result.is_some() {
            return Err("multiple DOCX tables of contents are unsupported".into());
        }
        result = Some(if block.has_tag_name((ns, "sdt")) {
            read_control(block, ns)?
        } else if block.has_tag_name((ns, "p")) {
            read_empty_field(block, ns)?
        } else {
            return Err(
                "DOCX contents require a single top-level table-of-contents control".into(),
            );
        });
    }
    Ok(result)
}

fn read_empty_field<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &str,
) -> Result<ImportedContents<'a, 'input>, String> {
    // A field refresh may replace an empty contents control with its title paragraph.
    let tokens = tokens(node, ns, true)?;
    let fields_start = tokens
        .iter()
        .take_while(|item| matches!(item, Token::Text(_)))
        .count();
    let style = paragraph_style(node, ns);
    if style != Some(HEADING_STYLE)
        && (fields_start != 0 || !matches!(style, None | Some("Normal" | "TOC1")))
    {
        return Err("DOCX contents outside its control requires an empty generated field".into());
    }
    let mut title = String::new();
    for token in &tokens[..fields_start] {
        if let Token::Text(text) = token {
            title.push_str(text);
        }
    }
    let field = &tokens[fields_start..];
    let (instruction, start) = field_head(field)?;
    if !matches!(&field[start..], [Token::End])
        && !matches!(&field[start..], [Token::Text(value),Token::End] if value.trim() == EMPTY_RESULT)
    {
        return Err("DOCX contents outside its control requires an empty generated field".into());
    }
    let (levels, page_numbers, includes_outline) = settings(&instruction)?;
    let leader = child(node, ns, "pPr")
        .map(|props| cache_leader(props, ns))
        .transpose()?
        .flatten();
    Ok(ImportedContents {
        node,
        settings: ReportContents {
            before: None,
            title,
            levels,
            page_numbers,
            leader: leader.unwrap_or_default(),
        },
        targets: BTreeSet::new(),
        includes_outline,
    })
}

fn has_field(node: Node<'_, '_>, ns: &str) -> bool {
    node.descendants().any(|n| {
        if n.has_tag_name((ns, "fldSimple")) {
            n.attribute((ns, "instr")).is_some_and(is_toc)
        } else if n.has_tag_name((ns, "instrText")) {
            n.text().is_some_and(is_toc)
        } else {
            n.has_tag_name((ns, "docPartGallery"))
                && n.attribute((ns, "val")) == Some("Table of Contents")
        }
    })
}

fn is_toc(instruction: &str) -> bool {
    instruction
        .split_whitespace()
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("TOC"))
}

fn children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn child<'a, 'input>(node: Node<'a, 'input>, ns: &str, tag: &str) -> Option<Node<'a, 'input>> {
    children(node).find(|item| item.has_tag_name((ns, tag)))
}

fn val<'a, 'input>(node: Node<'a, 'input>, ns: &str) -> Option<&'a str> {
    node.attribute((ns, "val"))
}

fn read_control<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &str,
) -> Result<ImportedContents<'a, 'input>, String> {
    let mut control = children(node);
    let props = control
        .next()
        .filter(|item| item.has_tag_name((ns, "sdtPr")))
        .ok_or("DOCX table of contents lacks its control properties")?;
    let content = control
        .next()
        .filter(|item| item.has_tag_name((ns, "sdtContent")))
        .ok_or("DOCX table of contents lacks its field content")?;
    if control.next().is_some() {
        return Err("unsupported DOCX table-of-contents control structure".into());
    }
    let part = child(props, ns, "docPartObj")
        .ok_or("unsupported document part for DOCX table of contents")?;
    if child(part, ns, "docPartGallery").and_then(|gallery| val(gallery, ns))
        != Some("Table of Contents")
        || children(props).any(|item| item != part && !item.has_tag_name((ns, "id")))
        || children(part).any(|item| {
            !item.has_tag_name((ns, "docPartGallery")) && !item.has_tag_name((ns, "docPartUnique"))
        })
    {
        return Err("unsupported DOCX table-of-contents control properties".into());
    }
    let mut paragraphs = children(content).peekable();
    let title = if paragraphs
        .peek()
        .and_then(|paragraph| paragraph_style(*paragraph, ns))
        == Some(HEADING_STYLE)
    {
        let paragraph = paragraphs.next().expect("contents title paragraph");
        let values = tokens(paragraph, ns, true)?;
        let mut title = String::new();
        for token in values {
            match token {
                Token::Text(value) => title.push_str(value),
                _ => return Err("DOCX contents title must be plain text".into()),
            }
        }
        title
    } else {
        String::new()
    };
    let mut rows = Vec::new();
    let mut leader = None;
    for paragraph in paragraphs {
        if !paragraph.has_tag_name((ns, "p")) || rows.len() == CACHE_LIMIT {
            return Err("DOCX contents needs at most 1024 cached paragraph rows".into());
        }
        let props = child(paragraph, ns, "pPr")
            .ok_or("DOCX contents cached row lacks paragraph properties")?;
        let level = match paragraph_style(paragraph, ns) {
            Some("TOC1") => 1,
            Some("TOC2") => 2,
            Some("TOC3") => 3,
            _ => return Err("unsupported DOCX contents cached row style".into()),
        };
        let row_leader = cache_leader(props, ns)?;
        if let Some(current) = row_leader {
            if leader.is_some_and(|previous| previous != current) {
                return Err("DOCX contents with mixed tab leaders are unsupported".into());
            }
            leader = Some(current);
        }
        rows.push((level, tokens(paragraph, ns, true)?));
    }
    let first = &mut rows
        .first_mut()
        .ok_or("missing DOCX table-of-contents field")?
        .1;
    let (instruction, end) = field_head(first)?;
    first.drain(..end);
    let (levels, page_numbers, includes_outline) = settings(&instruction)?;
    let last = &mut rows.last_mut().expect("contents field begins").1;
    if !matches!(last.pop(), Some(Token::End)) {
        return Err("unclosed DOCX table-of-contents field".into());
    }
    let mut targets = BTreeSet::new();
    let empty_field = rows.len() == 1
        && matches!(rows[0].1.as_slice(), [Token::Text(value)] if value.trim() == EMPTY_RESULT);
    if !empty_field {
        for (level, row) in rows {
            if level > levels {
                return Err("DOCX contents cached row exceeds its heading range".into());
            }
            let [Token::Link(link)] = row.as_slice() else {
                return Err("DOCX contents cached rows must be generated internal links".into());
            };
            let anchor = read_link(*link, ns, page_numbers)?;
            if !targets.insert(anchor.to_owned()) {
                return Err("duplicate DOCX contents link target".into());
            }
        }
    }
    Ok(ImportedContents {
        node,
        settings: ReportContents {
            before: None,
            title,
            levels,
            page_numbers,
            leader: leader.unwrap_or_default(),
        },
        targets,
        includes_outline,
    })
}

fn paragraph_style<'a, 'input>(node: Node<'a, 'input>, ns: &str) -> Option<&'a str> {
    if !node.has_tag_name((ns, "p")) {
        return None;
    }
    val(child(child(node, ns, "pPr")?, ns, "pStyle")?, ns)
}

fn cache_leader(props: Node<'_, '_>, ns: &str) -> Result<Option<ContentsLeader>, String> {
    let Some(tabs) = child(props, ns, "tabs") else {
        return Ok(None);
    };
    let mut entries = children(tabs);
    let tab = entries
        .next()
        .filter(|item| item.has_tag_name((ns, "tab")) && val(*item, ns) == Some("right"))
        .ok_or("DOCX contents needs a single right-aligned page-number tab")?;
    if entries.next().is_some()
        || tab
            .attribute((ns, "pos"))
            .and_then(|raw| raw.parse::<u32>().ok())
            .is_none()
    {
        return Err("DOCX contents needs a single valid page-number tab".into());
    }
    let leader = match tab.attribute((ns, "leader")).unwrap_or("none") {
        "none" => ContentsLeader::None,
        "dot" => ContentsLeader::Dot,
        "hyphen" => ContentsLeader::Hyphen,
        "underscore" => ContentsLeader::Underscore,
        _ => return Err("unsupported DOCX contents tab leader".into()),
    };
    Ok(Some(leader))
}

#[derive(Clone, Copy)]
enum Token<'a, 'input> {
    Begin,
    Instruction(&'a str),
    Separate,
    End,
    Text(&'a str),
    Tab,
    Link(Node<'a, 'input>),
}

fn tokens<'a, 'input>(
    container: Node<'a, 'input>,
    ns: &str,
    paragraph: bool,
) -> Result<Vec<Token<'a, 'input>>, String> {
    let mut result = Vec::new();
    for item in children(container) {
        if paragraph && item.has_tag_name((ns, "pPr")) {
            continue;
        }
        if paragraph && item.has_tag_name((ns, "hyperlink")) {
            result.push(Token::Link(item));
            continue;
        }
        if !item.has_tag_name((ns, "r")) {
            return Err("unsupported element in DOCX table-of-contents field".into());
        }
        for part in children(item) {
            if part.tag_name().namespace() != Some(ns) {
                return Err("unsupported DOCX contents field namespace".into());
            }
            let token = match part.tag_name().name() {
                "rPr"
                    if children(part).all(|property| {
                        property.tag_name().namespace() == Some(ns)
                            && matches!(
                                property.tag_name().name(),
                                "rStyle" | "noProof" | "b" | "i" | "color" | "u" | "sz"
                            )
                            && children(property).next().is_none()
                    }) =>
                {
                    continue;
                }
                "fldChar" if children(part).next().is_none() => {
                    if part
                        .attribute((ns, "fldLock"))
                        .is_some_and(|raw| !matches!(raw, "0" | "false" | "off"))
                    {
                        return Err("locked DOCX contents fields are unsupported".into());
                    }
                    match part.attribute((ns, "fldCharType")) {
                        Some("begin") => Token::Begin,
                        Some("separate") => Token::Separate,
                        Some("end") => Token::End,
                        _ => return Err("invalid DOCX contents field delimiter".into()),
                    }
                }
                "instrText" if children(part).next().is_none() => {
                    Token::Instruction(part.text().unwrap_or(""))
                }
                "t" if children(part).next().is_none() => Token::Text(part.text().unwrap_or("")),
                "tab" if children(part).next().is_none() => Token::Tab,
                _ => return Err("unsupported run content in DOCX table-of-contents field".into()),
            };
            result.push(token);
        }
    }
    Ok(result)
}

fn field_head(tokens: &[Token<'_, '_>]) -> Result<(String, usize), String> {
    if !matches!(tokens.first(), Some(Token::Begin)) {
        return Err("DOCX contents requires an unlocked complex TOC field".into());
    }
    let mut instruction = String::new();
    for (index, token) in tokens.iter().enumerate().skip(1) {
        match token {
            Token::Instruction(value) if instruction.len() + value.len() <= INSTRUCTION_LIMIT => {
                instruction.push_str(value)
            }
            Token::Separate if !instruction.trim().is_empty() => {
                return Ok((instruction, index + 1));
            }
            _ => return Err("invalid or oversized DOCX contents field instruction".into()),
        }
    }
    Err("DOCX contents field has no cached result".into())
}

fn settings(instruction: &str) -> Result<(u8, bool, bool), String> {
    let mut terms = instruction.split_whitespace();
    if !terms
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("TOC"))
    {
        return Err("DOCX contents field is missing the TOC instruction".into());
    }
    let mut seen = BTreeSet::new();
    let mut levels = None;
    let mut hidden = None;
    while let Some(term) = terms.next() {
        let option = term.to_ascii_lowercase();
        if !seen.insert(option.clone()) {
            return Err("duplicate DOCX contents field switch".into());
        }
        match option.as_str() {
            "\\o" => levels = read_levels(terms.next()),
            "\\n" => {
                hidden = Some(
                    read_levels(terms.next())
                        .ok_or("DOCX contents must hide page numbers for every heading level")?,
                );
            }
            "\\h" | "\\z" | "\\u" => (),
            _ => return Err(format!("unsupported DOCX contents field switch {term:?}")),
        }
    }
    let levels = levels.ok_or(
        "DOCX contents requires a built-in heading range from level 1 through at most level 3",
    )?;
    if !seen.contains("\\h") {
        return Err("DOCX contents must use internal hyperlinks".into());
    }
    if hidden.is_some_and(|value| value != levels) {
        return Err("DOCX contents must hide page numbers for every heading level".into());
    }
    Ok((levels, hidden.is_none(), seen.contains("\\u")))
}

fn read_levels(value: Option<&str>) -> Option<u8> {
    match value? {
        "\"1-1\"" => Some(1),
        "\"1-2\"" => Some(2),
        "\"1-3\"" => Some(3),
        _ => None,
    }
}

fn read_link<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &str,
    page_numbers: bool,
) -> Result<&'a str, String> {
    let anchor = node
        .attribute((ns, "anchor"))
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 40
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
        .ok_or("DOCX contents link requires a valid local bookmark")?;
    if node
        .attributes()
        .any(|attr| attr.namespace() != Some(ns) || !matches!(attr.name(), "anchor" | "history"))
    {
        return Err("external or unsupported DOCX contents link".into());
    }
    let cached = tokens(node, ns, false)?;
    let text_end = cached
        .iter()
        .take_while(|token| matches!(token, Token::Text(_)))
        .count();
    if text_end == 0 {
        return Err("DOCX contents link lacks cached heading text".into());
    }
    let tail = &cached[text_end..];
    if !page_numbers {
        if !tail.is_empty() {
            return Err("DOCX contents with hidden page numbers contains a page field".into());
        }
        return Ok(anchor);
    }
    let [Token::Tab, tail @ ..] = tail else {
        return Err("numbered DOCX contents rows need a right-aligned page label".into());
    };
    let (instruction, result) = field_head(tail)?;
    let mut parts = instruction.split_whitespace();
    if !parts
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("PAGEREF"))
        || parts.next() != Some(anchor)
        || !matches!(parts.next(), None | Some("\\h"))
        || parts.next().is_some()
    {
        return Err("DOCX contents page field must reference its own internal bookmark".into());
    }
    let cached = &tail[result..];
    if !matches!(cached.last(), Some(Token::End))
        || cached.len() < 2
        || cached[..cached.len() - 1]
            .iter()
            .any(|token| !matches!(token, Token::Text(_)))
    {
        return Err("invalid DOCX contents cached page label".into());
    }
    Ok(anchor)
}
