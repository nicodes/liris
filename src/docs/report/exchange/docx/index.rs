//! Bounded Word index field profile. Word field syntax and XML escaping are distinct.

use std::fmt::Write as _;

use super::super::text;
use crate::docs::{Marks, docx::write_run, report::IndexRead};

pub(super) const INDEX: &str = r#"INDEX \h "A""#;

pub(super) fn check_term(term: &str) -> Result<(), String> {
    if term.contains([':', '"', '\\']) {
        return Err(
            "DOCX index terms cannot contain colon, quote or backslash field syntax".into(),
        );
    }
    Ok(())
}

pub(super) fn parse_xe(instruction: &str) -> Result<&str, String> {
    let term = instruction
        .trim()
        .strip_prefix("XE ")
        .map(str::trim)
        .and_then(|value| value.strip_prefix('"'))
        .and_then(|value| value.strip_suffix('"'))
        .ok_or("DOCX index entries require XE with one quoted term and no switches")?;
    check_term(term)?;
    if term.is_empty() || term.len() > 160 || term.trim() != term {
        return Err("DOCX XE term must be 1–160 bytes without surrounding whitespace".into());
    }
    Ok(term)
}

pub(super) fn write_xe(xml: &mut String, term: &str) -> Result<(), String> {
    check_term(term)?;
    let code = text(&format!(r#"XE "{term}""#))?;
    const HIDDEN: &str = "<w:r><w:rPr><w:vanish/></w:rPr>";
    let _ = write!(
        xml,
        "{HIDDEN}<w:fldChar w:fldCharType=\"begin\"/></w:r>{HIDDEN}<w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r>{HIDDEN}<w:fldChar w:fldCharType=\"separate\"/></w:r>{HIDDEN}<w:fldChar w:fldCharType=\"end\"/></w:r>"
    );
    Ok(())
}

pub(super) fn supported_index(instruction: &str) -> bool {
    matches!(instruction.trim(), "INDEX" | INDEX)
}

pub(super) fn write_index(xml: &mut String, title: &str, index: &IndexRead) -> Result<(), String> {
    xml.push_str("<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/><w:pageBreakBefore/></w:pPr>");
    write_run(xml, title, Marks::default())?;
    let code = text(INDEX)?;
    let _ = write!(
        xml,
        "<w:r><w:fldChar w:fldCharType=\"begin\" w:dirty=\"true\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>"
    );
    for row in cache_lines(index) {
        cached_line(xml, &row)?;
    }
    xml.push_str("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>");
    Ok(())
}

fn cached_line(xml: &mut String, line: &str) -> Result<(), String> {
    let line = text(line)?;
    let _ = write!(
        xml,
        "<w:r><w:rPr><w:b w:val=\"0\"/><w:sz w:val=\"22\"/></w:rPr><w:br/><w:t xml:space=\"preserve\">{line}</w:t></w:r>"
    );
    Ok(())
}

pub(super) fn cache_lines(index: &IndexRead) -> Vec<String> {
    let mut lines = Vec::new();
    let mut last = "";
    for entry in &index.entries {
        if last != entry.heading {
            last = &entry.heading;
            lines.push(last.to_owned());
        }
        lines.push(format!("{}, {}", entry.term, entry.labels.join(", ")));
    }
    lines
}
