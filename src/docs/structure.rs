use std::ops::Range;

use serde::{Deserialize, Serialize};

use super::{Docs, Paragraph, ParagraphStyle};
use crate::Document;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportStructureAction {
    MoveUp,
    MoveDown,
    Promote,
    Demote,
}

#[derive(Debug, Serialize)]
pub struct ReportStructureBlock<'a> {
    pub id: &'a str,
    pub index: usize,
    pub text: String,
    pub level: Option<u8>,
    pub parent: Option<&'a str>,
    pub end: usize,
}

#[derive(Debug, Serialize)]
pub struct ReportStructurePlan {
    pub action: ReportStructureAction,
    pub heading: String,
    pub parent_before: Option<String>,
    pub parent_after: Option<String>,
    pub subtree: Vec<String>,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub levels: Vec<ReportStructureLevel>,
    #[serde(skip)]
    range: Range<usize>,
    #[serde(skip)]
    rotation: usize,
}

#[derive(Debug, Serialize)]
pub struct ReportStructureLevel {
    pub id: String,
    pub before: u8,
    pub after: u8,
}

struct Outline {
    levels: Vec<Option<u8>>,
    parents: Vec<Option<usize>>,
    ends: Vec<usize>,
}

impl Outline {
    fn new(levels: Vec<Option<u8>>) -> Self {
        let mut stack: Vec<(usize, u8)> = Vec::new();
        let mut ends: Vec<_> = (1..=levels.len()).collect();
        let mut parents = Vec::with_capacity(levels.len());
        for (index, level) in levels.iter().copied().enumerate() {
            if let Some(level) = level {
                while stack.last().is_some_and(|&(_, parent)| parent >= level) {
                    ends[stack.pop().expect("found a heading").0] = index;
                }
                parents.push(stack.last().map(|&(index, _)| index));
                stack.push((index, level));
            } else {
                parents.push(stack.last().map(|&(index, _)| index));
            }
        }
        for (index, _) in stack {
            ends[index] = levels.len();
        }
        Self {
            levels,
            parents,
            ends,
        }
    }

    fn from_paragraphs(paragraphs: &[Paragraph]) -> Self {
        Self::new(paragraphs.iter().map(|p| p.style.heading_level()).collect())
    }
}

impl Document {
    pub fn read_report_structure(&self) -> Result<Vec<ReportStructureBlock<'_>>, String> {
        let paragraphs = &self.docs()?.paragraphs;
        let outline = Outline::from_paragraphs(paragraphs);
        Ok(paragraphs
            .iter()
            .enumerate()
            .map(|(index, paragraph)| ReportStructureBlock {
                id: &paragraph.id,
                index,
                text: paragraph.text.chars().take(120).collect(),
                level: outline.levels[index],
                parent: outline.parents[index].map(|p| paragraphs[p].id.as_str()),
                end: outline.ends[index],
            })
            .collect())
    }

    pub fn preview_report_structure(
        &self,
        heading: &str,
        action: ReportStructureAction,
    ) -> Result<ReportStructurePlan, String> {
        plan(self.docs()?, heading, action)
    }

    pub(crate) fn apply_report_structure(
        &mut self,
        heading: &str,
        action: ReportStructureAction,
    ) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let change = plan(docs, heading, action)?;
        if change.rotation > 0 {
            docs.paragraphs[change.range].rotate_left(change.rotation);
        } else {
            for paragraph in &mut docs.paragraphs[change.range] {
                if let Some(level) = paragraph.style.heading_level() {
                    paragraph.style = match (action, level) {
                        (ReportStructureAction::Demote, 1)
                        | (ReportStructureAction::Promote, 3) => ParagraphStyle::Heading2,
                        (ReportStructureAction::Demote, 2) => ParagraphStyle::Heading3,
                        (ReportStructureAction::Promote, 2) => ParagraphStyle::Heading1,
                        _ => unreachable!("validated heading levels"),
                    };
                }
            }
        }
        Ok(())
    }
}

