use std::{borrow::Cow, collections::HashMap, ops::Range};

use serde_json::{Value, json};

use super::{Address, CalculatedCells, Cell, Docs, Document, GRID_MAX_COLUMNS, Scalar};
use crate::docs::{
    MAX_DOCS_RUNS, MAX_PARAGRAPH_BYTES, MAX_PARAGRAPHS, Marks, Paragraph, Run, SOFT_LINE_BREAK,
    TXT_IMPORT_MAX_BYTES, check_limit, paragraph_limit, runs_limit, validate_text,
};

mod recipients;
pub use recipients::MergeRecipientQuery;

const MAX_MERGE_PARTS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeFormat {
    Docx,
    Txt,
    Md,
}

impl MergeFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "docx" => Ok(Self::Docx),
            "txt" => Ok(Self::Txt),
            "md" => Ok(Self::Md),
            _ => Err("merge format must be docx, txt, or md".into()),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Txt => "txt",
            Self::Md => "md",
        }
    }
}

struct Field {
    label: String,
    col: u32,
}

struct Records<'a> {
    fields: Vec<Field>,
    rows: Vec<u32>,
    cells: &'a CalculatedCells,
}

impl<'a> Records<'a> {
    fn read(docs: &'a Docs, sheet: &str) -> Result<Self, String> {
        let index = docs.sheet_index(sheet)?;
        let cells = &docs.calculated_grid()?[index];
        let mut populated = cells
            .iter()
            .filter(|(_, cell)| is_populated(cell))
            .peekable();
        let header = populated
            .peek()
            .ok_or("merge sheet has no header row")?
            .0
            .row();
        let mut fields = Vec::new();
        let mut columns = [false; GRID_MAX_COLUMNS as usize];
        while let Some((&address, cell)) = populated.next_if(|(address, _)| address.row() == header)
        {
            let label = cell_text(cell, address)?;
            if label
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '{' | '}' | SOFT_LINE_BREAK | '\u{2029}'))
            {
                return Err(format!(
                    "invalid merge header at {address}: fields cannot contain braces or control characters"
                ));
            }
            columns[address.col() as usize] = true;
            fields.push(Field {
                label: label.trim().to_owned(),
                col: address.col(),
            });
        }

        let mut rows = Vec::new();
        for (&address, _) in populated {
            if columns[address.col() as usize] && rows.last() != Some(&address.row()) {
                rows.push(address.row());
            }
        }
        Ok(Self {
            fields,
            rows,
            cells,
        })
    }

    fn value(&self, row: u32, field: &Field) -> Result<Cow<'_, str>, String> {
        let address = Address::new(row, field.col);
        let Some(cell) = self.cells.get(&address) else {
            return Ok(Cow::Borrowed(""));
        };
        let text = cell_text(cell, address)
            .map_err(|error| format!("merge field {:?}: {error}", field.label))?;
        if text.contains(['\r', '\n']) {
            return Ok(Cow::Owned(
                text.replace("\r\n", "\n").replace(['\r', '\n'], "\u{2028}"),
            ));
        }
        Ok(text)
    }
}

fn is_populated(cell: &Cell) -> bool {
    cell.error.is_some()
        || match &cell.value {
            Scalar::Empty => false,
            Scalar::Text(value) => !value.trim().is_empty(),
            _ => true,
        }
}

fn cell_text(cell: &Cell, address: Address) -> Result<Cow<'_, str>, String> {
    if let Some(error) = cell.error {
        let code = serde_json::to_value(error).expect("grid error has a string representation");
        return Err(format!(
            "cell {address} contains {}",
            code.as_str().unwrap_or_default()
        ));
    }
    Ok(match &cell.value {
        Scalar::Number(value) => Cow::Owned(value.to_string()),
        Scalar::Text(value) => Cow::Borrowed(value),
        Scalar::Bool(true) => Cow::Borrowed("TRUE"),
        Scalar::Bool(false) => Cow::Borrowed("FALSE"),
        Scalar::Empty => Cow::Borrowed(""),
    })
}

