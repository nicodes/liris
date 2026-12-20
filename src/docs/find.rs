use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use super::report::ReportNote;
use super::review::Review;
use super::{Docs, MAX_DOCS_RUNS, Marks, Paragraph, Run, TXT_IMPORT_MAX_BYTES, validate_text};
use crate::Document;

pub const MAX_QUERY_BYTES: usize = 256;
pub const MAX_RESULT_PAGE: usize = 40;
pub const MAX_REPLACE_MATCHES: usize = 4096;
const CONTEXT: usize = 24;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_word: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub search: Search,
    pub replacement: String,
    /// One-based match ordinal. Omit for all matches.
    #[serde(default)]
    pub occurrence: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct Match {
    pub occurrence: usize,
    pub paragraph: String,
    pub start: usize,
    pub end: usize,
    pub before: String,
    pub matched: String,
    pub after: String,
    runs: Vec<Run>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<Match>>,
}

#[derive(Debug, Serialize)]
pub struct Results {
    pub revision: u64,
    pub total: usize,
    pub selected: Option<usize>,
    pub previous: Option<usize>,
    pub next: Option<usize>,
    pub matches: Vec<Match>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub revision: u64,
    pub plan: String,
    pub total: usize,
    pub replaced: usize,
    pub replacement: String,
    pub matches: Vec<Match>,
}

#[derive(Serialize)]
pub(crate) struct Edit {
    pub(crate) request: Replacement,
    pub(crate) plan: String,
    pub(crate) revision: u64,
}

fn folded(text: &str, exact: bool) -> String {
    if exact {
        return text.nfc().collect();
    }
    let mut value = String::new();
    for scalar in text.chars() {
        match scalar {
            'ß' | 'ẞ' => value.push_str("ss"),
            'ς' => value.push('σ'),
            _ => value.extend(scalar.to_lowercase()),
        }
    }
    value.nfc().collect()
}

pub(crate) struct Needle {
    text: String,
    exact: bool,
    whole: bool,
}

impl Needle {
    fn new(search: &Search) -> Result<Self, String> {
        validate_text(&search.query)?;
        Self::multiline(search)
    }

