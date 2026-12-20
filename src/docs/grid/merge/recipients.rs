//! Select recipients from a calculated worksheet without editing it.
use std::{cmp::Ordering, collections::BTreeMap, io};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Document, Field, MergeFormat, Paragraph, Records, render, templates};
use crate::present;

const MAX_ROWS: usize = 8192;
const MAX_RULES: usize = 12;
const MAX_SORT: usize = 3;
const MAX_KEY_BYTES: usize = 16 * 1024 * 1024;
const MAX_VALUE: usize = 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MergeRecipientQuery {
    pub sheet: String,
    #[serde(default)]
    rules: Vec<Rule>,
    #[serde(default)]
    sort: Vec<Sort>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    field: String,
    op: Op,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    value: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    join: Option<Join>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Op {
    Equal,
    NotEqual,
    Less,
    Greater,
    LessOrEqual,
    GreaterOrEqual,
    Blank,
    NotBlank,
    Contains,
    NotContains,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Join {
    And,
    Or,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Sort {
    field: String,
    #[serde(default)]
    descending: bool,
}

#[derive(Clone)]
struct Key {
    text: String,
    number: Option<f64>,
}

impl Key {
    fn new(text: &str) -> Self {
        let value = text.trim();
        Self {
            number: value.parse::<f64>().ok().filter(|value| value.is_finite()),
            text: value.to_lowercase(),
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        match (
            self.text.is_empty(),
            other.text.is_empty(),
            self.number,
            other.number,
        ) {
            (true, true, _, _) => Ordering::Equal,
            (true, false, _, _) => Ordering::Greater,
            (false, true, _, _) => Ordering::Less,
            (false, false, Some(l), Some(r)) => l.partial_cmp(&r).expect("finite numeric key"),
            (false, false, Some(_), None) => Ordering::Less,
            (false, false, None, Some(_)) => Ordering::Greater,
            (false, false, None, None) => self.text.cmp(&other.text),
        }
    }

    fn matches(&self, op: Op, rhs: &Self) -> bool {
        let blank = self.text.is_empty();
        match op {
            Op::Blank => blank,
            Op::NotBlank => !blank,
            Op::Equal => self.compare(rhs).is_eq(),
            Op::NotEqual => !self.compare(rhs).is_eq(),
            Op::Contains => self.text.contains(&rhs.text),
            Op::NotContains => !self.text.contains(&rhs.text),
            _ if blank || rhs.text.is_empty() || self.number.is_some() != rhs.number.is_some() => {
                false
            }
            Op::Less => self.compare(rhs).is_lt(),
            Op::Greater => self.compare(rhs).is_gt(),
            Op::LessOrEqual => !self.compare(rhs).is_gt(),
            Op::GreaterOrEqual => !self.compare(rhs).is_lt(),
        }
    }
}

fn fields<'a>(records: &'a Records<'_>) -> Result<BTreeMap<String, &'a Field>, String> {
    let mut fields = BTreeMap::new();
    for field in &records.fields {
        if fields.insert(field.label.to_lowercase(), field).is_some() {
            return Err(format!("Duplicate merge field {:?}", field.label));
        }
    }
    Ok(fields)
}

fn row_keys(
    records: &Records<'_>,
    row: u32,
    columns: &[&Field],
    bytes: &mut usize,
) -> Result<Vec<Key>, String> {
    columns
        .iter()
        .map(|field| {
            let value = records.value(row, field)?;
            let key = Key::new(&value);
            *bytes += key.text.len();
            if *bytes > MAX_KEY_BYTES {
                return Err("Recipient criteria exceed the calculated key work budget".into());
            }
            Ok(key)
        })
        .collect()
}

fn choose(records: &Records<'_>, query: &MergeRecipientQuery) -> Result<Vec<u32>, String> {
    if records.rows.len() > MAX_ROWS || query.rules.len() > MAX_RULES || query.sort.len() > MAX_SORT
    {
        return Err(
            "Recipient review supports at most 8192 input rows, 12 rules and 3 sort keys".into(),
        );
    }
    let fields = fields(records)?;
    let lookup = |label: &str| {
        fields
            .get(&label.trim().to_lowercase())
            .copied()
            .ok_or_else(|| format!("Unknown recipient field {label:?}"))
    };
    let mut columns = Vec::new();
    let mut column = |name: &str| {
        let field = lookup(name)?;
        if let Some(index) = columns
            .iter()
            .position(|item: &&Field| item.col == field.col)
        {
            return Ok(index);
        }
        columns.push(field);
        Ok::<usize, String>(columns.len() - 1)
    };
    let mut rules = Vec::new();
    for (index, rule) in query.rules.iter().enumerate() {
        if index == 0 && rule.join.is_some() {
            return Err("The first recipient rule has no join".into());
        }
        let empty = matches!(rule.op, Op::Blank | Op::NotBlank);
        let value = rule.value.as_deref().unwrap_or_default();
        if empty && rule.value.is_some() {
            return Err("Blank and notBlank take no value".into());
        }
        if !empty && (value.trim().is_empty() || value.len() > MAX_VALUE) {
            return Err("Recipient rules need a nonblank value of at most 1024 UTF-8 bytes".into());
        }
        rules.push((
            column(&rule.field)?,
            rule.op,
            Key::new(value),
            rule.join.unwrap_or(Join::And),
        ));
    }
    let mut sort = Vec::new();
    for item in &query.sort {
        let index = column(&item.field)?;
        if sort.iter().any(|&(key, _)| key == index) {
            return Err(format!("Repeated recipient sort field {:?}", item.field));
        }
        sort.push((index, item.descending));
    }
    let mut bytes = 0;
    let mut chosen = Vec::new();
    for &row in &records.rows {
        let keys = row_keys(records, row, &columns, &mut bytes)?;
        // Accumulate each AND group and OR the finished groups.
        let mut any = false;
        let mut group = true;
        for (index, op, value, join) in &rules {
            let matches = keys[*index].matches(*op, value);
            match join {
                Join::And => group &= matches,
                Join::Or => {
                    any |= group;
                    group = matches;
                }
            }
        }
        if any || group {
            chosen.push((row, keys));
        }
    }
    if !sort.is_empty() {
        chosen.sort_by(|(_, lhs), (_, rhs)| {
            sort.iter()
                .map(|&(index, descending)| {
                    let order = lhs[index].compare(&rhs[index]);
                    if descending { order.reverse() } else { order }
                })
                .find(|order| !order.is_eq())
                .unwrap_or(Ordering::Equal)
        });
    }
    Ok(chosen.into_iter().map(|(row, _)| row).collect())
}

struct HashSink(Sha256);

impl io::Write for HashSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Plan {
    fields: Vec<String>,
    available: usize,
    rows: Vec<u32>,
    paragraphs: Vec<Paragraph>,
    per_record: usize,
    last_break: bool,
    has_fields: bool,
    review: String,
}

impl Plan {
    fn build(doc: &Document, query: &MergeRecipientQuery, revision: u64) -> Result<Self, String> {
        let docs = doc.docs()?;
        docs.require_legacy_doc()?;
        let records = Records::read(docs, &query.sheet)?;
        let rows = choose(&records, query)?;
        let templates = templates(docs, &records)?;
        let has_fields = templates.iter().any(|item| !item.placeholders.is_empty());
        let paragraphs = render(&records, &templates, &rows, true)?;
        let fields: Vec<_> = records
            .fields
            .iter()
            .map(|field| field.label.clone())
            .collect();
        let mut hash = HashSink(Sha256::new());
        hash.0.update(b"liris merge recipient review v1\n");
        serde_json::to_writer(&mut hash, &(revision, query, &fields, &rows, &paragraphs))
            .map_err(|error| error.to_string())?;
        let review = format!("{:x}", hash.0.finalize());
        Ok(Self {
            fields,
            available: records.rows.len(),
            rows,
            paragraphs,
            per_record: templates.len(),
            last_break: templates
                .last()
                .is_some_and(|item| item.paragraph.page_break_after),
            has_fields,
            review,
        })
    }

    fn report(&self, sheet: &str, revision: u64, record: Option<usize>) -> Result<Value, String> {
        let sample = if self.rows.is_empty() && record.is_none() {
            Value::Null
        } else {
            let record = record.unwrap_or(1);
            if record == 0 || record > self.rows.len() {
                return Err("Sample record is outside the reviewed recipient list".into());
            }
            let mut paragraphs =
                self.paragraphs[(record - 1) * self.per_record..record * self.per_record].to_vec();
            if let Some(last) = paragraphs.last_mut() {
                last.page_break_after = self.last_break;
            }
            json!({"record":record,"row":self.rows[record-1]+1,"paragraphs":paragraphs})
        };
        Ok(
            json!({"sheet":sheet,"revision":revision,"fields":self.fields,"input_records":self.available,
            "records":self.rows.len(),"source_rows":self.rows.iter().map(|row| row+1).collect::<Vec<_>>(),
            "can_finalize":self.has_fields && !self.rows.is_empty(),"review":self.review,"sample":sample}),
        )
    }

    fn finalize(
        self,
        review: &str,
        from: Option<usize>,
        to: Option<usize>,
        format: MergeFormat,
    ) -> Result<Vec<u8>, String> {
        if self.review != review {
            return Err(
                "Recipient review changed. Preview the current query and revision again".into(),
            );
        }
        if !self.has_fields {
            return Err("Merge export requires at least one template field".into());
        }
        let from = from.unwrap_or(1);
        let to = to.unwrap_or(self.rows.len());
        if from == 0 || from > to || to > self.rows.len() {
            return Err(format!(
                "Merge record range {from}..={to} is outside {} reviewed recipients",
                self.rows.len()
            ));
        }
        let start = (from - 1) * self.per_record;
        let end = to * self.per_record;
        let mut paragraphs: Vec<_> = self
            .paragraphs
            .into_iter()
            .skip(start)
            .take(end - start)
            .collect();
        if let Some(last) = paragraphs.last_mut() {
            last.page_break_after = self.last_break;
        }
        for (index, paragraph) in paragraphs.iter_mut().enumerate() {
            paragraph.id = format!("p-{}", index + 1);
        }
        super::encode(paragraphs, format)
    }
}

impl Document {
    /// Inspects saved worksheet identity and field labels without rendering any letters.
    pub fn merge_recipient_fields(&self, sheet: &str) -> Result<Value, String> {
        let records = Records::read(self.docs()?, sheet)?;
        fields(&records)?;
        Ok(
            json!({"sheet":sheet,"fields":records.fields.iter().map(|field| &field.label).collect::<Vec<_>>(),
            "input_records":records.rows.len()}),
        )
    }

    /// Reviews a revision's ordered source rows and one rendered sample.
    pub fn preview_merge_recipients(
        &self,
        query: &MergeRecipientQuery,
        revision: u64,
        record: Option<usize>,
    ) -> Result<Value, String> {
        Plan::build(self, query, revision)?.report(&query.sheet, revision, record)
    }

    /// Finalizes only the exact reviewed query, revision and rendered recipients.
    pub fn export_merge_recipients(
        &self,
        query: &MergeRecipientQuery,
        revision: u64,
        review: &str,
        from: Option<usize>,
        to: Option<usize>,
        format: MergeFormat,
    ) -> Result<Vec<u8>, String> {
        Plan::build(self, query, revision)?.finalize(review, from, to, format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_paragraph","id":"label","text":"Hi {{Name}}","style":"heading-1",
                "runs":[{"start":3,"end":11,"bold":true}]}),
            json!({"op":"add_sheet","id":"recipients"}),
            json!({"op":"set_range","sheet":"recipients","start":"B3","values":[
                ["Name","Region","Qty","Contact"],
                ["Mara","North","02","m"],["Jules","north","=5*2","j"],["Inez","North",10,"i"],
                [null,null,null,null],["Ren","South",8,null],["Élodie","West",12,"e"],["Noah","West",null,null]
            ]}),
        ]).unwrap();
        doc
    }

    fn query(rules: Value, sort: Value) -> MergeRecipientQuery {
        serde_json::from_value(json!({"sheet":"recipients","rules":rules,"sort":sort})).unwrap()
    }

    #[test]
    fn reviewed_rows_follow_precedence_stable_numeric_sort_and_original_identity() {
        let doc = fixture();
        let spec = query(
            json!([
                {"field":"Region","op":"equal","value":"NORTH"},
                {"field":"Qty","op":"greater","value":"3","join":"and"},
                {"field":"Contact","op":"blank","join":"or"}
            ]),
            json!([{"field":"Qty","descending":true}]),
        );
        let saved = serde_json::to_vec(&doc).unwrap();
        let preview = doc.preview_merge_recipients(&spec, 7, Some(2)).unwrap();
        assert_eq!(preview["input_records"], 6);
        assert_eq!(preview["source_rows"], json!([10, 5, 6, 8]));
        assert_eq!(preview["sample"]["row"], 5);
        assert_eq!(preview["sample"]["paragraphs"][0]["text"], "Hi Jules");
        assert_eq!(
            preview["sample"]["paragraphs"][0]["runs"],
            json!([{"start":3,"end":8,"bold":true}])
        );
        let review = preview["review"].as_str().unwrap();
        assert_eq!(
            doc.preview_merge_recipients(&spec, 7, None).unwrap()["review"],
            review
        );
        let bytes = doc
            .export_merge_recipients(&spec, 7, review, Some(2), Some(3), MergeFormat::Docx)
            .unwrap();
        let reopened = Document::from_docx(&bytes).unwrap();
        let inspected = reopened.inspect();
        let letters = inspected["docs"]["paragraphs"].as_array().unwrap();
        assert_eq!(letters[0]["text"], "Hi Jules");
        assert_eq!(letters[0]["page_break_after"], true);
        assert_eq!(letters[1]["text"], "Hi Inez");
        assert!(letters[1].get("page_break_after").is_none());
        assert_eq!(reopened.export_docx().unwrap(), bytes);
        assert_eq!(serde_json::to_vec(&doc).unwrap(), saved);
        assert!(
            doc.export_merge_recipients(&spec, 8, review, None, None, MergeFormat::Txt)
                .is_err()
        );
        let changed = query(json!([{"field":"Region","op":"notBlank"}]), json!([]));
        assert!(
            doc.export_merge_recipients(&changed, 7, review, None, None, MergeFormat::Txt)
                .is_err()
        );
    }

    #[test]
    fn blanks_guard_output_and_invalid_rules_never_silently_drop_recipients() {
        let mut doc = fixture();
        let spec = query(
            json!([{"field":"Qty","op":"greater","value":"11"}]),
            json!([]),
        );
        assert_eq!(
            doc.preview_merge_recipients(&spec, 1, None).unwrap()["source_rows"],
            json!([9])
        );
        let spec = query(
            json!([{"field":"Qty","op":"greater","value":"99"}]),
            json!([]),
        );
        let report = doc.preview_merge_recipients(&spec, 1, None).unwrap();
        assert_eq!(report["sample"], Value::Null);
        assert_eq!(report["can_finalize"], false);
        assert!(
            doc.export_merge_recipients(
                &spec,
                1,
                report["review"].as_str().unwrap(),
                None,
                None,
                MergeFormat::Txt
            )
            .is_err()
        );
        for invalid in [
            query(json!([{"field":"typo","op":"blank"}]), json!([])),
            query(json!([{"field":"Qty","op":"blank","value":"1"}]), json!([])),
            query(json!([{"field":"Qty","op":"blank","join":"or"}]), json!([])),
            query(
                json!([]),
                json!([{"field":"Qty"},{"field":"qty","descending":true}]),
            ),
        ] {
            assert!(doc.preview_merge_recipients(&invalid, 1, None).is_err());
        }
        doc.edit(&[json!({"op":"set_cell","sheet":"recipients","cell":"D5","input":"=1/0"})])
            .unwrap();
        assert!(
            doc.preview_merge_recipients(&spec, 2, None)
                .unwrap_err()
                .contains("D5")
        );
    }
}