struct Placeholder<'a> {
    bytes: Range<usize>,
    scalars: Range<usize>,
    field: &'a Field,
}

struct Template<'a> {
    paragraph: &'a Paragraph,
    placeholders: Vec<Placeholder<'a>>,
    scalar_count: usize,
}

impl<'a> Template<'a> {
    fn read(paragraph: &'a Paragraph, fields: &HashMap<String, &'a Field>) -> Result<Self, String> {
        let mut cursor = 0;
        let mut scalar = 0;
        let mut placeholders = Vec::new();
        let text = &paragraph.text;
        let error = |message: &str| format!("merge paragraph {:?}: {message}", paragraph.id);
        while let Some(next) = next_braces(&text[cursor..]) {
            let start = cursor + next;
            if text[start..].starts_with("}}") {
                return Err(error("unmatched closing braces in merge template"));
            }
            let contents = start + 2;
            let close = text[contents..]
                .find("}}")
                .ok_or_else(|| error("unclosed merge field"))?
                + contents;
            let label = text[contents..close].trim();
            if label.is_empty() || label.contains(['{', '}']) {
                return Err(error("invalid merge field token"));
            }
            let field = *fields
                .get(&label.to_lowercase())
                .ok_or_else(|| error(&format!("unknown field {label:?}")))?;
            let end = close + 2;
            let scalar_start = scalar + text[cursor..start].chars().count();
            let scalar_end = scalar_start + text[start..end].chars().count();
            placeholders.push(Placeholder {
                bytes: start..end,
                scalars: scalar_start..scalar_end,
                field,
            });
            cursor = end;
            scalar = scalar_end;
        }
        Ok(Self {
            paragraph,
            placeholders,
            scalar_count: scalar + text[cursor..].chars().count(),
        })
    }

    fn render(&self, records: &Records<'_>, row: u32) -> Result<Paragraph, String> {
        let paragraph = self.paragraph;
        let mut text = String::with_capacity(paragraph.text.len());
        let mut runs = Vec::new();
        let mut bytes = 0;
        let mut scalar = 0;
        let mut out = 0;
        for token in &self.placeholders {
            text.push_str(&paragraph.text[bytes..token.bytes.start]);
            append_marks(paragraph, &mut runs, scalar..token.scalars.start, out);
            out += token.scalars.start - scalar;

            let value = records.value(row, token.field)?;
            validate_text(&value).map_err(|error| {
                format!(
                    "merge row {} field {:?}: {error}",
                    row + 1,
                    token.field.label
                )
            })?;
            if text.len() + value.len() > MAX_PARAGRAPH_BYTES {
                return Err(format!(
                    "merge row {} exceeds the paragraph text limit",
                    row + 1
                ));
            }
            let end = out + value.chars().count();
            let marks = marks_at(paragraph, token.scalars.start);
            Run::append(&mut runs, out, end, marks);
            text.push_str(&value);
            bytes = token.bytes.end;
            scalar = token.scalars.end;
            out = end;
        }
        text.push_str(&paragraph.text[bytes..]);
        append_marks(paragraph, &mut runs, scalar..self.scalar_count, out);
        validate_text(&text)?;
        check_limit(&runs)?;
        Ok(Paragraph {
            text,
            runs,
            id: paragraph.id.clone(),
            style: paragraph.style,
            page_break_after: paragraph.page_break_after,
        })
    }
}

fn next_braces(text: &str) -> Option<usize> {
    match (text.find("{{"), text.find("}}")) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    }
}

fn append_marks(paragraph: &Paragraph, out: &mut Vec<Run>, range: Range<usize>, offset: usize) {
    let index = paragraph.runs.partition_point(|run| run.end <= range.start);
    for run in paragraph.runs[index..]
        .iter()
        .take_while(|run| run.start < range.end)
    {
        let start = run.start.max(range.start) - range.start + offset;
        let end = run.end.min(range.end) - range.start + offset;
        Run::append(out, start, end, run.marks());
    }
}

