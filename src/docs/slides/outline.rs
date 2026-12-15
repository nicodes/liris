use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, MAX_SLIDE_FIELD_BYTES, MAX_SLIDES, Slide, slide_limit};
use crate::present;

pub const OUTLINE_MAX_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    #[default]
    Auto,
    Markdown,
    Text,
}

impl Format {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "markdown" => Ok(Self::Markdown),
            "text" => Ok(Self::Text),
            _ => Err("outline format must be auto, markdown or text".into()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OutlineImport {
    text: String,
    #[serde(default)]
    format: Format,
    #[serde(default, deserialize_with = "present")]
    after: Option<String>,
}

struct Outline {
    slides: Vec<Slide>,
    format: Format,
    position: usize,
}

#[derive(Serialize)]
struct OutlineSlide<'a> {
    id: &'a str,
    title: &'a str,
    body: &'a str,
}

impl Document {
    /// Plans editable slides from a textual outline without changing the document.
    pub fn preview_outline(
        &self,
        text: &str,
        format: &str,
        after: Option<&str>,
    ) -> Result<Value, String> {
        let plan = Outline::plan(self, text, Format::parse(format)?, after)?;
        let slides: Vec<_> = plan
            .slides
            .iter()
            .map(|slide| OutlineSlide {
                id: &slide.id,
                title: &slide.title,
                body: &slide.body,
            })
            .collect();
        Ok(json!({"slides":slides,"format":plan.format,"added":slides.len()}))
    }

    pub(crate) fn import_outline(&mut self, import: OutlineImport) -> Result<(), String> {
        let plan = Outline::plan(self, &import.text, import.format, import.after.as_deref())?;
        self.deck_or_create()
            .slides
            .splice(plan.position..plan.position, plan.slides);
        Ok(())
    }
}

impl Outline {
    fn plan(
        doc: &Document,
        input: &str,
        requested: Format,
        after: Option<&str>,
    ) -> Result<Self, String> {
        if input.len() > OUTLINE_MAX_BYTES {
            return Err("outline import exceeds the 1 MiB UTF-8 input limit".into());
        }
        if input
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
        {
            return Err("outline contains an invalid control character".into());
        }
        let input = input.strip_prefix('\u{feff}').unwrap_or(input);
        let input = input.replace("\r\n", "\n").replace('\r', "\n");
        let markdown =
            !matches!(requested, Format::Text) && input.lines().any(|line| heading(line).is_some());
        let deck = doc.docs.as_ref().and_then(|docs| docs.deck.as_ref());
        let existing = deck.map_or(&[][..], |deck| deck.slides.as_slice());
        let position = match (after, deck) {
            (None, _) => existing.len(),
            (Some(id), Some(deck)) => deck.index(id)? + 1,
            (Some(id), None) => return Err(format!("unknown slide {id:?}")),
        };
        let used: HashSet<_> = existing.iter().map(|slide| slide.id.as_str()).collect();
        let mut ids = (1..)
            .map(|index| format!("slide-{index}"))
            .filter(|id| !used.contains(id.as_str()));
        let mut slides: Vec<Slide> = Vec::new();
        for line in input.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let header = if markdown {
                heading(line)
            } else if indented(line) {
                None
            } else {
                Some(list_text(line, false))
            };
            if let Some(title) = header {
                if !markdown && title.is_empty() {
                    continue;
                }
                if existing.len() + slides.len() >= MAX_SLIDES {
                    return Err(slide_limit());
                }
                let slide = Slide {
                    id: ids.next().expect("unbounded ID candidates"),
                    title: title.into(),
                    ..Slide::default()
                };
                slide.validate()?;
                slides.push(slide);
            } else if let Some(slide) = slides.last_mut() {
                let line = list_text(line, markdown);
                if line.is_empty() {
                    continue;
                }
                let separator = !slide.body.is_empty();
                if slide.body.len() + usize::from(separator) + line.len() > MAX_SLIDE_FIELD_BYTES {
                    return Err(format!(
                        "slide body exceeds {MAX_SLIDE_FIELD_BYTES} UTF-8 bytes"
                    ));
                }
                if separator {
                    slide.body.push('\n');
                }
                slide.body.push_str(line);
            }
        }
        if slides.is_empty() {
            return Err("outline import found no slides".into());
        }
        if let Some(deck) = deck {
            deck.check_text_size(0, slides.iter().map(Slide::size).sum())?;
        }
        Ok(Self {
            slides,
            format: if markdown {
                Format::Markdown
            } else {
                Format::Text
            },
            position,
        })
    }
}

fn indented(line: &str) -> bool {
    line.starts_with("  ") || line.trim_start_matches(' ').starts_with('\t')
}

