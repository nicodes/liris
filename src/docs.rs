use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Document, valid_layer_id};

mod docx;
pub use docx::DOCX_IMPORT_MAX_BYTES;

/// Maximum supported size of a plain text import, in bytes.
pub const TXT_IMPORT_MAX_BYTES: usize = 1024 * 1024;
const MAX_PARAGRAPHS: usize = 4096;
const MAX_PARAGRAPH_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Docs {
    paragraphs: Vec<Paragraph>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Paragraph {
    id: String,
    text: String,
    #[serde(default)]
    style: ParagraphStyle,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ParagraphStyle {
    #[default]
    Normal,
    #[serde(rename = "heading-1")]
    Heading1,
    #[serde(rename = "heading-2")]
    Heading2,
    #[serde(rename = "heading-3")]
    Heading3,
    Quote,
}

impl ParagraphStyle {
    fn markdown_prefix(self) -> &'static str {
        match self {
            Self::Normal => "",
            Self::Heading1 => "# ",
            Self::Heading2 => "## ",
            Self::Heading3 => "### ",
            Self::Quote => "> ",
        }
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if !valid_layer_id(id) {
        return Err(format!("invalid paragraph ID {id:?}"));
    }
    Ok(())
}

fn validate_text(text: &str) -> Result<(), String> {
    if text.len() > MAX_PARAGRAPH_BYTES {
        return Err(format!(
            "paragraph text exceeds {MAX_PARAGRAPH_BYTES} UTF-8 bytes"
        ));
    }
    if text
        .chars()
        .any(|character| character != '\t' && character.is_control())
    {
        return Err("paragraph text cannot contain line breaks or control characters".into());
    }
    Ok(())
}

fn paragraph_limit() -> String {
    format!("document exceeds the {MAX_PARAGRAPHS} paragraph limit")
}

impl Docs {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.paragraphs.len() > MAX_PARAGRAPHS {
            return Err(paragraph_limit());
        }
        if self
            .paragraphs
            .iter()
            .map(|paragraph| paragraph.text.len())
            .sum::<usize>()
            > TXT_IMPORT_MAX_BYTES
        {
            return Err(format!(
                "document text exceeds {TXT_IMPORT_MAX_BYTES} UTF-8 bytes"
            ));
        }
        let mut ids = HashSet::with_capacity(self.paragraphs.len());
        for paragraph in &self.paragraphs {
            validate_id(&paragraph.id)?;
            validate_text(&paragraph.text)?;
            if !ids.insert(&paragraph.id) {
                return Err(format!("duplicate paragraph ID {:?}", paragraph.id));
            }
        }
        Ok(())
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        validate_id(id)?;
        self.paragraphs
            .iter()
            .position(|paragraph| paragraph.id == id)
            .ok_or_else(|| format!("unknown paragraph {id:?}"))
    }
}

impl Document {
    /// Creates an empty writing project with an 816 × 1056 viewport.
    pub fn new_docs() -> Result<Self, String> {
        let mut document = Self::new(816, 1056)?;
        document.docs = Some(Docs::default());
        Ok(document)
    }

    /// Imports UTF-8 plain text as normal paragraphs, preserving blank and trailing lines.
    pub fn from_txt(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > TXT_IMPORT_MAX_BYTES {
            return Err(format!("TXT import exceeds {TXT_IMPORT_MAX_BYTES} bytes"));
        }
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        let normalized = std::str::from_utf8(bytes)
            .map_err(|_| "TXT import must be UTF-8")?
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut document = Self::new_docs()?;
        let docs = document.docs.as_mut().expect("new writing project");
        for (index, text) in normalized.split('\n').enumerate() {
            if index == MAX_PARAGRAPHS {
                return Err(paragraph_limit());
            }
            validate_text(text)?;
            docs.paragraphs.push(Paragraph {
                id: format!("p-{}", index + 1),
                text: text.to_owned(),
                style: ParagraphStyle::Normal,
            });
        }
        Ok(document)
    }

    /// Exports plain text with CRLF separators and preserves whitespace.
    pub fn export_txt(&self) -> Result<String, String> {
        let mut output = String::new();
        for (index, paragraph) in self.docs()?.paragraphs.iter().enumerate() {
            if index > 0 {
                output.push_str("\r\n");
            }
            output.push_str(&paragraph.text);
        }
        Ok(output)
    }

    /// Exports nonempty paragraphs as Markdown with a final newline.
    pub fn export_md(&self) -> Result<String, String> {
        let mut output = String::new();
        for paragraph in self
            .docs()?
            .paragraphs
            .iter()
            .filter(|paragraph| !paragraph.text.is_empty())
        {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str(paragraph.style.markdown_prefix());
            write_markdown_text(&mut output, &paragraph.text);
        }
        output.push('\n');
        Ok(output)
    }

    fn docs(&self) -> Result<&Docs, String> {
        self.docs
            .as_ref()
            .ok_or_else(|| "document has no Docs paragraphs".into())
    }

    fn docs_mut(&mut self) -> Result<&mut Docs, String> {
        self.docs
            .as_mut()
            .ok_or_else(|| "document has no Docs paragraphs".into())
    }

    pub(super) fn add_paragraph(
        &mut self,
        id: String,
        text: String,
        style: ParagraphStyle,
        after: Option<&str>,
    ) -> Result<(), String> {
        validate_id(&id)?;
        validate_text(&text)?;
        let docs = self.docs.get_or_insert_with(Docs::default);
        if docs.paragraphs.len() == MAX_PARAGRAPHS {
            return Err(paragraph_limit());
        }
        if docs.paragraphs.iter().any(|paragraph| paragraph.id == id) {
            return Err(format!("duplicate paragraph ID {id:?}"));
        }
        let position = match after {
            Some(previous) => docs.index(previous)? + 1,
            None => docs.paragraphs.len(),
        };
        docs.paragraphs
            .insert(position, Paragraph { id, text, style });
        Ok(())
    }

    pub(super) fn set_paragraph(
        &mut self,
        id: &str,
        text: Option<String>,
        style: Option<ParagraphStyle>,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.index(id)?;
        if text.is_none() && style.is_none() {
            return Err("set_paragraph requires text or style".into());
        }
        let paragraph = &mut docs.paragraphs[index];
        if let Some(text) = text {
            validate_text(&text)?;
            paragraph.text = text;
        }
        if let Some(style) = style {
            paragraph.style = style;
        }
        Ok(())
    }

    pub(super) fn remove_paragraph(&mut self, id: &str) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.index(id)?;
        docs.paragraphs.remove(index);
        Ok(())
    }

    pub(super) fn move_paragraph(&mut self, id: &str, index: usize) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let previous = docs.index(id)?;
        if index >= docs.paragraphs.len() {
            return Err(format!("paragraph index {index} is out of range"));
        }
        let paragraph = docs.paragraphs.remove(previous);
        docs.paragraphs.insert(index, paragraph);
        Ok(())
    }
}