fn marks_at(paragraph: &Paragraph, index: usize) -> Marks {
    let candidate = paragraph.runs.partition_point(|run| run.end <= index);
    paragraph
        .runs
        .get(candidate)
        .filter(|run| run.start <= index)
        .map(|run| run.marks())
        .unwrap_or_default()
}

fn templates<'a>(docs: &'a Docs, records: &'a Records<'_>) -> Result<Vec<Template<'a>>, String> {
    let mut fields = HashMap::new();
    for field in &records.fields {
        if fields.insert(field.label.to_lowercase(), field).is_some() {
            return Err(format!("duplicate merge field {:?}", field.label));
        }
    }
    docs.paragraphs
        .iter()
        .map(|paragraph| Template::read(paragraph, &fields))
        .collect()
}

fn merge_rows<'a>(records: &'a Records<'_>, from: usize, to: usize) -> Result<&'a [u32], String> {
    if from == 0 || from > to || to > records.rows.len() {
        return Err(format!(
            "merge record range {from}..={to} is outside {} records",
            records.rows.len()
        ));
    }
    Ok(&records.rows[from - 1..to])
}

impl Document {
    /// Substitutes one one-based record into the saved document without modifying it.
    pub fn preview_merge(&self, sheet: &str, record: usize) -> Result<Value, String> {
        let docs = self.docs()?;
        let records = Records::read(docs, sheet)?;
        let row = merge_rows(&records, record, record)?[0];
        let templates = templates(docs, &records)?;
        let has_fields = templates
            .iter()
            .any(|template| !template.placeholders.is_empty());
        let paragraphs = render(&records, &templates, &[row], false)?;
        Ok(
            json!({"sheet": sheet, "fields": records.fields.iter().map(|field| &field.label).collect::<Vec<_>>(),
            "records": records.rows.len(), "record": record, "row": row + 1, "has_fields": has_fields, "paragraphs": paragraphs}),
        )
    }

    /// Exports merged letters for an inclusive one-based record range.
    pub fn export_merge(
        &self,
        sheet: &str,
        from: Option<usize>,
        to: Option<usize>,
        format: MergeFormat,
    ) -> Result<Vec<u8>, String> {
        let docs = self.docs()?;
        docs.require_legacy_doc()?;
        let records = Records::read(docs, sheet)?;
        let rows = merge_rows(
            &records,
            from.unwrap_or(1),
            to.unwrap_or(records.rows.len()),
        )?;
        let templates = templates(docs, &records)?;
        if !templates
            .iter()
            .any(|template| !template.placeholders.is_empty())
        {
            return Err("merge export requires at least one template field".into());
        }
        encode(render(&records, &templates, rows, true)?, format)
    }
}

fn encode(paragraphs: Vec<Paragraph>, format: MergeFormat) -> Result<Vec<u8>, String> {
    let mut output = Document::new_docs()?;
    output.docs.as_mut().expect("new Docs project").paragraphs = paragraphs;
    match format {
        MergeFormat::Docx => output.export_docx(),
        MergeFormat::Txt => Ok(output.export_txt()?.into_bytes()),
        MergeFormat::Md => Ok(output.export_md()?.into_bytes()),
    }
}

