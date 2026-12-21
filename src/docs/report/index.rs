//! Saved paragraph marks and their derived alphabetical report index.
use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::{Report, require_paragraph, validate_id};

pub(super) const MAX_MARKS: usize = 256;
const MAX_TERM_BYTES: usize = 160;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportIndex {
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportIndexMark {
    pub paragraph: String,
    pub term: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct IndexPage {
    pub physical: usize,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct IndexEntry {
    pub term: String,
    pub heading: String,
    pub marks: Vec<String>,
    pub pages: Vec<IndexPage>,
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct IndexRead {
    pub physical: Option<usize>,
    pub entries: Vec<IndexEntry>,
}

fn validate_label(label: &str, field: &str) -> Result<(), String> {
    if label.is_empty()
        || label.trim() != label
        || label.len() > MAX_TERM_BYTES
        || label
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "report index {field} needs 1–{MAX_TERM_BYTES} bytes of single-line text without surrounding whitespace"
        ));
    }
    Ok(())
}

pub(super) fn validate(report: &Report, paragraphs: &HashSet<&String>) -> Result<(), String> {
    if report.index_marks.len() > MAX_MARKS {
        return Err(format!("a report supports at most {MAX_MARKS} index marks"));
    }
    if let Some(settings) = &report.index {
        validate_label(&settings.title, "title")?;
    }
    for (id, mark) in &report.index_marks {
        validate_id(id)?;
        require_paragraph(paragraphs, &mark.paragraph)?;
        validate_label(&mark.term, "term")?;
    }
    Ok(())
}

fn display_term(term: &str) -> String {
    term.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .nfc()
        .collect()
}

pub(super) fn resolve(
    report: &Report,
    mut resolve_page: impl FnMut(&str) -> IndexPage,
) -> IndexRead {
    let mut terms = BTreeMap::<String, IndexEntry>::new();
    // Iteration by stable mark ID also gives a deterministic display spelling
    // when capitalization differs across marks of the same normalized term.
    for (id, mark) in &report.index_marks {
        let term = display_term(&mark.term);
        let key: String = term.to_lowercase().nfc().collect();
        let entry = terms.entry(key).or_insert_with(|| IndexEntry {
            heading: term
                .chars()
                .next()
                .expect("nonempty validated term")
                .to_uppercase()
                .collect(),
            term,
            marks: Vec::new(),
            pages: Vec::new(),
            labels: Vec::new(),
        });
        entry.marks.push(id.clone());
        entry.pages.push(resolve_page(&mark.paragraph));
    }
    for entry in terms.values_mut() {
        entry.pages.sort_unstable_by_key(|page| page.physical);
        entry.pages.dedup_by_key(|page| page.physical);
        let mut labels = BTreeSet::new();
        entry.labels = entry
            .pages
            .iter()
            .filter(|page| labels.insert(page.label.as_str()))
            .map(|page| page.label.clone())
            .collect();
    }
    IndexRead {
        physical: None,
        entries: terms.into_values().collect(),
    }
}