fn write_markdown_text(output: &mut String, text: &str) {
    let expanded = text.replace('\t', "    ");
    let contents = expanded.trim_start_matches(' ');
    let leading_spaces = (expanded.len() - contents.len()).min(3);
    output.extend(std::iter::repeat_n(' ', leading_spaces));
    let block_escape = block_escape_at(contents);
    for (index, ch) in contents.char_indices() {
        if Some(index) == block_escape
            || matches!(
                ch,
                '\\' | '*' | '_' | '|' | '~' | '`' | '[' | ']' | '<' | '>' | '&'
            )
        {
            output.push('\\');
        }
        output.push(ch);
    }
}

// At most one extra escape is needed to keep a paragraph's opening literal.
fn block_escape_at(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let first = *bytes.first()?;
    let space_or_end = |index| bytes.get(index).is_none_or(|byte| *byte == b' ');
    if matches!(first, b'#' | b'=')
        || (matches!(first, b'+' | b'-') && space_or_end(1))
        || (first == b'-'
            && bytes.iter().filter(|&&byte| byte == b'-').count() >= 3
            && bytes.iter().all(|&byte| matches!(byte, b'-' | b' ')))
    {
        return Some(0);
    }
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits > 0 && matches!(bytes.get(digits), Some(b'.' | b')')) && space_or_end(digits + 1) {
        return Some(digits);
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn imports_newline_forms_empty_lines_unicode_and_bom() {
        let doc = Document::from_txt("\u{FEFF}A\r\nB\r\n\rCafé 🏔\n".as_bytes()).unwrap();
        assert_eq!(
            doc.inspect()["docs"]["paragraphs"],
            json!([
                {"id":"p-1","text":"A","style":"normal"},
                {"id":"p-2","text":"B","style":"normal"},
                {"id":"p-3","text":"","style":"normal"},
                {"id":"p-4","text":"Café 🏔","style":"normal"},
                {"id":"p-5","text":"","style":"normal"},
            ])
        );
        assert_eq!(doc.export_txt().unwrap(), "A\r\nB\r\n\r\nCafé 🏔\r\n");
        assert_eq!(doc.export_md().unwrap(), "A\n\nB\n\nCafé 🏔\n");
        let blank = Document::new_docs().unwrap();
        assert_eq!(blank.inspect()["docs"]["paragraphs"], json!([]));
        let empty = Document::from_txt(b"").unwrap();
        assert_eq!(
            empty.inspect()["docs"]["paragraphs"],
            json!([{"id":"p-1","text":"","style":"normal"}])
        );
        for doc in [blank, empty] {
            assert_eq!(doc.inspect()["width"], 816);
            assert_eq!(doc.inspect()["height"], 1056);
            assert_eq!(doc.export_txt().unwrap(), "");
            assert_eq!(doc.export_md().unwrap(), "\n");
        }
    }

    #[test]
    fn formats_styles_and_escapes_literal_markdown() {
        let mut doc = Document::from_txt(
            b"Morning\nRidge\nLake\nQuote\n\t#x\n\n+ literal\n22) list\n10.0\n---\n\t  \n[a]&<>_\\|~*"
        ).unwrap();
        doc.edit(&[
            json!({"op":"set_paragraph","id":"p-1","style":"heading-1"}),
            json!({"op":"set_paragraph","id":"p-2","style":"heading-2"}),
            json!({"op":"set_paragraph","id":"p-3","style":"heading-3"}),
            json!({"op":"set_paragraph","id":"p-4","style":"quote"}),
        ])
        .unwrap();
        assert_eq!(
            doc.export_md().unwrap(),
            concat!(
                "# Morning\n\n## Ridge\n\n### Lake\n\n> Quote\n\n   \\#x\n\n",
                "\\+ literal\n\n22\\) list\n\n10.0\n\n\\---\n\n   \n\n",
                "\\[a\\]\\&\\<\\>\\_\\\\\\|\\~\\*\n"
            )
        );
        assert!(
            doc.export_txt()
                .unwrap()
                .starts_with("Morning\r\nRidge\r\nLake\r\nQuote\r\n\t#x")
        );
    }

    #[test]
    fn editing_is_atomic_and_paragraph_ids_are_independent_of_artwork() {
        let mut doc = Document::new(64, 64).unwrap();
        assert!(doc.inspect().get("docs").is_none());
        assert!(doc.export_md().is_err());
        doc.edit(&[
            json!({"op":"create","id":"para","kind":"rectangle","x":0,"y":1,"width":2,"height":3}),
        ])
        .unwrap();
        let artwork = doc.svg().unwrap();
        doc.edit(&[
            json!({"op":"add_paragraph","id":"para","text":"first"}),
            json!({"op":"add_paragraph","id":"end","text":"last"}),
            json!({"op":"add_paragraph","id":"mid","text":"middle","after":"para"}),
            json!({"op":"move_paragraph","id":"mid","index":2}),
            json!({"op":"set_paragraph","id":"end","text":"changed","style":"quote"}),
            json!({"op":"remove_paragraph","id":"para"}),
        ])
        .unwrap();
        assert_eq!(doc.svg().unwrap(), artwork);
        assert_eq!(doc.export_md().unwrap(), "> changed\n\nmiddle\n");
        let expected = doc.inspect();
        let valid = json!({"op":"remove_paragraph","id":"end"});
        for invalid in [
            json!({"op":"set_paragraph","id":"mid"}),
            json!({"op":"set_paragraph","id":"mid","style":null}),
            json!({"op":"set_paragraph","id":"mid","text":null}),
            json!({"op":"set_paragraph","id":"mid","text":"line\nline"}),
            json!({"op":"set_paragraph","id":"mid","text":"a\u{001f}"}),
            json!({"op":"set_paragraph","id":"mid","style":"heading-4"}),
            json!({"op":"add_paragraph","id":"mid","text":"duplicate"}),
            json!({"op":"add_paragraph","id":"@selection","text":"invalid"}),
            json!({"op":"add_paragraph","id":"new","text":"invalid","after":"missing"}),
            json!({"op":"move_paragraph","id":"mid","index":1}),
        ] {
            assert!(doc.edit(&[valid.clone(), invalid]).is_err());
            assert_eq!(doc.inspect(), expected);
        }
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), expected);
    }

    #[test]
    fn validates_import_edits_and_saved_state_limits() {
        assert!(Document::from_txt(&[0xff]).is_err());
        assert!(Document::from_txt(b"a\x00").is_err());
        assert!(Document::from_txt(&vec![b'x'; MAX_PARAGRAPH_BYTES + 1]).is_err());
        assert!(Document::from_txt(&vec![b'\n'; MAX_PARAGRAPHS]).is_err());
        assert!(Document::from_txt(&vec![b'x'; TXT_IMPORT_MAX_BYTES + 1]).is_err());
        let mut doc = Document::from_txt(&vec![b'\n'; MAX_PARAGRAPHS - 1]).unwrap();
        assert!(
            doc.edit(&[json!({"op":"add_paragraph","id":"extra","text":""})])
                .is_err()
        );
        let mut doc = Document::new_docs().unwrap();
        let maximum_text = "x".repeat(MAX_PARAGRAPH_BYTES);
        let entries: Vec<_> = (0..TXT_IMPORT_MAX_BYTES / MAX_PARAGRAPH_BYTES)
            .map(|i| json!({"op":"add_paragraph","id":format!("entry-{i}"),"text":maximum_text}))
            .collect();
        doc.edit(&entries).unwrap();
        assert!(
            doc.edit(&[json!({"op":"add_paragraph","id":"too-much","text":"x"})])
                .is_err()
        );
        let mut invalid = serde_json::to_value(Document::from_txt(b"ok").unwrap()).unwrap();
        invalid["docs"]["paragraphs"][0]["style"] = json!(null);
        assert!(serde_json::from_value::<Document>(invalid).is_err());
        let mut invalid = serde_json::to_value(Document::from_txt(b"ok").unwrap()).unwrap();
        invalid["docs"]["paragraphs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"p-1","text":"duplicate"}));
        assert!(serde_json::from_value::<Document>(invalid).is_err());
    }
}