fn render(
    records: &Records<'_>,
    templates: &[Template<'_>],
    rows: &[u32],
    export: bool,
) -> Result<Vec<Paragraph>, String> {
    let count = templates.len().saturating_mul(rows.len());
    if count > MAX_PARAGRAPHS {
        return Err(paragraph_limit());
    }
    let parts: usize = templates
        .iter()
        .map(|template| template.placeholders.len() + 1)
        .sum();
    if parts.saturating_mul(rows.len()) > MAX_MERGE_PARTS {
        return Err("merge exceeds the template work limit".into());
    }
    let mut output = Vec::with_capacity(count);
    let mut bytes = 0;
    let mut runs = 0;
    for (row_index, &row) in rows.iter().enumerate() {
        for (index, template) in templates.iter().enumerate() {
            let mut paragraph = template.render(records, row)?;
            bytes += paragraph.text.len();
            runs += paragraph.runs.len();
            if bytes > TXT_IMPORT_MAX_BYTES {
                return Err("merged text exceeds the document UTF-8 byte limit".into());
            }
            if runs > MAX_DOCS_RUNS {
                return Err(runs_limit());
            }
            if export {
                paragraph.id = format!("p-{}", output.len() + 1);
                if index + 1 == templates.len() && row_index + 1 < rows.len() {
                    paragraph.page_break_after = true;
                }
            }
            output.push(paragraph);
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_paragraph","id":"heading","text":"🪻 {{ nAmE }}!","style":"heading-2",
                "runs":[{"start":2,"end":3,"bold":false},{"start":3,"end":7,"strike":true},{"start":12,"end":13,"italic":true}]}),
            json!({"op":"add_paragraph","id":"body","text":"{{Title}} | {{Total}} | {{Flag}}"}),
            json!({"op":"add_sheet","id":"recipients"}),
            json!({"op":"set_range","sheet":"recipients","start":"B3","values":[
                [" Name ","Title","Total","Flag","unused"],["João",null,"=6*2",true,"=1/0"],[null,null,null,null,null],
                ["}}{{literal}}","two\r\nlines\n","=20/4",false,null],["東京",null,9,false,null]
            ]}),
            json!({"op":"set_cell","sheet":"recipients","cell":"C4","input":"'{{Missing}}"}),
        ]).unwrap();
        doc
    }

    #[test]
    fn previews_calculated_sparse_records_preserves_marks_and_does_not_mutate() {
        let doc = original();
        let saved = serde_json::to_vec(&doc).unwrap();
        let view = doc.preview_merge("recipients", 1).unwrap();
        assert_eq!(
            view["fields"],
            json!(["Name", "Title", "Total", "Flag", "unused"])
        );
        assert_eq!(view["records"], 3);
        assert_eq!(view["has_fields"], true);
        assert_eq!(view["row"], 4);
        assert_eq!(view["record"], 1);
        assert_eq!(
            view["paragraphs"][0],
            json!({
                "id":"heading","text":"🪻 João!","style":"heading-2",
                "runs":[{"start":2,"end":6,"bold":false},{"start":6,"end":7,"italic":true}]
            })
        );
        assert_eq!(view["paragraphs"][1]["text"], "{{Missing}} | 12 | TRUE");
        let second = doc.preview_merge("recipients", 2).unwrap();
        assert_eq!(second["row"], 6);
        assert_eq!(second["paragraphs"][0]["text"], "🪻 }}{{literal}}!");
        assert_eq!(
            second["paragraphs"][1]["text"],
            "two\u{2028}lines\u{2028} | 5 | FALSE"
        );
        let third = doc.preview_merge("recipients", 3).unwrap();
        assert_eq!(third["paragraphs"][1]["text"], " | 9 | FALSE");
        assert_eq!(serde_json::to_vec(&doc).unwrap(), saved);
    }

    #[test]
    fn exports_ranges_and_reopens_page_and_soft_line_breaks() {
        let doc = original();
        let bytes = doc
            .export_merge("recipients", Some(1), Some(2), MergeFormat::Docx)
            .unwrap();
        let loaded = Document::from_docx(&bytes).unwrap();
        let view = loaded.inspect();
        let paragraphs = view["docs"]["paragraphs"].as_array().unwrap();
        assert_eq!(paragraphs.len(), 4);
        assert_eq!(paragraphs[1]["page_break_after"], true);
        assert!(paragraphs[3].get("page_break_after").is_none());
        assert_eq!(
            paragraphs[3]["text"],
            "two\u{2028}lines\u{2028} | 5 | FALSE"
        );
        assert_eq!(loaded.export_docx().unwrap(), bytes);
        let txt = doc
            .export_merge("recipients", Some(1), Some(2), MergeFormat::Txt)
            .unwrap();
        assert_eq!(txt, loaded.export_txt().unwrap().as_bytes());
        assert_eq!(txt, "🪻 João!\r\n{{Missing}} | 12 | TRUE\r\n\r\n🪻 }}{{literal}}!\r\ntwo\r\nlines\r\n | 5 | FALSE".as_bytes());
        let md = doc
            .export_merge("recipients", Some(2), Some(2), MergeFormat::Md)
            .unwrap();
        assert_eq!(
            String::from_utf8(md).unwrap(),
            "## 🪻 }}{{literal}}!\n\ntwo  \nlines  \n \\| 5 \\| FALSE\n"
        );
        for (from, to) in [(Some(0), None), (Some(3), Some(2)), (None, Some(4))] {
            assert!(
                doc.export_merge("recipients", from, to, MergeFormat::Txt)
                    .is_err()
            );
        }
    }

    #[test]
    fn merge_reports_malformed_tokens_duplicate_and_error_fields() {
        let mut doc = original();
        for (text, error) in [
            ("{{", "unclosed"),
            ("}}", "unmatched"),
            ("{{ }}", "invalid"),
            ("{{Name{{}}", "invalid"),
            ("{{absent}}", "unknown"),
            ("{{unused}}", "F4"),
        ] {
            doc.edit(&[json!({"op":"set_paragraph","id":"body","text":text})])
                .unwrap();
            assert!(
                doc.preview_merge("recipients", 1)
                    .unwrap_err()
                    .contains(error)
            );
        }
        doc.edit(&[
            json!({"op":"set_paragraph","id":"heading","text":"Letter"}),
            json!({"op":"set_paragraph","id":"body","text":"No fields"}),
        ])
        .unwrap();
        assert_eq!(
            doc.preview_merge("recipients", 1).unwrap()["has_fields"],
            false
        );
        assert!(
            doc.export_merge("recipients", None, None, MergeFormat::Txt)
                .unwrap_err()
                .contains("requires")
        );
        doc.edit(&[json!({"op":"set_cell","sheet":"recipients","cell":"C3","input":"nAmE"})])
            .unwrap();
        assert!(
            doc.preview_merge("recipients", 1)
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[test]
    fn skips_unheaded_rows_and_rejects_unusable_headers() {
        let mut doc = original();
        doc.edit(&[json!({"op":"set_cell","sheet":"recipients","cell":"G5","input":"unheaded"})])
            .unwrap();
        assert_eq!(doc.preview_merge("recipients", 2).unwrap()["row"], 6);
        for label in ["bad{header", "line\nbreak"] {
            doc.edit(&[json!({"op":"set_cell","sheet":"recipients","cell":"F3","input":label})])
                .unwrap();
            assert!(
                doc.preview_merge("recipients", 2)
                    .unwrap_err()
                    .contains("invalid merge header at F3")
            );
        }
    }

    #[test]
    fn bounds_merge_paragraph_count_and_expanded_text() {
        let mut doc = Document::from_txt("{{Name}}".repeat(17).as_bytes()).unwrap();
        doc.edit(&[
            json!({"op":"add_sheet","id":"people"}),
            json!({"op":"set_range","sheet":"people","start":"A1","values":[["Name"],["x".repeat(4000)]]}),
        ]).unwrap();
        assert!(
            doc.preview_merge("people", 1)
                .unwrap_err()
                .contains("paragraph text limit")
        );

        let mut doc = Document::from_txt("{{Name}}\n".repeat(512).as_bytes()).unwrap();
        let values = std::iter::once(vec!["Name"])
            .chain(std::iter::repeat_n(vec!["A"], 8))
            .collect::<Vec<_>>();
        doc.edit(&[
            json!({"op":"add_sheet","id":"people"}),
            json!({"op":"set_range","sheet":"people","start":"A1","values":values}),
        ])
        .unwrap();
        assert!(
            doc.export_merge("people", None, None, MergeFormat::Docx)
                .unwrap_err()
                .contains("paragraph limit")
        );
    }
}
