//! Ordered, revision-addressable reading text from saved body paragraphs.
use serde::Serialize;

use super::sources::ReportSources;
use crate::Document;

const MAX_CHARS_PER_UNIT: usize = 240;
const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_UNITS: usize = 2048;

#[derive(Serialize)]
pub struct ReadingScript {
    pub rate: f64,
    pub includes_citations: bool,
    pub paragraphs: Vec<String>,
    pub units: Vec<ReadingUnit>,
}

#[derive(Serialize)]
pub struct ReadingUnit {
    pub paragraph: String,
    pub part: usize,
    pub kind: &'static str,
    pub text: String,
}

struct ScriptBuilder {
    script: ReadingScript,
    bytes: usize,
}

impl ScriptBuilder {
    fn push(
        &mut self,
        paragraph: &str,
        part: &mut usize,
        kind: &'static str,
        source: &str,
    ) -> Result<(), String> {
        let clean: String = source
            .split(|ch: char| ch.is_whitespace() || ch.is_control())
            .filter(|term| !term.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let mut rest = clean.as_str();
        while !rest.is_empty() {
            let boundary = rest
                .char_indices()
                .nth(MAX_CHARS_PER_UNIT)
                .map_or(rest.len(), |(index, _)| {
                    rest[..index].rfind(' ').unwrap_or(index)
                });
            let text = &rest[..boundary];
            self.bytes += text.len();
            if self.bytes > MAX_TEXT_BYTES || self.script.units.len() >= MAX_UNITS {
                return Err(format!(
                    "Reading selection exceeds {MAX_TEXT_BYTES} bytes or {MAX_UNITS} segments. Select a smaller paragraph range."
                ));
            }
            *part += 1;
            self.script.units.push(ReadingUnit {
                paragraph: paragraph.into(),
                part: *part,
                kind,
                text: text.into(),
            });
            rest = rest[boundary..].trim_start();
        }
        Ok(())
    }
}

impl Document {
    /// Read saved body paragraphs on the native document clock, in authored order.
    pub fn reading_script(
        &self,
        from: Option<&str>,
        through: Option<&str>,
        rate: f64,
        include_citations: bool,
    ) -> Result<ReadingScript, String> {
        if !(0.5..=3.0).contains(&rate) {
            return Err("Reading speed must be a finite number from 0.5 to 3".into());
        }
        let docs = self.docs()?;
        let paragraphs = &docs.paragraphs;
        let resolve = |id: &str| {
            paragraphs
                .iter()
                .position(|item| item.id == id)
                .ok_or_else(|| "Reading range uses an unknown paragraph ID".to_owned())
        };
        let start = from.map(resolve).transpose()?.unwrap_or(0);
        let end = through
            .map(resolve)
            .transpose()?
            .map_or(paragraphs.len(), |index| index + 1);
        if start > end || (start == end && from.is_some()) {
            return Err("Reading range starts after its ending paragraph".into());
        }
        let sources = docs
            .report
            .as_ref()
            .map(|report| &report.source_registry)
            .filter(|_| include_citations);
        let mut builder = ScriptBuilder {
            script: ReadingScript {
                rate,
                includes_citations: include_citations,
                paragraphs: Vec::new(),
                units: Vec::new(),
            },
            bytes: 0,
        };
        for (index, paragraph) in paragraphs[start..end].iter().enumerate() {
            let id = paragraph.id.as_str();
            let mut part = 0;
            builder.script.paragraphs.push(paragraph.id.clone());
            builder.push(id, &mut part, "body", &paragraph.text)?;
            if let Some(sources) = sources {
                for citation in sources
                    .citations
                    .values()
                    .filter(|item| item.paragraph == id)
                {
                    builder.push(id, &mut part, "citation", &sources.citation_text(citation))?;
                }
                if let Some(bibliography) = sources.bibliography.as_ref().filter(|settings| {
                    settings
                        .after
                        .as_deref()
                        .map_or(start + index + 1 == paragraphs.len(), |anchor| anchor == id)
                }) {
                    builder.push(id, &mut part, "bibliography", &bibliography.title)?;
                    for (_, source) in sources.entries() {
                        builder.push(
                            id,
                            &mut part,
                            "bibliography",
                            &ReportSources::entry_text(source),
                        )?;
                    }
                }
            }
        }
        Ok(builder.script)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_range_is_inclusive_clean_and_unicode_safe() {
        let long = "雪".repeat(MAX_CHARS_PER_UNIT + 1);
        let doc = Document::from_txt(format!("Lead (literal).\n{long}\nLast.").as_bytes()).unwrap();
        let script = doc
            .reading_script(Some("p-1"), Some("p-2"), 1.5, false)
            .unwrap();
        assert_eq!(script.paragraphs, ["p-1", "p-2"]);
        assert_eq!(script.units[0].text, "Lead (literal).");
        assert_eq!(script.units[1].text.chars().count(), MAX_CHARS_PER_UNIT);
        assert_eq!(script.units[2].text, "雪");
        assert_eq!(script.units[2].part, 2);
        assert!(
            doc.reading_script(Some("p-3"), Some("p-1"), 1.0, false)
                .is_err()
        );
        assert!(doc.reading_script(None, None, f64::NAN, false).is_err());
        assert!(
            doc.reading_script(Some("missing"), None, 1.0, false)
                .is_err()
        );
    }
}