fn heading(line: &str) -> Option<&str> {
    let unindented = line.trim_start_matches(' ');
    if line.len() - unindented.len() > 3 {
        return None;
    }
    let hashes = unindented.bytes().take_while(|&byte| byte == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &unindented[hashes..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let text = rest.trim_end();
    let without_hashes = text.trim_end_matches('#');
    if without_hashes.len() != text.len() && without_hashes.ends_with(char::is_whitespace) {
        return Some(without_hashes.trim());
    }
    Some(text.trim())
}

fn list_text(line: &str, markdown: bool) -> &str {
    let text = line.trim_start();
    let mut chars = text.chars();
    let marker = chars.next();
    if (matches!(marker, Some('-' | '*')) || (markdown && marker == Some('+')))
        && chars.as_str().starts_with(char::is_whitespace)
    {
        return chars.as_str().trim();
    }
    if markdown {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            let mut rest = text[digits..].chars();
            if matches!(rest.next(), Some('.' | ')'))
                && rest.as_str().starts_with(char::is_whitespace)
            {
                return rest.as_str().trim();
            }
        }
    }
    text.trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_preview_matches_commit_and_preserves_existing_document() {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"slide-1","title":"Existing"}),
            json!({"op":"add_slide","id":"slide-3","title":"Last"}),
            json!({"op":"add_paragraph","id":"p","text":"Existing text"}),
            json!({"op":"set_slide_theme","theme":"citrus"}),
        ])
        .unwrap();
        let body = "\u{feff}A preamble\r\n   # Introduction ###\r\n- Start\r\n  + Nested\r  2) Continue\n\n* End\n## Result#\n1. Answer\n- \n";
        let before = doc.inspect();
        let plan = doc.preview_outline(body, "auto", Some("slide-1")).unwrap();
        assert_eq!(
            plan,
            json!({"format":"markdown","added":2,"slides":[
                {"id":"slide-2","title":"Introduction","body":"Start\nNested\nContinue\nEnd"},
                {"id":"slide-4","title":"Result#","body":"Answer"},
            ]})
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"import_outline","text":body,"after":"slide-1"})])
            .unwrap();
        let slides = doc.slides(false);
        assert_eq!(slides["theme"], "citrus");
        assert_eq!(slides["slides"][1]["layout"], "content");
        assert_eq!(slides["slides"][1]["body"], plan["slides"][0]["body"]);
        assert_eq!(slides["slides"][3]["id"], "slide-3");
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"],
            before["docs"]["paragraphs"]
        );
    }

    #[test]
    fn text_outline_and_markdown_fallback_preserve_literal_unordered_content() {
        let doc = Document::new(24, 24).unwrap();
        let source = "  orphan\n- First\n\t* detail\r\n  + literal\n  8. number\n One leading space\n  another detail\n";
        assert_eq!(
            doc.preview_outline(source, "markdown", None).unwrap(),
            json!({
                "format":"text","added":2,"slides":[
                    {"id":"slide-1","title":"First","body":"detail\n+ literal\n8. number"},
                    {"id":"slide-2","title":"One leading space","body":"another detail"},
                ],
            })
        );
        assert_eq!(
            doc.preview_outline("# Literal\n  # body", "text", None)
                .unwrap()["slides"][0],
            json!({"id":"slide-1","title":"# Literal","body":"# body"})
        );
        assert_eq!(
            doc.preview_outline("##\nBody\n####### Literal", "auto", None)
                .unwrap()["slides"][0],
            json!({"id":"slide-1","title":"","body":"Body\n####### Literal"})
        );
    }

    #[test]
    fn outline_validates_bounds_input_and_atomicity() {
        let mut doc = Document::new_docs().unwrap();
        let before = doc.inspect();
        for edit in [
            json!({"op":"import_outline","text":"  orphan"}),
            json!({"op":"import_outline","text":"# title","after":"missing"}),
            json!({"op":"import_outline","text":"# title","format":null}),
            json!({"op":"import_outline","text":"# title","format":"rst"}),
            json!({"op":"import_outline","text":"# title","unexpected":true}),
            json!({"op":"import_outline","text":"# title\n\u{0000}"}),
            json!({"op":"import_outline","text":format!("# {}", "x".repeat(1025))}),
            json!({"op":"import_outline","text":format!("# title\n{}", "x".repeat(MAX_SLIDE_FIELD_BYTES + 1))}),
            json!({"op":"import_outline","text":"row\n".repeat(MAX_SLIDES + 1)}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_slide_theme","theme":"midnight"}), edit])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
        assert!(
            doc.preview_outline(&" ".repeat(OUTLINE_MAX_BYTES + 1), "auto", None)
                .is_err()
        );
    }
}