    pub(crate) fn multiline(search: &Search) -> Result<Self, String> {
        if search.query.is_empty() || search.query.len() > MAX_QUERY_BYTES {
            return Err(format!(
                "find query must contain 1–{MAX_QUERY_BYTES} UTF-8 bytes"
            ));
        }
        if search
            .query
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
        {
            return Err("find query has unsupported control characters".into());
        }
        if search.whole_word && search.query.unicode_words().next().is_none() {
            return Err("whole-word search requires a word".into());
        }
        Ok(Self {
            text: folded(&search.query, search.case_sensitive),
            exact: search.case_sensitive,
            whole: search.whole_word,
        })
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Span {
    pub(crate) bytes: Range<usize>,
    scalars: Range<usize>,
}

struct Boundary {
    normalized: usize,
    byte: usize,
    scalar: usize,
}

pub(crate) fn scan(text: &str, needle: &Needle, mut matched: impl FnMut(Span)) {
    let mut normalized = String::with_capacity(text.len());
    let mut positions = Vec::new();
    let mut scalar = 0;
    for (byte, grapheme) in text.grapheme_indices(true) {
        positions.push(Boundary {
            normalized: normalized.len(),
            byte,
            scalar,
        });
        if grapheme.is_ascii() {
            normalized.extend(grapheme.chars().map(|ch| {
                if needle.exact {
                    ch
                } else {
                    ch.to_ascii_lowercase()
                }
            }));
        } else {
            normalized.push_str(&folded(grapheme, needle.exact));
        }
        scalar += grapheme.chars().count();
    }
    positions.push(Boundary {
        normalized: normalized.len(),
        byte: text.len(),
        scalar,
    });
    let words = if needle.whole {
        text.unicode_word_indices().collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let word_start = |byte| {
        words
            .binary_search_by_key(&byte, |(start, _)| *start)
            .is_ok()
    };
    let word_end = |byte| {
        words
            .binary_search_by_key(&byte, |(start, word)| *start + word.len())
            .is_ok()
    };

    let mut from = 0;
    while let Some(relative) = normalized[from..].find(&needle.text) {
        let start = from + relative;
        let end = start + needle.text.len();
        let locate = |key| positions.binary_search_by_key(&key, |pos| pos.normalized);
        if let (Ok(first), Ok(last)) = (locate(start), locate(end)) {
            let first = &positions[first];
            let last = &positions[last];
            if !needle.whole || (word_start(first.byte) && word_end(last.byte)) {
                matched(Span {
                    bytes: first.byte..last.byte,
                    scalars: first.scalar..last.scalar,
                });
                from = end;
                continue;
            }
        }
        // A rejected candidate may overlap the next valid grapheme-bound match.
        let next = positions.partition_point(|pos| pos.normalized <= start);
        from = positions[next].normalized;
    }
}

fn context(paragraph: &Paragraph, occurrence: usize, span: &Span) -> Match {
    let text = &paragraph.text;
    let prefix = &text[..span.bytes.start];
    let suffix = &text[span.bytes.end..];
    let left = prefix
        .grapheme_indices(true)
        .rev()
        .take(CONTEXT)
        .take_while(|(pos, _)| prefix.len() - pos <= 1024)
        .last()
        .map_or(prefix.len(), |(pos, _)| pos);
    let right = suffix
        .grapheme_indices(true)
        .take(CONTEXT)
        .map(|(pos, grapheme)| pos + grapheme.len())
        .take_while(|end| *end <= 1024)
        .last()
        .unwrap_or(0);
    let mut runs = Vec::new();
    let mut first = paragraph
        .runs
        .partition_point(|run| run.end <= span.scalars.start);
    copy_runs(
        &paragraph.runs,
        &mut first,
        span.scalars.clone(),
        0,
        &mut runs,
    );
    Match {
        occurrence,
        paragraph: paragraph.id.clone(),
        start: span.scalars.start,
        end: span.scalars.end,
        before: prefix[left..].into(),
        matched: text[span.bytes.clone()].into(),
        after: suffix[..right].into(),
        runs,
        result: None,
    }
}

impl Document {
    pub(crate) fn search_report(
        &self,
        revision: u64,
        search: &Search,
        selected: usize,
    ) -> Result<Results, String> {
        if selected == 0 {
            return Err("occurrence is one-based".into());
        }
        let needle = Needle::new(search)?;
        let mut total = 0;
        let mut matches = Vec::new();
        let first = (selected - 1) / MAX_RESULT_PAGE * MAX_RESULT_PAGE + 1;
        for paragraph in &self.docs()?.paragraphs {
            scan(&paragraph.text, &needle, |span| {
                total += 1;
                if total >= first && total - first < MAX_RESULT_PAGE {
                    matches.push(context(paragraph, total, &span));
                }
            });
        }
        if selected > total.max(1) {
            return Err(format!("occurrence {selected} exceeds the {total} matches"));
        }
        let any = total > 0;
        Ok(Results {
            revision,
            total,
            matches,
            selected: any.then_some(selected),
            previous: any.then(|| if selected == 1 { total } else { selected - 1 }),
            next: any.then(|| if selected == total { 1 } else { selected + 1 }),
        })
    }

    pub(crate) fn preview_report_replace(
        &self,
        revision: u64,
        request: &Replacement,
    ) -> Result<Preview, String> {
        prepare(self.docs()?, revision, request).map(|(preview, _)| preview)
    }

    pub(crate) fn apply_report_replace(&mut self, edit: &Edit) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let (preview, patch) = prepare(docs, edit.revision, &edit.request)?;
        if preview.plan != edit.plan {
            return Err("replacement preview changed; review it again before applying".into());
        }
        for (index, paragraph) in patch.paragraphs {
            docs.paragraphs[index] = paragraph;
        }
        docs.review = patch.review;
        if let Some(report) = docs.report.as_mut() {
            report.notes = patch.notes;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Patch {
    paragraphs: Vec<(usize, Paragraph)>,
    review: Review,
    notes: BTreeMap<String, ReportNote>,
}

fn prepare(docs: &Docs, revision: u64, request: &Replacement) -> Result<(Preview, Patch), String> {
    let needle = Needle::new(&request.search)?;
    validate_text(&request.replacement)?;
    if request.occurrence == Some(0) {
        return Err("occurrence is one-based".into());
    }
    let mut spans = Vec::new();
    let mut matches = Vec::new();
    let mut total = 0;
    let mut replaced = 0;
    let mut new_bytes = 0;
    for (index, paragraph) in docs.paragraphs.iter().enumerate() {
        let mut changes = Vec::new();
        let mut removed = 0;
        scan(&paragraph.text, &needle, |span| {
            total += 1;
            if request
                .occurrence
                .is_some_and(|occurrence| occurrence != total)
                || paragraph.text[span.bytes.clone()] == request.replacement
            {
                return;
            }
            replaced += 1;
            removed += span.bytes.len();
            if replaced <= MAX_REPLACE_MATCHES {
                if matches.len() < MAX_RESULT_PAGE {
                    matches.push(context(paragraph, total, &span));
                }
                changes.push(span);
            }
        });
        if !changes.is_empty() {
            let bytes = paragraph.text.len() - removed + changes.len() * request.replacement.len();
            if replaced <= MAX_REPLACE_MATCHES && bytes > super::MAX_PARAGRAPH_BYTES {
                return Err(format!(
                    "replacement exceeds the paragraph size limit in {:?}",
                    paragraph.id
                ));
            }
            spans.push((index, changes, bytes));
            new_bytes += bytes;
        } else {
            new_bytes += paragraph.text.len();
        }
    }
    if replaced > MAX_REPLACE_MATCHES {
        return Err(format!(
            "more than {MAX_REPLACE_MATCHES} replacements; review specific occurrences"
        ));
    }
    if request
        .occurrence
        .is_some_and(|occurrence| occurrence > total)
    {
        return Err(format!("selected occurrence exceeds the {total} matches"));
    }
    if replaced == 0 {
        return Err("no text would change".into());
    }
    if new_bytes > TXT_IMPORT_MAX_BYTES {
        return Err("replacement exceeds the document text size limit".into());
    }

    let mut patch = Patch {
        paragraphs: Vec::with_capacity(spans.len()),
        review: docs.review.clone(),
        notes: docs
            .report
            .as_ref()
            .map(|report| report.notes.clone())
            .unwrap_or_default(),
    };
    let mut run_count: usize = docs
        .paragraphs
        .iter()
        .map(|paragraph| paragraph.runs.len())
        .sum();
    let mut digest = Sha256::new();
    digest.update(b"Liris report replace v1\0");
    digest.update(serde_json::to_vec(&(revision, request)).map_err(|error| error.to_string())?);
    let mut samples = matches.iter_mut().peekable();
    let replacement_len = request.replacement.chars().count();
    for (index, spans, bytes) in spans {
        let original = &docs.paragraphs[index];
        patch.review.require_editable(&original.id)?;
        let original_json =
            serde_json::to_vec(&(original, &spans)).map_err(|error| error.to_string())?;
        digest.update((original_json.len() as u64).to_le_bytes());
        digest.update(original_json);
        let changed = replace_paragraph(original, &spans, &request.replacement, bytes, &mut patch)?;
        let mut byte_delta = 0isize;
        let mut scalar_delta = 0isize;
        for span in &spans {
            if samples.peek().is_some_and(|sample| {
                sample.paragraph == original.id && sample.start == span.scalars.start
            }) {
                let sample = samples.next().expect("checked match sample");
                let byte = span.bytes.start.saturating_add_signed(byte_delta);
                let scalar = span.scalars.start.saturating_add_signed(scalar_delta);
                let result = Span {
                    bytes: byte..byte + request.replacement.len(),
                    scalars: scalar..scalar + replacement_len,
                };
                sample.result = Some(Box::new(context(&changed, sample.occurrence, &result)));
            }
            byte_delta += request.replacement.len() as isize - span.bytes.len() as isize;
            scalar_delta += replacement_len as isize - span.scalars.len() as isize;
        }
        run_count = run_count - original.runs.len() + changed.runs.len();
        patch.paragraphs.push((index, changed));
    }
    if run_count > MAX_DOCS_RUNS {
        return Err(super::runs_limit());
    }
    digest.update(
        serde_json::to_vec(&(&patch.notes, &patch.review)).map_err(|error| error.to_string())?,
    );
    let plan = format!("{:x}", digest.finalize());
    Ok((
        Preview {
            revision,
            plan,
            total,
            replaced,
            replacement: request.replacement.clone(),
            matches,
        },
        patch,
    ))
}

fn replace_paragraph(
    original: &Paragraph,
    spans: &[Span],
    replacement: &str,
    bytes: usize,
    patch: &mut Patch,
) -> Result<Paragraph, String> {
    let mut updated = original.clone();
    updated.text = String::with_capacity(bytes);
    updated.runs.clear();
    let mut byte = 0;
    let mut scalar = 0;
    let mut output = 0;
    let mut run = 0;
    let replacement_len = replacement.chars().count();
    for span in spans {
        updated
            .text
            .push_str(&original.text[byte..span.bytes.start]);
        copy_runs(
            &original.runs,
            &mut run,
            scalar..span.scalars.start,
            output,
            &mut updated.runs,
        );
        output += span.scalars.start - scalar;
        let marks = original
            .runs
            .get(run)
            .filter(|marks| marks.start <= span.scalars.start && span.scalars.start < marks.end)
            .copied()
            .map(Run::marks)
            .unwrap_or_else(Marks::default);
        updated.text.push_str(replacement);
        let end = output + replacement_len;
        Run::append(&mut updated.runs, output, end, marks);
        byte = span.bytes.end;
        scalar = span.scalars.end;
        output = end;
    }
    updated.text.push_str(&original.text[byte..]);
    copy_runs(
        &original.runs,
        &mut run,
        scalar..scalar + original.text[byte..].chars().count(),
        output,
        &mut updated.runs,
    );
    updated.validate_runs()?;

    for (id, note) in patch
        .notes
        .iter_mut()
        .filter(|(_, note)| note.paragraph == original.id)
    {
        if let Some((offset, _)) = rebase(note.offset..note.offset, spans, replacement_len) {
            note.offset = offset;
        } else {
            return Err(format!(
                "replacement crosses report note {id:?}; move or remove its anchor first"
            ));
        }
    }
    for thread in patch
        .review
        .comments
        .iter_mut()
        .filter(|thread| thread.anchor.paragraph == original.id && !thread.anchor.detached)
    {
        let anchor = &mut thread.anchor;
        if let Some((start, end)) = rebase(anchor.start..anchor.end, spans, replacement_len) {
            anchor.start = start;
            anchor.end = end;
        } else {
            return Err(format!(
                "replacement overlaps review comment {:?}; edit its selection separately",
                thread.id
            ));
        }
    }
    Ok(updated)
}

fn copy_runs(
    runs: &[Run],
    index: &mut usize,
    source: Range<usize>,
    output: usize,
    copied: &mut Vec<Run>,
) {
    while let Some(run) = runs.get(*index).copied() {
        if run.start >= source.end {
            break;
        }
        if run.end > source.start {
            Run::append(
                copied,
                output + (run.start.max(source.start) - source.start),
                output + (run.end.min(source.end) - source.start),
                run.marks(),
            );
        }
        if run.end > source.end {
            break;
        }
        *index += 1;
    }
}

fn rebase(anchor: Range<usize>, spans: &[Span], replacement_len: usize) -> Option<(usize, usize)> {
    // Locate the last replacement ending at or before the anchor, then check the next.
    let before = spans.partition_point(|span| span.scalars.end <= anchor.start);
    if let Some(next) = spans.get(before)
        && next.scalars.start < anchor.end
        && anchor.start < next.scalars.end
    {
        return None;
    }
    let removed: usize = spans[..before].iter().map(|span| span.scalars.len()).sum();
    let inserted = before * replacement_len;
    Some((
        anchor.start - removed + inserted,
        anchor.end - removed + inserted,
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample() -> Docs {
        serde_json::from_value(json!({
            "paragraphs": [
                {"id":"first", "style":"heading-2", "text":"pre water AND water end", "runs":[
                    {"start":4,"end":6,"bold":true},
                    {"start":6,"end":9,"italic":true},
                    {"start":10,"end":13,"underline":true},
                    {"start":14,"end":19,"bold":false},
                    {"start":20,"end":23,"strike":true}
                ],"page_break_after":true},
                {"id":"second","text":"Café Café Straße STRASSE. 👩🏽‍🔬 lab."}
            ],
            "review":{"comments":[
                {"id":"mid","author":"Ari","text":"Keep evidence","anchor":{"paragraph":"first","start":10,"end":13,"quote":"AND"}}
            ]}
        })).unwrap()
    }

    fn search(query: &str) -> Search {
        Search {
            query: query.into(),
            case_sensitive: false,
            whole_word: true,
        }
    }

    fn replacement(query: &str, text: &str) -> Replacement {
        Replacement {
            search: search(query),
            replacement: text.into(),
            occurrence: None,
        }
    }

    #[test]
    fn report_find_unicode_matches_exact_original_spans() {
        let docs = sample();
        let target = &docs.paragraphs[1];
        let found = |query| {
            let mut matches = Vec::new();
            scan(
                &target.text,
                &Needle::new(&search(query)).unwrap(),
                |span| {
                    matches.push((&target.text[span.bytes], span.scalars));
                },
            );
            matches
        };
        assert_eq!(found("CAFÉ"), [("Café", 0..4), ("Café", 5..10)]);
        assert_eq!(found("strasse"), [("Straße", 11..17), ("STRASSE", 18..25)]);
        let mut emoji = search("👩");
        emoji.whole_word = false;
        scan(&target.text, &Needle::new(&emoji).unwrap(), |_| {
            panic!("partial grapheme")
        });
        let mut sharp_s = search("s");
        sharp_s.whole_word = false;
        let mut offsets = Vec::new();
        scan("ßs", &Needle::new(&sharp_s).unwrap(), |span| {
            offsets.push(span.scalars)
        });
        assert_eq!(offsets.len(), 1);
        assert_eq!(offsets[0], 1..2);
    }

    #[test]
    fn report_replace_keeps_style_and_untouched_anchor_through_two_exact_spans() {
        let docs = sample();
        let (preview, change) = prepare(&docs, 7, &replacement("water", "lake")).unwrap();
        assert_eq!((preview.total, preview.replaced), (2, 2));
        let first = &change.paragraphs[0].1;
        assert_eq!(first.text, "pre lake AND lake end");
        assert!(first.page_break_after);
        assert!(matches!(
            first.style,
            super::super::ParagraphStyle::Heading2
        ));
        assert_eq!(
            serde_json::to_value(&first.runs).unwrap(),
            json!([
                {"start":4,"end":8,"bold":true},
                {"start":9,"end":12,"underline":true},
                {"start":13,"end":17,"bold":false},
                {"start":18,"end":21,"strike":true}
            ])
        );
        let anchor = &change.review.comments[0].anchor;
        assert_eq!(
            (anchor.start, anchor.end, anchor.quote.as_str()),
            (9, 12, "AND")
        );
        assert_eq!(
            preview.matches[0].result.as_ref().unwrap().after,
            " AND lake end"
        );
        assert_eq!(
            preview.matches[1].result.as_ref().unwrap().before,
            "pre lake AND "
        );
        assert_eq!(docs.paragraphs[0].text, "pre water AND water end");
        assert!(
            prepare(&docs, 7, &replacement("water AND", "pond"))
                .unwrap_err()
                .contains("comment")
        );
        assert!(prepare(&docs, 7, &replacement("", "pond")).is_err());
        assert!(prepare(&docs, 7, &replacement("water", "water")).is_err());
        assert!(prepare(&docs, 7, &replacement("water", &"x".repeat(40_000))).is_err());
        let (deleted, patch) = prepare(&docs, 7, &replacement("water", "")).unwrap();
        assert_eq!(deleted.replaced, 2);
        assert_eq!(patch.paragraphs[0].1.text, "pre  AND  end");
    }

    #[test]
    fn report_replace_adjacent_spans_copy_unconsumed_marks_and_bound_expansion() {
        let mut docs = sample();
        docs.paragraphs[1].text = "q".repeat(4097);
        let mut request = replacement("q", "b");
        request.search.whole_word = false;
        assert!(
            prepare(&docs, 7, &request)
                .unwrap_err()
                .contains("more than")
        );
        request.occurrence = Some(4097);
        let (preview, patch) = prepare(&docs, 7, &request).unwrap();
        assert_eq!(preview.replaced, 1);
        assert!(patch.paragraphs[0].1.text.ends_with('b'));

        let spans = [
            Span {
                bytes: 4..6,
                scalars: 4..6,
            },
            Span {
                bytes: 6..9,
                scalars: 6..9,
            },
        ];
        let mut patch = Patch {
            paragraphs: vec![],
            review: docs.review.clone(),
            notes: BTreeMap::new(),
        };
        let edited = replace_paragraph(&docs.paragraphs[0], &spans, "q", 20, &mut patch).unwrap();
        assert_eq!(edited.text, "pre qq AND water end");
        assert_eq!(edited.runs[0].marks().bold, Some(true));
        assert_eq!(edited.runs[1].marks().italic, Some(true));
        assert_eq!(edited.runs[2].start, 7);
    }
}
