mod text;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Document, MAX_PARAGRAPHS, Paragraph};
use text::{TextEdit, text_edits};

pub const DOCS_COMPARE_MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
pub const DOCS_COMPARE_MAX_WORK: usize = 2_000_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompareGranularity {
    #[default]
    Word,
    Character,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocsCompareFormat {
    Txt,
    Docx,
    Native,
}

impl DocsCompareFormat {
    /// Opens a bounded candidate document by its declared format.
    pub fn read(self, bytes: &[u8]) -> Result<Document, String> {
        if bytes.len() > DOCS_COMPARE_MAX_INPUT_BYTES {
            return Err("The revised document exceeds the comparison input limit.".into());
        }
        match self {
            Self::Txt => Document::from_txt(bytes),
            Self::Docx => Document::from_docx(bytes),
            Self::Native => {
                crate::project::read_project_document(bytes).map_err(|error| error.to_string())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompareInlineDecision {
    pub change: usize,
    pub span: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompareInlineSelection {
    pub plan: String,
    pub spans: Vec<CompareInlineDecision>,
}

pub(crate) enum ComparisonSelection<'a> {
    Paragraphs(Option<&'a [usize]>),
    Inline {
        paragraphs: &'a [usize],
        selection: &'a CompareInlineSelection,
    },
}

#[derive(Clone, Copy)]
struct BlockChange {
    at: usize,
    original: Option<usize>,
    revised: Option<usize>,
}

struct Plan<'a> {
    original: &'a [Paragraph],
    revised: &'a [Paragraph],
    changes: Vec<BlockChange>,
    digest: String,
    work: usize,
    granularity: CompareGranularity,
    proposed: HashSet<&'a str>,
}

pub(crate) struct ComparisonPatch(Vec<ParagraphPatch>);

struct ParagraphPatch {
    change: BlockChange,
    replacement: Option<Paragraph>,
    inline: Vec<(Range<usize>, usize)>,
}

fn eligible_inline(old: &Paragraph, new: &Paragraph, edits: &[TextEdit]) -> bool {
    !edits.is_empty() && old.style == new.style && old.page_break_after == new.page_break_after
}

fn equal_blocks<T: PartialEq>(
    a: &[T],
    b: &[T],
    work: &mut usize,
) -> Result<Vec<(usize, usize)>, String> {
    let prefix = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut result = (0..prefix).map(|index| (index, index)).collect::<Vec<_>>();
    let tail_a = a.len() - suffix;
    let tail_b = b.len() - suffix;
    let x = &a[prefix..tail_a];
    let y = &b[prefix..tail_b];
    if !x.is_empty() && !y.is_empty() {
        let columns = y.len() + 1;
        let cells = (x.len() + 1)
            .checked_mul(columns)
            .ok_or("comparison exceeds the alignment work limit")?;
        *work = work
            .checked_sub(cells)
            .ok_or("comparison exceeds the alignment work limit")?;
        let mut scores = vec![0_u32; cells];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                let index = i * columns + j;
                scores[index] = if x[i] == y[j] {
                    scores[index + columns + 1] + 1
                } else {
                    scores[index + 1].max(scores[index + columns])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() && j < y.len() {
            if x[i] == y[j] {
                result.push((prefix + i, prefix + j));
                i += 1;
                j += 1;
            } else if scores[i * columns + j + columns] >= scores[i * columns + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    result.extend((0..suffix).map(|i| (tail_a + i, tail_b + i)));
    Ok(result)
}

fn patches(
    original: usize,
    revised: usize,
    matches: impl IntoIterator<Item = (usize, usize)>,
) -> impl Iterator<Item = (Range<usize>, Range<usize>)> {
    let mut previous = (0, 0);
    matches
        .into_iter()
        .chain([(original, revised)])
        .filter_map(move |(a, b)| {
            let changes = (previous.0..a, previous.1..b);
            previous = (a + 1, b + 1);
            (!changes.0.is_empty() || !changes.1.is_empty()).then_some(changes)
        })
}

fn same_story(document: &Document, revised: bool) -> Result<&[Paragraph], String> {
    let docs = document.docs()?;
    if docs.report.is_some()
        || (docs.paragraphs.is_empty() && (docs.deck.is_some() || !docs.sheets.is_empty()))
    {
        return Err("Compare requires a Docs paragraph story. Reports, slides and worksheets are outside its scope.".into());
    }
    if revised && !docs.review.is_empty() {
        return Err(
            "Resolve the revised document's proposals and remove its comments before comparison."
                .into(),
        );
    }
    Ok(&docs.paragraphs)
}

fn paragraph_keys(paragraphs: &[Paragraph]) -> Result<Vec<[u8; 32]>, String> {
    paragraphs
        .iter()
        .map(|paragraph| {
            let bytes = serde_json::to_vec(&(
                &paragraph.text,
                paragraph.style,
                &paragraph.runs,
                paragraph.page_break_after,
            ))
            .map_err(|error| error.to_string())?;
            Ok(Sha256::digest(bytes).into())
        })
        .collect()
}

fn plan<'a>(
    original: &'a Document,
    revised: &'a Document,
    granularity: CompareGranularity,
) -> Result<Plan<'a>, String> {
    let proposed = original
        .docs()?
        .review
        .changes
        .iter()
        .map(|item| item.paragraph.as_str())
        .collect::<HashSet<_>>();
    let original = same_story(original, false)?;
    let revised = same_story(revised, true)?;
    let old_keys = paragraph_keys(original)?;
    let new_keys = paragraph_keys(revised)?;
    let mut work = DOCS_COMPARE_MAX_WORK;
    let matches = equal_blocks(&old_keys, &new_keys, &mut work)?;
    let mut changes = Vec::new();
    for (old, new) in patches(original.len(), revised.len(), matches) {
        for offset in 0..old.len().max(new.len()) {
            changes.push(BlockChange {
                at: old.start + offset.min(old.len()),
                original: (offset < old.len()).then_some(old.start + offset),
                revised: (offset < new.len()).then_some(new.start + offset),
            });
        }
    }
    let mut digest = Sha256::new();
    digest.update(b"liris/docs/compare/1");
    digest.update([granularity as u8]);
    for (paragraph, key) in original.iter().zip(old_keys) {
        digest.update((paragraph.id.len() as u32).to_le_bytes());
        digest.update(&paragraph.id);
        digest.update(key);
    }
    digest.update((original.len() as u32).to_le_bytes());
    for key in new_keys {
        digest.update(key);
    }
    digest.update((revised.len() as u32).to_le_bytes());
    Ok(Plan {
        original,
        revised,
        changes,
        digest: format!("{:x}", digest.finalize()),
        work,
        granularity,
        proposed,
    })
}

impl Plan<'_> {
    fn compared_text(&self) -> Result<(Vec<Vec<TextEdit>>, String), String> {
        let mut work = self.work;
        let mut digest = Sha256::new();
        digest.update(b"liris/docs/compare/inline/1");
        digest.update(self.digest.as_bytes());
        let text = self
            .changes
            .iter()
            .map(|change| {
                let edits = match change.original.zip(change.revised) {
                    Some((old, new)) => text_edits(
                        &self.original[old].text,
                        &self.revised[new].text,
                        self.granularity,
                        &mut work,
                    )?,
                    None => Vec::new(),
                };
                digest.update((edits.len() as u64).to_le_bytes());
                for edit in &edits {
                    for offset in [
                        edit.original.start,
                        edit.original.end,
                        edit.revised.start,
                        edit.revised.end,
                    ] {
                        digest.update((offset as u64).to_le_bytes());
                    }
                }
                Ok(edits)
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok((text, format!("{:x}", digest.finalize())))
    }

    fn view(&self) -> Result<Value, String> {
        let (text, inline_plan) = self.compared_text()?;
        let changes = self.changes.iter().zip(text).enumerate().map(|(index, (change, edits))| {
            let old = change.original.map(|index| &self.original[index]);
            let new = change.revised.map(|index| &self.revised[index]);
            let (kind, formatting, inline_eligible) = match (old, new) {
                (Some(old), Some(new)) => {
                    let formatting = old.style != new.style || old.runs != new.runs || old.page_break_after != new.page_break_after;
                    let kind = if old.text == new.text { "format" } else { "replace" };
                    (kind, formatting, eligible_inline(old, new, &edits))
                }
                (None, Some(_)) => ("insert", false, false),
                (Some(_), None) => ("remove", false, false),
                (None, None) => unreachable!(),
            };
            let text_changes = edits.iter().enumerate().map(|(index, edit)| {
                json!({"id":index+1,"original":edit.original,"revised":edit.revised})
            }).collect::<Vec<_>>();
            json!({
                "id":index + 1,"kind":kind,"original_index":change.original,"revised_index":change.revised,
                "at":change.at,"original":old,"revised":new,"text_changes":text_changes,"formatting":formatting,
                "inline_eligible":inline_eligible,
                "blocked":old.is_some_and(|paragraph| self.proposed.contains(paragraph.id.as_str()))
            })
        }).collect::<Vec<_>>();
        Ok(
            json!({"plan":self.digest,"inline_plan":inline_plan,"granularity":self.granularity,
            "original_paragraphs":self.original.len(),"revised_paragraphs":self.revised.len(),
            "changes":changes}),
        )
    }

    fn paragraph_ids(&self, ids: &[usize]) -> Result<HashSet<usize>, String> {
        let unique = ids.iter().copied().collect::<HashSet<_>>();
        if ids.len() != unique.len() || ids.iter().any(|&id| id == 0 || id > self.changes.len()) {
            return Err("Choose distinct paragraph comparison change IDs.".into());
        }
        Ok(unique)
    }

    fn inline_ids(
        &self,
        selection: &CompareInlineSelection,
        paragraphs: &HashSet<usize>,
        text: &[Vec<TextEdit>],
    ) -> Result<HashMap<usize, HashSet<usize>>, String> {
        if selection.spans.is_empty() {
            return Err("Choose at least one inline comparison span.".into());
        }
        let mut spans = HashMap::<_, HashSet<_>>::new();
        for &CompareInlineDecision { change, span } in &selection.spans {
            if paragraphs.contains(&change) {
                return Err(
                    "Choose a paragraph or its inline spans, each as a single decision.".into(),
                );
            }
            let index = change
                .checked_sub(1)
                .filter(|&index| index < self.changes.len())
                .ok_or("Unknown paragraph comparison change ID.")?;
            let Some((old, new)) = self.changes[index]
                .original
                .zip(self.changes[index].revised)
            else {
                return Err("Inline decisions require a replacement paragraph with matching paragraph properties.".into());
            };
            if !eligible_inline(&self.original[old], &self.revised[new], &text[index]) {
                return Err(
                    "Inline decisions require changed text and matching paragraph properties."
                        .into(),
                );
            }
            if span == 0
                || span > text[index].len()
                || !spans.entry(change).or_default().insert(span)
            {
                return Err("Choose distinct inline span IDs from the reviewed paragraph.".into());
            }
        }
        Ok(spans)
    }

    fn accept(
        self,
        digest: &str,
        selection: ComparisonSelection<'_>,
    ) -> Result<ComparisonPatch, String> {
        if self.digest != digest {
            return Err("The comparison plan changed. Compare the documents again before accepting changes.".into());
        }
        let (text, inline_digest) = self.compared_text()?;
        let (selected, inline) = match selection {
            ComparisonSelection::Paragraphs(Some([])) => {
                return Err("Choose a nonempty set of distinct comparison change IDs.".into());
            }
            ComparisonSelection::Paragraphs(ids) => (
                ids.map(|ids| self.paragraph_ids(ids)).transpose()?,
                HashMap::new(),
            ),
            ComparisonSelection::Inline {
                paragraphs,
                selection,
            } => {
                if inline_digest != selection.plan {
                    return Err("The inline comparison plan changed. Compare the documents again before accepting spans.".into());
                }
                let paragraphs = self.paragraph_ids(paragraphs)?;
                let spans = self.inline_ids(selection, &paragraphs, &text)?;
                (Some(paragraphs), spans)
            }
        };
        let mut used = self
            .original
            .iter()
            .map(|paragraph| paragraph.id.clone())
            .collect::<HashSet<_>>();
        let mut edits = Vec::new();
        for (index, (change, text)) in self.changes.into_iter().zip(text).enumerate() {
            let id = index + 1;
            if let Some(spans) = inline.get(&id) {
                let old = &self.original[change.original.expect("validated inline original")];
                let new = &self.revised[change.revised.expect("validated inline revised")];
                let (replacement, inline) = apply_inline(
                    old,
                    new,
                    text.iter()
                        .enumerate()
                        .filter_map(|(index, edit)| spans.contains(&(index + 1)).then_some(edit)),
                );
                edits.push(ParagraphPatch {
                    change,
                    replacement: Some(replacement),
                    inline,
                });
                continue;
            }
            if selected.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                continue;
            }
            let replacement = change.revised.map(|revised| {
                let mut paragraph = self.revised[revised].clone();
                paragraph.id = if let Some(original) = change.original {
                    self.original[original].id.clone()
                } else {
                    let base = format!("compare-{}-{id}", &self.digest[..12]);
                    let mut next = base.clone();
                    let mut suffix = 1;
                    while !used.insert(next.clone()) {
                        next = format!("{base}-{suffix}");
                        suffix += 1;
                    }
                    next
                };
                paragraph
            });
            edits.push(ParagraphPatch {
                change,
                replacement,
                inline: Vec::new(),
            });
        }
        Ok(ComparisonPatch(edits))
    }
}

fn apply_inline<'a>(
    old: &Paragraph,
    new: &Paragraph,
    edits: impl Iterator<Item = &'a TextEdit>,
) -> (Paragraph, Vec<(Range<usize>, usize)>) {
    let old_offsets = scalar_offsets(&old.text);
    let new_offsets = scalar_offsets(&new.text);
    let mut replacement = Paragraph {
        id: old.id.clone(),
        text: String::new(),
        style: old.style,
        runs: Vec::new(),
        page_break_after: old.page_break_after,
    };
    let mut output_offset = 0;
    let mut offsets = Vec::new();
    let mut cursor = 0;
    for edit in edits {
        let source = edit.original.start..edit.original.end;
        let target = edit.revised.start..edit.revised.end;
        append_inline(
            &mut replacement,
            old,
            &old_offsets,
            cursor..source.start,
            &mut output_offset,
        );
        append_inline(
            &mut replacement,
            new,
            &new_offsets,
            target.clone(),
            &mut output_offset,
        );
        cursor = source.end;
        offsets.push((source, target.len()));
    }
    append_inline(
        &mut replacement,
        old,
        &old_offsets,
        cursor..old_offsets.len() - 1,
        &mut output_offset,
    );
    (replacement, offsets)
}

fn scalar_offsets(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(index, _)| index)
        .chain([text.len()])
        .collect()
}

fn append_inline(
    result: &mut Paragraph,
    source: &Paragraph,
    offsets: &[usize],
    range: Range<usize>,
    output_offset: &mut usize,
) {
    result
        .text
        .push_str(&source.text[offsets[range.start]..offsets[range.end]]);
    for run in super::inline::mark_range(&source.runs, range.start, range.end) {
        super::inline::Run::append(
            &mut result.runs,
            *output_offset + run.start - range.start,
            *output_offset + run.end - range.start,
            run.marks(),
        );
    }
    *output_offset += range.len();
}

impl ComparisonPatch {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Document {
    /// Inspects a paragraph comparison without changing either document.
    pub fn compare_paragraphs(
        &self,
        revised: &Document,
        granularity: CompareGranularity,
    ) -> Result<Value, String> {
        plan(self, revised, granularity)?.view()
    }

    pub(crate) fn prepare_paragraph_comparison(
        &self,
        revised: &Document,
        granularity: CompareGranularity,
        digest: &str,
        selection: ComparisonSelection<'_>,
    ) -> Result<ComparisonPatch, String> {
        plan(self, revised, granularity)?.accept(digest, selection)
    }

    pub(crate) fn apply_paragraph_comparison(
        &mut self,
        patch: ComparisonPatch,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let mut original = std::mem::take(&mut docs.paragraphs)
            .into_iter()
            .enumerate()
            .peekable();
        let mut result = Vec::new();
        for ParagraphPatch {
            change,
            replacement,
            inline,
        } in patch.0
        {
            while original.peek().is_some_and(|(index, _)| *index < change.at) {
                result.push(original.next().expect("peeked paragraph").1);
            }
            if let Some(index) = change.original {
                let (_, old) = original
                    .next()
                    .filter(|(position, _)| *position == index)
                    .ok_or("comparison no longer fits the original text")?;
                docs.review.require_editable(&old.id)?;
                if let Some(new) = &replacement {
                    if inline.is_empty() {
                        docs.review.rebase_comments(&old.id, &old.text, &new.text);
                    } else {
                        for (range, new_len) in inline.into_iter().rev() {
                            docs.review.rebase_comment_span(
                                &old.id,
                                range.start,
                                range.end,
                                range.start + new_len,
                            );
                        }
                    }
                } else {
                    docs.review.detach_comments(&old.id);
                }
            }
            result.extend(replacement);
        }
        result.extend(original.map(|(_, paragraph)| paragraph));
        if result.len() > MAX_PARAGRAPHS {
            return Err(super::paragraph_limit());
        }
        docs.paragraphs = result;
        docs.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraph_comparison_is_bounded_and_handles_repeated_exact_anchors() {
        let old = Document::from_txt(b"Cove\nMarker\nQuiet inlet\nMarker\nLast stop").unwrap();
        let new = Document::from_txt(b"Cove\nMarker\nMarker\nLast stop\nMarker").unwrap();
        let view = old
            .compare_paragraphs(&new, CompareGranularity::Word)
            .unwrap();
        assert_eq!(view["changes"][0]["kind"], "remove");
        assert_eq!(view["changes"][0]["original"]["text"], "Quiet inlet");
        assert_eq!(view["changes"][1]["kind"], "insert");
        let patch = old
            .prepare_paragraph_comparison(
                &new,
                CompareGranularity::Word,
                view["plan"].as_str().unwrap(),
                ComparisonSelection::Paragraphs(None),
            )
            .unwrap();
        let mut accepted = old.clone();
        accepted.apply_paragraph_comparison(patch).unwrap();
        assert_eq!(accepted.export_txt().unwrap(), new.export_txt().unwrap());
        let old_source = (0..1500)
            .map(|i| format!("Before {i}\n"))
            .collect::<String>();
        let new_source = (0..1500)
            .map(|i| format!("After {i}\n"))
            .collect::<String>();
        let old = Document::from_txt(old_source.as_bytes()).unwrap();
        let new = Document::from_txt(new_source.as_bytes()).unwrap();
        assert!(
            old.compare_paragraphs(&new, CompareGranularity::Word)
                .unwrap_err()
                .contains("work limit")
        );
    }
}
