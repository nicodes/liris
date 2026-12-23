//! Ranked search over every command, from words that describe a task.
//!
//! Each command has a one-line summary in `summaries.txt`, so an agent can find
//! a command without knowing its name. A result does not have to contain all
//! words. Words that few commands contain count more.

use std::collections::HashMap;

const SUMMARIES: &str = include_str!("summaries.txt");
const SHARED: &str = "shared";
const START: &str = "start";

/// The one-line meaning of a command and the extra words that should find it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    pub text: &'static str,
    pub keywords: &'static str,
    /// The verb means the same in every workspace that has it.
    pub shared: bool,
}

pub(crate) struct Summaries {
    entries: HashMap<(&'static str, &'static str), Summary>,
    start: HashMap<&'static str, Vec<&'static str>>,
}

impl Summaries {
    pub fn load() -> Self {
        let mut section = "";
        let mut entries = HashMap::new();
        let mut start = HashMap::new();
        for line in SUMMARIES.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                section = name;
                continue;
            }
            let (verb, rest) = line
                .split_once(": ")
                .expect("VERB: Summary in summaries.txt");
            if section == START {
                start.insert(verb, rest.split_whitespace().collect());
                continue;
            }
            let (text, keywords) = rest.split_once(" | ").unwrap_or((rest, ""));
            let summary = Summary {
                text,
                keywords,
                shared: section == SHARED,
            };
            let previous = entries.insert((section, verb), summary);
            assert!(previous.is_none(), "summaries.txt repeats {section} {verb}");
        }
        Self { entries, start }
    }

    pub fn get(&self, workspace: &'static str, verb: &'static str) -> Option<Summary> {
        self.entries
            .get(&(workspace, verb))
            .or_else(|| self.entries.get(&(SHARED, verb)))
            .copied()
    }

    /// The commands to learn first in a workspace, in the order of a task.
    pub fn start(&self, workspace: &str) -> &[&'static str] {
        self.start.get(workspace).map_or(&[], Vec::as_slice)
    }

    #[cfg(test)]
    pub fn keys(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        self.entries.keys().copied()
    }
}

/// One searchable command. `label` is another name that people see, such as a
/// Studio control.
pub(crate) struct Entry<'a> {
    pub workspace: &'static str,
    pub verb: &'static str,
    pub summary: Summary,
    pub label: &'static str,
    /// One of the commands to learn first.
    pub start: bool,
    pub options: &'a [CommandOption],
}

/// An option of a command. Its name counts more than its explanation.
pub(crate) struct CommandOption {
    pub name: String,
    pub text: String,
    name_stems: Vec<String>,
    text_stems: Vec<String>,
}

impl CommandOption {
    /// `kind` is the type of the value. It is shown if there is no explanation, but not searched:
    /// words such as `left|center|right` say nothing about the command.
    pub fn new(name: &str, explanation: Option<&str>, kind: &str) -> Self {
        Self {
            name: name.into(),
            text: explanation.unwrap_or(kind).into(),
            name_stems: stems(name),
            text_stems: stems(explanation.unwrap_or_default()),
        }
    }

    fn word(&self, word: &str) -> f64 {
        let name = contains(&self.name_stems, word) * OPTION;
        name.max(contains(&self.text_stems, word) * OPTION_TEXT)
    }
}

const VERB: f64 = 3.0;
const LABEL: f64 = 2.5;
const SUMMARY: f64 = 2.0;
const KEYWORD: f64 = 2.0;
const WORKSPACE: f64 = 1.5;
const OPTION: f64 = 1.4;
const OPTION_TEXT: f64 = 0.9;
/// A match on the start of a longer word, or on a word of the same meaning.
const PREFIX: f64 = 0.7;
const SYNONYM: f64 = 0.75;
/// Results below this share of the best score only add noise.
const CUTOFF: f64 = 0.35;

const STOP_WORDS: &[&str] = &[
    "a", "all", "an", "and", "are", "as", "at", "be", "by", "can", "do", "for", "from", "how", "i",
    "in", "into", "is", "it", "its", "me", "my", "of", "on", "onto", "make", "or", "please", "so",
    "some", "that", "the", "then", "there", "this", "to", "use", "using", "want", "what", "which",
    "with",
];

/// Words that say what to do but not with what. Each request has one, so it
/// tells less than the other words.
const ACTIONS: &[&str] = &[
    "add", "change", "create", "do", "get", "give", "have", "insert", "new", "place", "put", "set",
    "show", "take",
];
const ACTION_WEIGHT: f64 = 0.65;

