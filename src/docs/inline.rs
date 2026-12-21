use serde::{Deserialize, Deserializer, Serialize, de};

use crate::present;

pub(super) const MAX_PARAGRAPH_RUNS: usize = 2048;
pub(super) const MAX_DOCS_RUNS: usize = 16384;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Marks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) strike: Option<bool>,
}

impl Marks {
    pub(super) fn is_empty(self) -> bool {
        self == Self::default()
    }

    fn patch(self, marks: Self) -> Self {
        Self {
            bold: marks.bold.or(self.bold),
            italic: marks.italic.or(self.italic),
            underline: marks.underline.or(self.underline),
            strike: marks.strike.or(self.strike),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Run {
    pub(super) start: usize,
    pub(super) end: usize,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    bold: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    italic: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    underline: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    strike: Option<bool>,
}

impl Run {
    pub(super) fn marks(self) -> Marks {
        Marks {
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strike: self.strike,
        }
    }

    pub(super) fn append(runs: &mut Vec<Self>, start: usize, end: usize, marks: Marks) {
        if start >= end || marks.is_empty() {
            return;
        }
        if let Some(last) = runs.last_mut()
            && last.end == start
            && last.marks() == marks
        {
            last.end = end;
            return;
        }
        runs.push(Self {
            start,
            end,
            bold: marks.bold,
            italic: marks.italic,
            underline: marks.underline,
            strike: marks.strike,
        });
    }
}

pub(super) fn deserialize_runs<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Run>, D::Error> {
    canonicalize(Vec::deserialize(deserializer)?).map_err(de::Error::custom)
}

pub(super) fn check_limit(runs: &[Run]) -> Result<(), String> {
    if runs.len() > MAX_PARAGRAPH_RUNS {
        return Err(format!(
            "paragraph exceeds the {MAX_PARAGRAPH_RUNS} inline run limit"
        ));
    }
    Ok(())
}

pub(super) fn canonicalize(runs: Vec<Run>) -> Result<Vec<Run>, String> {
    check_limit(&runs)?;
    let mut canonical = Vec::with_capacity(runs.len());
    let mut end = 0;
    for run in runs {
        let marks = run.marks();
        if run.start >= run.end || run.start < end || marks.is_empty() {
            return Err(
                "inline runs must contain marks and be sorted, nonempty and non-overlapping".into(),
            );
        }
        Run::append(&mut canonical, run.start, run.end, marks);
        end = run.end;
    }
    Ok(canonical)
}

pub(super) fn mark_range(runs: &[Run], start: usize, end: usize) -> impl Iterator<Item = Run> + '_ {
    let from = runs.partition_point(|run| run.end <= start);
    runs[from..]
        .iter()
        .take_while(move |run| start < end && run.start < end)
        .map(move |run| Run {
            start: run.start.max(start),
            end: run.end.min(end),
            ..*run
        })
}

pub(super) fn format_runs(
    runs: &[Run],
    start: usize,
    end: usize,
    patch: Option<Marks>,
) -> Vec<Run> {
    let mut output = Vec::with_capacity(runs.len() + 2);
    for run in mark_range(runs, 0, start) {
        Run::append(&mut output, run.start, run.end, run.marks());
    }
    if let Some(patch) = patch {
        let mut cursor = start;
        for run in mark_range(runs, start, end) {
            Run::append(&mut output, cursor, run.start, patch);
            Run::append(&mut output, run.start, run.end, run.marks().patch(patch));
            cursor = run.end;
        }
        Run::append(&mut output, cursor, end, patch);
    }
    for run in mark_range(runs, end, usize::MAX) {
        Run::append(&mut output, run.start, run.end, run.marks());
    }
    output
}

pub(super) fn preserve_runs(old: &str, new: &str, runs: &[Run]) -> Vec<Run> {
    if runs.is_empty() {
        return Vec::new();
    }
    let old_len = old.chars().count();
    let new_len = new.chars().count();
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take(old_len.min(new_len) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    let old_suffix = old_len - suffix;
    let new_suffix = new_len - suffix;
    let inherited = prefix
        .checked_sub(1)
        .or((old_suffix > 0).then_some(0))
        .and_then(|index| {
            runs.iter()
                .find(|run| run.start <= index && index < run.end)
        })
        .map_or_else(Marks::default, |run| run.marks());
    let mut output = Vec::with_capacity(runs.len() + 1);
    for run in mark_range(runs, 0, prefix) {
        Run::append(&mut output, run.start, run.end, run.marks());
    }
    Run::append(&mut output, prefix, new_suffix, inherited);
    for run in mark_range(runs, old_suffix, old_len) {
        Run::append(
            &mut output,
            new_suffix + (run.start - old_suffix),
            new_suffix + (run.end - old_suffix),
            run.marks(),
        );
    }
    output
}
