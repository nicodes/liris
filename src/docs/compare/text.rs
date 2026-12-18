use std::ops::Range;

use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;

use super::{CompareGranularity, equal_blocks, patches};
type EditRanges = (Range<usize>, Range<usize>);

#[derive(Serialize)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) end: usize,
    text: String,
}

pub(super) struct TextEdit {
    pub(super) original: Span,
    pub(super) revised: Span,
}

struct Units<'a> {
    text: &'a str,
    items: Vec<&'a str>,
    bytes: Vec<usize>,
    scalars: Vec<usize>,
}

impl<'a> Units<'a> {
    fn new(text: &'a str, items: impl Iterator<Item = &'a str>) -> Self {
        let mut units = Self {
            text,
            items: Vec::new(),
            bytes: vec![0],
            scalars: vec![0],
        };
        let (mut bytes, mut scalars) = (0, 0);
        for item in items {
            bytes += item.len();
            scalars += item.chars().count();
            units.items.push(item);
            units.bytes.push(bytes);
            units.scalars.push(scalars);
        }
        units
    }

    fn span(&self, range: Range<usize>, offset: usize) -> Span {
        Span {
            start: offset + self.scalars[range.start],
            end: offset + self.scalars[range.end],
            text: self.slice(range).to_owned(),
        }
    }

    fn slice(&self, range: Range<usize>) -> &'a str {
        &self.text[self.bytes[range.start]..self.bytes[range.end]]
    }
}

pub(super) fn text_edits(
    original: &str,
    revised: &str,
    granularity: CompareGranularity,
    work: &mut usize,
) -> Result<Vec<TextEdit>, String> {
    if original == revised {
        return Ok(Vec::new());
    }
    // Keep one trailing space with each word. Additional spaces remain addressable.
    let original = Units::new(original, original.split_inclusive(' '));
    let revised = Units::new(revised, revised.split_inclusive(' '));
    let matches = equal_blocks(&original.items, &revised.items, work)?;
    let mut edits = Vec::new();
    for (old, new) in patches(original.items.len(), revised.items.len(), matches) {
        if matches!(granularity, CompareGranularity::Character)
            && !old.is_empty()
            && !new.is_empty()
        {
            let original_offset = original.scalars[old.start];
            let revised_offset = revised.scalars[new.start];
            let old = original.slice(old);
            let new = revised.slice(new);
            let old = Units::new(old, old.graphemes(true));
            let new = Units::new(new, new.graphemes(true));
            for (a, b) in character_ranges(&old.items, &new.items, work)? {
                edits.push(TextEdit {
                    original: old.span(a, original_offset),
                    revised: new.span(b, revised_offset),
                });
            }
        } else {
            edits.push(TextEdit {
                original: original.span(old, 0),
                revised: revised.span(new, 0),
            });
        }
    }
    Ok(edits)
}

fn character_ranges(
    old: &[&str],
    new: &[&str],
    work: &mut usize,
) -> Result<Vec<EditRanges>, String> {
    let matches = equal_blocks(old, new, work)?;
    let mut ranges = Vec::<EditRanges>::new();
    for (a, b) in patches(old.len(), new.len(), matches) {
        if let Some((prior_a, prior_b)) = ranges.last_mut() {
            let gap = &old[prior_a.end..a.start];
            let before = prior_a.len().max(prior_b.len());
            let after = a.len().max(b.len());
            // A tiny shared fragment between edits is rarely a useful decision boundary.
            // Keep longer anchors and shared starts of words.
            let word_start = gap.len() >= 3 && gap.first() == Some(&" ");
            if gap.len() == 1
                || (gap.len() < 4 && gap.len() <= before && gap.len() <= after && !word_start)
            {
                prior_a.end = a.end;
                prior_b.end = b.end;
                continue;
            }
        }
        ranges.push((a, b));
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DOCS_COMPARE_MAX_WORK;

    fn compared(old: &str, new: &str, granularity: CompareGranularity) -> Vec<(String, String)> {
        let mut work = DOCS_COMPARE_MAX_WORK;
        text_edits(old, new, granularity, &mut work)
            .unwrap()
            .into_iter()
            .map(|edit| (edit.original.text, edit.revised.text))
            .collect()
    }

    #[test]
    fn paragraph_comparison_groups_changed_words_and_keeps_local_character_anchors() {
        let old = "The gate is open today.";
        let new = "The gate is closed tonight.";
        assert_eq!(
            compared(old, new, CompareGranularity::Word),
            [("open today.".into(), "closed tonight.".into())]
        );
        assert_eq!(
            compared(old, new, CompareGranularity::Character),
            [
                ("open".into(), "closed".into()),
                ("day".into(), "night".into()),
            ]
        );
        assert_eq!(
            compared("One   cabin", "One cabin", CompareGranularity::Word),
            [("  ".into(), "".into())]
        );
        assert_eq!(
            compared("One\tcabin", "One cabin", CompareGranularity::Character),
            [("\t".into(), " ".into())]
        );
    }

    #[test]
    fn paragraph_comparison_uses_graphemes_with_scalar_offsets() {
        let mut work = DOCS_COMPARE_MAX_WORK;
        let old = "A Café note 🧑🏽‍🦽.";
        let new = "A Cafe\u{301} note 🧑🏻‍🦽.";
        let edits = text_edits(old, new, CompareGranularity::Character, &mut work).unwrap();
        assert_eq!(edits.len(), 2);
        let text = |source: &str, span: &Span| {
            source
                .chars()
                .skip(span.start)
                .take(span.end - span.start)
                .collect::<String>()
        };
        assert_eq!(text(old, &edits[0].original), "é");
        assert_eq!(text(new, &edits[0].revised), "e\u{301}");
        assert_eq!(text(old, &edits[1].original), "🧑🏽‍🦽");
        assert_eq!(text(new, &edits[1].revised), "🧑🏻‍🦽");
    }
}