/// Words that mean the same in a request. The first match in an entry counts.
const SYNONYMS: &[&[&str]] = &[
    &["picture", "image", "photo", "bitmap", "png", "jpg", "jpeg"],
    &["video", "movie", "film", "footage", "mp4", "mov"],
    &["sound", "audio", "wav"],
    &["music", "song"],
    &["delete", "remove", "erase", "clear", "drop"],
    &["change", "edit", "set", "modify", "adjust", "update"],
    &["add", "insert", "place", "put", "new"],
    &["create", "make", "new", "generate", "build"],
    &["show", "read", "list", "display", "view", "get", "see"],
    &["cut", "split", "trim"],
    &["text", "title", "words", "caption"],
    &[
        "animate",
        "animation",
        "animated",
        "motion",
        "key",
        "keyframe",
    ],
    &["export", "save", "render", "output"],
    &["import", "open", "load"],
    &["resize", "size", "scale"],
    &["color", "colour", "recolor"],
    &["shape", "rectangle", "ellipse", "path"],
    &["artboard", "board", "page"],
    &["merge", "join", "combine"],
    &["duplicate", "copy", "clone"],
    &["check", "inspect", "verify", "validate"],
    &["volume", "gain", "loudness"],
    &["subtitle", "caption"],
    &["model", "mesh", "3d"],
];

/// Reduce a word to a stem, so `cropping`, `crops` and `crop` are equal.
fn stem(word: &str) -> String {
    let mut word = word.to_ascii_lowercase();
    if word == "mov" {
        return "quicktime".into();
    }
    if word.len() > 4 && word.ends_with("ies") {
        word.truncate(word.len() - 3);
        word.push('y');
    } else if word.len() > 3 && word.ends_with('s') && !word.ends_with("ss") {
        word.pop();
    }
    for suffix in ["ing", "ed", "ion"] {
        let Some(root) = word.strip_suffix(suffix) else {
            continue;
        };
        if root.len() < 3 || !root.contains(['a', 'e', 'i', 'o', 'u', 'y']) {
            continue;
        }
        let doubled = {
            let bytes = root.as_bytes();
            let last = bytes[bytes.len() - 1];
            last == bytes[bytes.len() - 2] && !matches!(last, b'l' | b's' | b'z')
        };
        let length = root.len() - usize::from(doubled);
        word.truncate(length);
        break;
    }
    if word.len() > 3 && word.ends_with('e') {
        word.pop();
    }
    word
}

pub(crate) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 1 || word.starts_with(|c: char| c.is_ascii_digit()))
}

fn stems(text: &str) -> Vec<String> {
    words(text).map(stem).collect()
}

struct Term {
    stem: String,
    weight: f64,
    synonyms: Vec<String>,
}

fn terms(query: &str) -> Vec<Term> {
    let mut picked: Vec<_> = words(query)
        .filter(|word| !STOP_WORDS.contains(&word.to_ascii_lowercase().as_str()))
        .collect();
    if picked.is_empty() {
        picked = words(query).collect();
    }
    let mut terms: Vec<Term> = Vec::new();
    for word in picked {
        let stem = stem(word);
        if terms.iter().any(|term| term.stem == stem) {
            continue;
        }
        let synonyms = SYNONYMS
            .iter()
            .map(|group| stems(&group.join(" ")))
            .filter(|group| group.contains(&stem))
            .flatten()
            .filter(|word| *word != stem)
            .collect();
        let action = ACTIONS.contains(&word.to_ascii_lowercase().as_str());
        terms.push(Term {
            stem,
            weight: if action { ACTION_WEIGHT } else { 1.0 },
            synonyms,
        });
    }
    terms
}

/// How well one field of a command contains a word, from 0 to 1.
fn contains(field: &[String], word: &str) -> f64 {
    if field.iter().any(|item| item == word) {
        return 1.0;
    }
    let similar = |item: &String| {
        let (short, long) = (item.len().min(word.len()), item.len().max(word.len()));
        let same = item.bytes().zip(word.bytes()).take_while(|(a, b)| a == b);
        let same = same.count();
        short >= 4 && same == short && short * 3 > long * 2 || same >= 7 && same * 4 > long * 3
    };
    if field.iter().any(similar) {
        PREFIX
    } else {
        0.0
    }
}

struct Fields<'a> {
    options: &'a [CommandOption],
    verb: Vec<String>,
    summary: Vec<String>,
    keywords: Vec<String>,
    label: Vec<String>,
    workspace: String,
    start: bool,
}

impl<'a> Fields<'a> {
    fn new(entry: &Entry<'a>) -> Self {
        Self {
            options: entry.options,
            verb: stems(entry.verb),
            summary: stems(entry.summary.text),
            keywords: stems(entry.summary.keywords),
            label: stems(entry.label),
            workspace: stem(entry.workspace),
            start: entry.start,
        }
    }

    fn word(&self, word: &str) -> f64 {
        [
            contains(&self.verb, word) * VERB,
            contains(&self.label, word) * LABEL,
            contains(&self.summary, word) * SUMMARY,
            contains(&self.keywords, word) * KEYWORD,
        ]
        .into_iter()
        .fold(0.0, f64::max)
    }

    fn term(&self, term: &Term) -> f64 {
        let direct = self.word(&term.stem);
        let similar = term
            .synonyms
            .iter()
            .map(|word| self.word(word) * SYNONYM)
            .fold(0.0, f64::max);
        let workspace = if self.workspace == term.stem {
            WORKSPACE
        } else {
            0.0
        };
        // A word in several fields says more about a command than a word in one.
        let fields = [&self.verb, &self.label, &self.summary, &self.keywords];
        let repeated = fields
            .iter()
            .filter(|field| contains(field, &term.stem) == 1.0)
            .count()
            .saturating_sub(1);
        let option = self
            .options
            .iter()
            .map(|option| option.word(&term.stem))
            .fold(0.0, f64::max);
        direct.max(similar).max(workspace).max(option) + workspace * 0.3 + repeated as f64 * 0.25
    }