fn plan(
    docs: &Docs,
    heading: &str,
    action: ReportStructureAction,
) -> Result<ReportStructurePlan, String> {
    let paragraphs = &docs.paragraphs;
    let index = docs.index(heading)?;
    let outline = Outline::from_paragraphs(paragraphs);
    let level = outline.levels[index].ok_or("Select a heading paragraph")?;
    let end = outline.ends[index];
    let id = |index: usize| paragraphs[index].id.clone();
    let old_parent = outline.parents[index].map(id);
    let mut new_parent = old_parent.clone();
    let mut levels = Vec::new();
    let (range, rotation) = match action {
        ReportStructureAction::MoveUp | ReportStructureAction::MoveDown => {
            let sibling = |candidate: usize| {
                outline.parents[candidate] == outline.parents[index]
                    && outline.levels[candidate] == Some(level)
            };
            let swap = match action {
                ReportStructureAction::MoveUp => (0..index)
                    .rev()
                    .find(|&candidate| sibling(candidate) && outline.ends[candidate] == index)
                    .map(|candidate| (candidate..end, index - candidate)),
                _ => (end < paragraphs.len() && sibling(end))
                    .then(|| (index..outline.ends[end], end - index)),
            }
            .ok_or("There is no adjacent heading sibling in that direction")?;
            if let Some(report) = &docs.report {
                let anchors = report
                    .sections
                    .values()
                    .filter_map(|section| section.start.as_deref())
                    .chain(
                        report
                            .contents
                            .iter()
                            .filter_map(|contents| contents.before.as_deref()),
                    );
                for anchor in anchors {
                    if swap.0.contains(&docs.index(anchor)?) {
                        return Err("Cannot move headings across a named section or anchored table of contents".into());
                    }
                }
            }
            swap
        }
        ReportStructureAction::Promote | ReportStructureAction::Demote => {
            let shift = if matches!(action, ReportStructureAction::Promote) {
                -1
            } else {
                1
            };
            let mut proposed = outline.levels.clone();
            for (position, slot) in proposed.iter_mut().enumerate().take(end).skip(index) {
                if let Some(level) = slot {
                    let after = level
                        .checked_add_signed(shift)
                        .filter(|n| (1..=3).contains(n))
                        .ok_or("The subtree must stay within heading levels 1 through 3")?;
                    levels.push(ReportStructureLevel {
                        id: id(position),
                        before: *level,
                        after,
                    });
                    *slot = Some(after);
                }
            }
            let revised = Outline::new(proposed);
            let level = revised.levels[index].expect("revised heading");
            let parent = revised.parents[index];
            let parent_level = parent.and_then(|p| revised.levels[p]).unwrap_or(0);
            if level != parent_level + 1 {
                return Err(
                    "The resulting heading needs a parent exactly one level above it".into(),
                );
            }
            if revised.ends[index] != end
                || revised
                    .parents
                    .iter()
                    .enumerate()
                    .any(|(position, parent)| {
                        position != index && *parent != outline.parents[position]
                    })
            {
                return Err(
                    "This level change would reassign blocks outside the selected hierarchy".into(),
                );
            }
            new_parent = parent.map(id);
            (index..end, 0)
        }
    };
    for paragraph in &paragraphs[range.clone()] {
        docs.review.require_editable(&paragraph.id)?;
    }
    let before: Vec<_> = range.clone().map(id).collect();
    let mut after = before.clone();
    after.rotate_left(rotation);
    Ok(ReportStructurePlan {
        action,
        heading: heading.into(),
        parent_before: old_parent,
        parent_after: new_parent,
        subtree: (index..end).map(id).collect(),
        before,
        after,
        levels,
        range,
        rotation,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn report() -> Document {
        let mut doc = Document::from_txt(b"Preface.").unwrap();
        doc.edit(&[
            json!({"op":"add_paragraph","id":"a","text":"Orchard","style":"heading-1","after":"p-1"}),
            json!({"op":"add_paragraph","id":"body-a","text":"Body A.","after":"a"}),
            json!({"op":"add_paragraph","id":"child-a","text":"Inventory","style":"heading-2","after":"body-a"}),
            json!({"op":"add_paragraph","id":"b","text":"Marsh","style":"heading-1","after":"child-a"}),
            json!({"op":"add_paragraph","id":"body-b","text":"Body B.","style":"quote","after":"b"}),
            json!({"op":"add_paragraph","id":"child-b","text":"Birds","style":"heading-2","after":"body-b"}),
            json!({"op":"add_paragraph","id":"c","text":"Harbour","style":"heading-1","after":"child-b"}),
            json!({"op":"format_text","id":"body-b","start":0,"end":4,"bold":true}),
            setting("set-paper", json!({"paper":{}})),
            setting("set-note",json!({"id":"marker","note":{"kind":"footnote","paragraph":"body-a","offset":4,"text":"Field note."}})),
            setting("set-reference",json!({"id":"ref","reference":{"paragraph":"body-b","target":"a","format":"page"}})),
            setting("set-contents",json!({"contents":{"title":"Contents"}})),
        ]).unwrap();
        doc
    }

    fn setting(kind: &str, mut fields: Value) -> Value {
        fields["kind"] = json!(kind);
        json!({"op":"edit_report","edit":fields})
    }

    #[test]
    fn move_swaps_whole_siblings_and_preserves_nodes_and_id_anchors() {
        let mut doc = report();
        let before = doc.inspect();
        let preview = doc
            .preview_report_structure("a", ReportStructureAction::MoveDown)
            .unwrap();
        assert_eq!(preview.subtree, ["a", "body-a", "child-a"]);
        assert_eq!(
            preview.after,
            ["b", "body-b", "child-b", "a", "body-a", "child-a"]
        );
        assert_eq!(doc.inspect(), before);
        doc.apply_report_structure("a", ReportStructureAction::MoveDown)
            .unwrap();
        let later = doc.inspect();
        assert_eq!(later["docs"]["report"], before["docs"]["report"]);
        assert_eq!(
            later["docs"]["paragraphs"][2],
            before["docs"]["paragraphs"][5]
        );
        let entries = doc.read_report(None).unwrap().contents.unwrap().entries;
        assert_eq!(
            entries
                .iter()
                .map(|item| item.paragraph.as_str())
                .collect::<Vec<_>>(),
            ["b", "child-b", "a", "child-a", "c"]
        );
        doc.apply_report_structure("a", ReportStructureAction::MoveUp)
            .unwrap();
        assert_eq!(doc.inspect(), before);
        assert!(
            doc.preview_report_structure("a", ReportStructureAction::MoveUp)
                .is_err()
        );
        doc.edit(&[setting(
            "set-section",
            json!({"id":"second","section":{"start":"b","header":"","footer":"","numbering":"decimal"}}),
        )])
        .unwrap();
        assert!(
            doc.preview_report_structure("a", ReportStructureAction::MoveDown)
                .unwrap_err()
                .contains("section")
        );
    }

    #[test]
    fn relevel_keeps_body_styles_and_does_not_capture_other_siblings() {
        let mut doc = report();
        assert!(
            doc.preview_report_structure("a", ReportStructureAction::Demote)
                .is_err()
        );
        let changed = doc
            .preview_report_structure("b", ReportStructureAction::Demote)
            .unwrap();
        assert_eq!(changed.parent_after.as_deref(), Some("a"));
        assert_eq!(
            changed
                .levels
                .iter()
                .map(|level| level.after)
                .collect::<Vec<_>>(),
            [2, 3]
        );
        doc.apply_report_structure("b", ReportStructureAction::Demote)
            .unwrap();
        assert_eq!(doc.inspect()["docs"]["paragraphs"][5]["style"], "quote");
        assert!(
            doc.preview_report_structure("child-a", ReportStructureAction::Promote)
                .is_err()
        );
        doc.apply_report_structure("b", ReportStructureAction::Promote)
            .unwrap();
        assert_eq!(doc.read_report_structure().unwrap()[6].level, Some(2));
        assert!(
            doc.preview_report_structure("body-a", ReportStructureAction::Promote)
                .is_err()
        );
    }
}
