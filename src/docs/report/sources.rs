use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use super::{check_text, require_paragraph, validate_id};
use crate::docs::review::Review;

const MAX_SOURCES: usize = 64;
const MAX_CITATIONS: usize = 128;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReportSources {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, Source>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub citations: BTreeMap<String, Citation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bibliography: Option<Bibliography>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub author: String,
    pub title: String,
    pub year: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub paragraph: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bibliography {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum SourceEdit {
    SetSource { id: String, source: Source },
    RemoveSource { id: String },
    SetCitation { id: String, citation: Citation },
    RemoveCitation { id: String },
    SetBibliography { bibliography: Bibliography },
    RemoveBibliography,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceRead {
    pub citations: BTreeMap<String, String>,
    pub bibliography: Vec<BibliographyEntry>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BibliographyEntry {
    pub source: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

fn entry_id(id: &str) -> Result<(), String> {
    if id.len() > 64 || validate_id(id).is_err() {
        return Err("source and citation IDs need 1 to 64 letters, digits, underscores, dashes or dots, starting with a letter or underscore".into());
    }
    Ok(())
}

fn text(value: &str, max: usize) -> Result<(), String> {
    check_text(value, max)?;
    if value.trim().is_empty() || value.trim() != value || value.contains(['\u{2028}', '\u{2029}'])
    {
        return Err(
            "source fields need nonempty single-line text without surrounding whitespace".into(),
        );
    }
    Ok(())
}

impl ReportSources {
    pub(super) fn is_empty(&self) -> bool {
        self.sources.is_empty() && self.citations.is_empty() && self.bibliography.is_none()
    }

    pub(super) fn validate(&self, paragraphs: &HashSet<&String>) -> Result<(), String> {
        if self.sources.len() > MAX_SOURCES || self.citations.len() > MAX_CITATIONS {
            return Err(format!(
                "reports allow at most {MAX_SOURCES} sources and {MAX_CITATIONS} citations"
            ));
        }
        for (id, source) in &self.sources {
            entry_id(id)?;
            text(&source.author, 128)?;
            text(&source.title, 256)?;
            if let Some(short_title) = &source.short_title {
                text(short_title, 96)?;
            }
            if !(1..=9999).contains(&source.year) {
                return Err(format!(
                    "report source {id:?} requires a year from 1 to 9999"
                ));
            }
            if let Some(url) = &source.url {
                if !url.starts_with("https://") {
                    return Err("report source URLs require HTTPS".into());
                }
                crate::docs::slides::links::validate_url(url).map_err(
                    |_| "report source URLs require absolute HTTPS addresses without credentials",
                )?;
            }
        }
        for (id, citation) in &self.citations {
            entry_id(id)?;
            require_paragraph(paragraphs, &citation.paragraph)?;
            if !self.sources.contains_key(&citation.source) {
                return Err(format!(
                    "citation {id:?} uses missing source {:?}. Update or remove the citation first.",
                    citation.source
                ));
            }
            if let Some(locator) = &citation.locator {
                text(locator, 64)?;
            }
        }
        if let Some(bibliography) = &self.bibliography {
            text(&bibliography.title, 128)?;
            if let Some(after) = &bibliography.after {
                require_paragraph(paragraphs, after)?;
            }
        }
        Ok(())
    }

    pub(super) fn edit(&mut self, edits: Vec<SourceEdit>, review: &Review) -> Result<(), String> {
        if edits.is_empty() || edits.len() > MAX_CITATIONS {
            return Err(format!("supply 1 to {MAX_CITATIONS} source edits"));
        }
        for edit in edits {
            match edit {
                SourceEdit::SetSource { id, source } => {
                    self.sources.insert(id, source);
                }
                SourceEdit::RemoveSource { id } => super::remove(&mut self.sources, &id)?,
                SourceEdit::SetCitation { id, citation } => {
                    review.require_editable(&citation.paragraph)?;
                    if let Some(previous) = self.citations.get(&id) {
                        review.require_editable(&previous.paragraph)?;
                    }
                    self.citations.insert(id, citation);
                }
                SourceEdit::RemoveCitation { id } => {
                    if let Some(previous) = self.citations.get(&id) {
                        review.require_editable(&previous.paragraph)?;
                    }
                    super::remove(&mut self.citations, &id)?;
                }
                SourceEdit::SetBibliography { bibliography } => {
                    self.bibliography = Some(bibliography);
                }
                SourceEdit::RemoveBibliography => {
                    self.bibliography
                        .take()
                        .ok_or("report has no bibliography")?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn citation_text(&self, citation: &Citation) -> String {
        let source = &self.sources[&citation.source];
        let short = source
            .short_title
            .as_deref()
            .map_or(String::new(), |s| format!(", {s}"));
        let locator = citation
            .locator
            .as_deref()
            .map_or(String::new(), |s| format!(", {s}"));
        format!("({}{short}, {}{locator})", source.author, source.year)
    }

    pub(super) fn entries(&self) -> Vec<(&String, &Source)> {
        let cited: BTreeSet<_> = self.citations.values().map(|entry| &entry.source).collect();
        let mut entries: Vec<_> = cited
            .into_iter()
            .map(|id| (id, &self.sources[id]))
            .collect();
        entries.sort_by_cached_key(|(id, source)| {
            (
                source.author.to_lowercase(),
                source.year,
                source.title.to_lowercase(),
                (*id).clone(),
            )
        });
        entries
    }

    pub(super) fn entry_text(source: &Source) -> String {
        format!("{}. ({}). {}", source.author, source.year, source.title)
    }

    pub(super) fn read(&self) -> Option<SourceRead> {
        if self.is_empty() {
            return None;
        }
        Some(SourceRead {
            citations: self
                .citations
                .iter()
                .map(|(id, citation)| (id.clone(), self.citation_text(citation)))
                .collect(),
            bibliography: self.bibliography.as_ref().map_or_else(Vec::new, |_| {
                self.entries()
                    .into_iter()
                    .map(|(id, source)| BibliographyEntry {
                        source: id.clone(),
                        text: Self::entry_text(source),
                        url: source.url.clone(),
                    })
                    .collect()
            }),
        })
    }
}