    /// Prefer common commands, the workspace that the query names, and the
    /// direct command over its preview or check.
    fn preference(&self, terms: &[Term]) -> f64 {
        let named = terms.iter().any(|term| term.stem == self.workspace);
        let common = if self.start { 1.4 } else { 1.0 } * if named { 1.3 } else { 1.0 };
        if self.start {
            return common;
        }
        let first = self.verb.first().map_or("", String::as_str);
        let asked = terms.iter().any(|term| term.stem == first);
        match first {
            "preview" | "inspect" | "read" | "list" | "check" | "review" | "help" | "describ"
                if !asked =>
            {
                0.8 * common
            }
            _ => common,
        }
    }
}

/// Order the entries by how well they answer the query, best first.
pub(crate) fn rank(entries: &[Entry], query: &str) -> Vec<usize> {
    let terms = terms(query);
    let fields: Vec<_> = entries.iter().map(Fields::new).collect();
    let scores: Vec<Vec<f64>> = fields
        .iter()
        .map(|fields| terms.iter().map(|term| fields.term(term)).collect())
        .collect();
    let rarity: Vec<f64> = (0..terms.len())
        .map(|index| {
            let found = scores.iter().filter(|row| row[index] >= 1.5).count();
            (1.0 + entries.len() as f64 / (1.0 + found as f64)).ln() * terms[index].weight
        })
        .collect();
    let possible: f64 = rarity.iter().sum();
    let mut ranked: Vec<(usize, f64)> = scores
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let score: f64 = row
                .iter()
                .zip(&rarity)
                .map(|(score, idf)| score * idf)
                .sum();
            if score == 0.0 {
                return None;
            }
            let covered: f64 = row
                .iter()
                .zip(&rarity)
                .filter(|(score, _)| **score > 0.0)
                .map(|(_, idf)| idf)
                .sum();
            // The part of the name that the query explains: `crop` is a better
            // answer to "crop" than `perspective-crop`.
            let verb = &fields[index].verb;
            let explained = verb
                .iter()
                .filter(|word| {
                    terms.iter().any(|term| {
                        contains(std::slice::from_ref(*word), &term.stem) > 0.0
                            || term.synonyms.contains(word)
                    })
                })
                .count() as f64
                / verb.len() as f64;
            // The name of a control on the screen is an exact answer.
            let label = &fields[index].label;
            let named = !label.is_empty()
                && label.len() == terms.len()
                && label
                    .iter()
                    .zip(&terms)
                    .all(|(word, term)| *word == term.stem);
            let score = score
                * if named { 3.0 } else { 1.0 }
                * (0.4 + 0.6 * covered / possible)
                * (0.8 + 0.2 * explained)
                * fields[index].preference(&terms);
            Some((index, score))
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| entries[a.0].verb.len().cmp(&entries[b.0].verb.len()))
            .then_with(|| a.0.cmp(&b.0))
    });
    let best = ranked.first().map_or(0.0, |item| item.1);
    ranked
        .into_iter()
        .take_while(|item| item.1 >= best * CUTOFF)
        .map(|item| item.0)
        .collect()
}

/// The options that answer words of the query which the name and the summary of the command do not
/// have, best first.
pub(crate) fn options<'a>(entry: &Entry<'a>, query: &str) -> Vec<&'a CommandOption> {
    let fields = Fields::new(entry);
    let terms: Vec<_> = terms(query)
        .into_iter()
        .filter(|term| fields.word(&term.stem) == 0.0)
        .collect();
    let mut found: Vec<_> = entry
        .options
        .iter()
        .map(|option| {
            let score: f64 = terms.iter().map(|term| option.word(&term.stem)).sum();
            (score, option)
        })
        .filter(|(score, _)| *score >= OPTION * PREFIX)
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = found.first().map_or(0.0, |item| item.0);
    found
        .into_iter()
        .take_while(|(score, _)| *score * 2.0 > best)
        .map(|item| item.1)
        .take(4)
        .collect()
}

/// The names closest to a misspelled verb, best first.
pub(crate) fn closest<'a>(
    verbs: impl Iterator<Item = &'a str>,
    wrong: &str,
    limit: usize,
) -> Vec<&'a str> {
    let allowed = 1 + wrong.len() / 5;
    let mut near: Vec<_> = verbs
        .map(|verb| (distance(verb, wrong), verb))
        .filter(|(distance, _)| *distance <= allowed)
        .collect();
    near.sort();
    near.dedup();
    near.into_iter().take(limit).map(|item| item.1).collect()
}

/// Edits between two names. Two swapped neighbors are one edit.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<_>, Vec<_>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut best = (rows[i - 1][j] + 1)
                    .min(rows[i][j - 1] + 1)
                    .min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(rows[i - 2][j - 2] + 1);
                }
                best
            };
        }
    }
    rows[a.len()][b.len()]
}
