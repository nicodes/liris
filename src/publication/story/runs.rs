use serde::{Deserialize, Serialize};

pub(super) const MAX_RUNS: usize = 512;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Appearance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) leading: Option<Leading>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Leading {
    Auto,
    Fixed(f64),
}

impl Appearance {
    fn validate(&self) -> Result<(), String> {
        if self.size.is_some_and(|size| !(6.0..=144.0).contains(&size))
            || self
                .fill
                .as_ref()
                .is_some_and(|fill| !crate::valid_hex_paint(fill))
        {
            return Err("character formatting needs a 6–144 px size and a hex fill".into());
        }
        if let Some(Leading::Fixed(leading)) = self.leading
            && !(0.0..=super::MAX_FIXED_LEADING).contains(&leading)
        {
            return Err("fixed character leading must be within 0–432 px".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Run {
    pub(crate) start: usize,
    pub(crate) end: usize,
    #[serde(flatten)]
    pub(crate) appearance: Appearance,
}

pub(super) fn validate(runs: &[Run], count: usize) -> Result<(), String> {
    if runs.len() > MAX_RUNS {
        return Err(format!(
            "story supports up to {MAX_RUNS} character formatting runs"
        ));
    }
    let mut previous = 0;
    for run in runs {
        if run.start < previous
            || run.start >= run.end
            || run.end > count
            || run.appearance == Appearance::default()
        {
            return Err(
                "character formatting runs must have ordered, nonoverlapping Unicode scalar ranges"
                    .into(),
            );
        }
        run.appearance.validate()?;
        previous = run.end;
    }
    Ok(())
}

fn expand(runs: &[Run], count: usize) -> Vec<Appearance> {
    let mut values = vec![Appearance::default(); count];
    for run in runs {
        values[run.start..run.end].fill(run.appearance.clone());
    }
    values
}

pub(crate) fn push(result: &mut Vec<Run>, start: usize, end: usize, appearance: Appearance) {
    if start >= end || appearance == Appearance::default() {
        return;
    }
    if let Some(last) = result.last_mut()
        && last.end == start
        && last.appearance == appearance
    {
        last.end = end;
    } else {
        result.push(Run {
            start,
            end,
            appearance,
        });
    }
}

fn compress(values: Vec<Appearance>) -> Vec<Run> {
    let mut result = Vec::new();
    for (index, appearance) in values.into_iter().enumerate() {
        push(&mut result, index, index + 1, appearance);
    }
    result
}

pub(super) fn apply(
    runs: &[Run],
    count: usize,
    selection: std::ops::Range<usize>,
    appearance: Appearance,
    (clear_size, clear_fill, clear_leading): (bool, bool, bool),
) -> Result<Vec<Run>, String> {
    if selection.is_empty() || selection.end > count {
        return Err(
            "character formatting requires a nonempty Unicode scalar range in the story".into(),
        );
    }
    if appearance.size.is_some() && clear_size
        || appearance.fill.is_some() && clear_fill
        || appearance.leading.is_some() && clear_leading
    {
        return Err("set or inherit each character property separately".into());
    }
    if appearance == Appearance::default() && !clear_size && !clear_fill && !clear_leading {
        return Err("set or inherit a character size, fill, or leading".into());
    }
    let mut values = expand(runs, count);
    for value in &mut values[selection] {
        if appearance.size.is_some() || clear_size {
            value.size = appearance.size;
        }
        if appearance.fill.is_some() || clear_fill {
            value.fill.clone_from(&appearance.fill);
        }
        if appearance.leading.is_some() || clear_leading {
            value.leading = appearance.leading;
        }
    }
    let result = compress(values);
    validate(&result, count)?;
    Ok(result)
}

pub(super) fn remap(runs: &[Run], before: &str, after: &str) -> Vec<Run> {
    if runs.is_empty() {
        return Vec::new();
    }
    let before = before.chars().collect::<Vec<_>>();
    let after = after.chars().collect::<Vec<_>>();
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut values = expand(runs, before.len());
    let source = values
        .get(prefix.saturating_sub(1))
        .cloned()
        .unwrap_or_default();
    values.splice(
        prefix..before.len() - suffix,
        std::iter::repeat_n(source, after.len() - prefix - suffix),
    );
    compress(values)
}

pub(crate) fn byte_spans<'a>(text: &str, runs: &'a [Run]) -> Vec<(usize, usize, &'a Appearance)> {
    if runs.is_empty() {
        return Vec::new();
    }
    let positions = text
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .collect::<Vec<_>>();
    runs.iter()
        .map(|run| (positions[run.start], positions[run.end], &run.appearance))
        .collect()
}

pub(super) fn paint_spans<'a>(
    spans: &[(usize, usize, &'a Appearance)],
) -> Vec<(usize, usize, &'a Appearance)> {
    let mut combined: Vec<(usize, usize, &Appearance)> = Vec::new();
    for &(start, end, appearance) in spans {
        if appearance.size.is_none() && appearance.fill.is_none() {
            continue;
        }
        if let Some((_, previous_end, previous)) = combined.last_mut()
            && *previous_end == start
            && previous.size == appearance.size
            && previous.fill == appearance.fill
        {
            *previous_end = end;
        } else {
            combined.push((start, end, appearance));
        }
    }
    combined
}

pub(crate) fn pieces<'a, 'b>(
    text: &'a str,
    start: usize,
    end: usize,
    spans: &'b [(usize, usize, &'b Appearance)],
) -> impl Iterator<Item = (&'a str, Option<&'b Appearance>)> {
    let mut cursor = start;
    let mut index = spans.partition_point(|(_, end, _)| *end <= start);
    std::iter::from_fn(move || {
        if cursor == end {
            return None;
        }
        let (next, appearance) = match spans.get(index) {
            Some((from, _, _)) if cursor < *from => (end.min(*from), None),
            Some((_, to, appearance)) => {
                index += 1;
                (end.min(*to), Some(*appearance))
            }
            None => (end, None),
        };
        let slice = &text[cursor..next];
        cursor = next;
        Some((slice, appearance))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_replacements_preserve_properties_and_inherit_at_the_boundary() {
        let before = "A😀é B";
        let count = before.chars().count();
        let runs = apply(
            &[],
            count,
            1..3,
            Appearance {
                size: Some(24.0),
                fill: Some("#cc4488".into()),
                leading: Some(Leading::Fixed(26.0)),
            },
            (false, false, false),
        )
        .unwrap();
        let runs = apply(
            &runs,
            count,
            1..2,
            Appearance {
                fill: Some("#113366".into()),
                leading: Some(Leading::Auto),
                ..Appearance::default()
            },
            (false, false, false),
        )
        .unwrap();
        assert_eq!(runs[0].appearance.size, Some(24.0));
        assert_eq!(runs[1].appearance.fill.as_deref(), Some("#cc4488"));
        assert_eq!(runs[0].appearance.leading, Some(Leading::Auto));
        assert_eq!(runs[1].appearance.leading, Some(Leading::Fixed(26.0)));
        let revised = "A😀海é B";
        let remapped = remap(&runs, before, revised);
        assert_eq!((remapped[0].start, remapped[0].end), (1, 3));
        assert_eq!(remapped[1].start, 3);
        let spans = byte_spans(revised, &remapped);
        let pieces = pieces(revised, 0, revised.len(), &spans)
            .map(|(text, _)| text)
            .collect::<Vec<_>>();
        assert_eq!(pieces, ["A", "😀海", "é", " B"]);
        assert!(
            apply(
                &runs,
                count,
                1..7,
                Appearance {
                    size: Some(14.0),
                    ..Appearance::default()
                },
                (false, false, false)
            )
            .is_err()
        );
    }
}
