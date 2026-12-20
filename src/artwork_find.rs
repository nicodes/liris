//! Literal review and replacement of editable artwork typography.
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::groups::Hierarchy;
pub use crate::report_find::Search;
use crate::report_find::{Needle, scan};
use crate::typography::SetText;
use crate::{Change, Document};

pub const PAGE_SIZE: usize = 24;
pub const MAX_REVIEW_MATCHES: usize = 256;
pub const MAX_REPLACEMENT_BYTES: usize = 4096;
const MAX_SCAN_BYTES: usize = 4 * 1024 * 1024;
const MAX_REVIEW_TEXT_BYTES: usize = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct Hit {
    pub occurrence: usize,
    pub layer: String,
    pub name: Option<String>,
    pub start: usize,
    pub end: usize,
    pub before: String,
    pub matched: String,
    pub after: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum SkipReason {
    Hidden,
    Locked,
    Unsupported,
}

#[derive(Debug, Serialize)]
struct SkippedLayer {
    layer: String,
    reason: SkipReason,
}

#[derive(Debug, Default, Serialize)]
pub struct Skipped {
    hidden: usize,
    locked: usize,
    unsupported: usize,
    non_text: usize,
    examples: Vec<SkippedLayer>,
}

impl Skipped {
    fn add(&mut self, id: &str, reason: SkipReason) {
        match reason {
            SkipReason::Hidden => self.hidden += 1,
            SkipReason::Locked => self.locked += 1,
            SkipReason::Unsupported => self.unsupported += 1,
        }
        if self.examples.len() < PAGE_SIZE {
            self.examples.push(SkippedLayer {
                layer: id.into(),
                reason,
            });
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Results {
    pub revision: u64,
    pub total: usize,
    pub selected: Option<usize>,
    pub previous: Option<usize>,
    pub next: Option<usize>,
    pub matches: Vec<Hit>,
    pub skipped: Skipped,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub search: Search,
    pub replacement: String,
    /// One-based occurrence in find order. Omit to change all matches.
    pub occurrence: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct LayerReview {
    pub layer: String,
    pub name: Option<String>,
    pub before: String,
    pub after: String,
    pub matches: Vec<Hit>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub revision: u64,
    pub total: usize,
    pub replaced: usize,
    pub plan: String,
    pub layers: Vec<LayerReview>,
    pub skipped: Skipped,
}

pub struct Edit {
    pub(crate) request: Replacement,
    pub(crate) plan: String,
}

fn hit(layer: &crate::Layer, text: &str, occurrence: usize, span: &Range<usize>) -> Hit {
    let before = &text[..span.start];
    let start = before
        .char_indices()
        .rev()
        .nth(31)
        .map_or(0, |(start, _)| start);
    let after = &text[span.end..];
    let end = after
        .char_indices()
        .nth(32)
        .map_or(after.len(), |(end, _)| end);
    Hit {
        occurrence,
        layer: layer.id.clone(),
        name: layer.name.clone(),
        start: span.start,
        end: span.end,
        before: before[start..].to_owned(),
        matched: text[span.clone()].to_owned(),
        after: after[..end].to_owned(),
    }
}

fn inspect(
    document: &Document,
    search: &Search,
    mut found: impl FnMut(usize, &crate::Layer, &str, usize, Range<usize>),
) -> Result<(usize, Skipped), String> {
    let needle = Needle::multiline(search)?;
    let hierarchy = Hierarchy::new(document)?;
    let linked: HashSet<_> = document
        .components
        .variant_nodes()
        .chain(document.components.replica_nodes())
        .collect();
    let clips: HashSet<_> = document
        .groups
        .iter()
        .filter_map(|group| group.clip.as_deref())
        .collect();
    let mut total = 0;
    let mut skipped = Skipped::default();
    let mut bytes = 0;
    for (index, layer) in document.layers.iter().enumerate().rev() {
        let Some(typography) = &layer.typography else {
            skipped.non_text += 1;
            continue;
        };
        let mut hidden = !layer.visible;
        let mut unsupported = linked.contains(layer.id.as_str())
            || layer.guide
            || typography.component_path_bound()
            || clips.contains(layer.id.as_str());
        let mut id = layer.id.as_str();
        while let Some(parent) = hierarchy.parents.get(id) {
            let group = &document.groups[*parent];
            hidden |= !group.visible;
            unsupported |= linked.contains(group.id.as_str());
            id = &group.id;
        }
        let reason = if hidden {
            Some(SkipReason::Hidden)
        } else if layer.locked || layer.track_locked {
            Some(SkipReason::Locked)
        } else if unsupported {
            Some(SkipReason::Unsupported)
        } else {
            None
        };
        if let Some(reason) = reason {
            skipped.add(&layer.id, reason);
            continue;
        }
        let text = typography.component_text();
        bytes += text.len();
        if bytes > MAX_SCAN_BYTES {
            return Err("editable artwork text exceeds the search work limit".into());
        }
        scan(text, &needle, |span| {
            total += 1;
            found(index, layer, text, total, span.bytes);
        });
    }
    Ok((total, skipped))
}

pub(crate) fn find(
    document: &Document,
    revision: u64,
    search: &Search,
    occurrence: usize,
) -> Result<Results, String> {
    if occurrence == 0 {
        return Err("occurrence is one-based".into());
    }
    let first = ((occurrence - 1) / PAGE_SIZE) * PAGE_SIZE;
    let mut matches = Vec::new();
    let (total, skipped) = inspect(document, search, |_, layer, text, ordinal, span| {
        if ordinal > first && ordinal - first <= PAGE_SIZE {
            matches.push(hit(layer, text, ordinal, &span));
        }
    })?;
    if occurrence > total && (total > 0 || occurrence != 1) {
        return Err(format!(
            "occurrence {occurrence} is outside the {total} matches"
        ));
    }
    Ok(Results {
        revision,
        total,
        selected: (total > 0).then_some(occurrence),
        previous: (total > 0).then_some(if occurrence > 1 {
            occurrence - 1
        } else {
            total
        }),
        next: (total > 0).then_some(if occurrence < total {
            occurrence + 1
        } else {
            1
        }),
        matches,
        skipped,
    })
}

pub(crate) fn prepare(
    document: &Document,
    project_path: &std::path::Path,
    revision: u64,
    request: &Replacement,
    expected_plan: Option<&str>,
) -> Result<(Preview, Document), String> {
    if request.occurrence == Some(0) {
        return Err("occurrence is one-based".into());
    }
    if request.replacement.len() > MAX_REPLACEMENT_BYTES
        || request
            .replacement
            .chars()
            .any(|ch| ch.is_control() && ch != '\n')
    {
        return Err("replacement supports up to 4096 UTF-8 bytes and LF line breaks".into());
    }
    let mut by_layer = BTreeMap::<usize, Vec<(usize, Range<usize>)>>::new();
    let mut replaced = 0;
    let (total, skipped) = inspect(
        document,
        &request.search,
        |index, _, text, ordinal, span| {
            if request.occurrence.is_none_or(|wanted| wanted == ordinal)
                && text[span.clone()] != request.replacement
            {
                replaced += 1;
                if replaced <= MAX_REVIEW_MATCHES {
                    by_layer.entry(index).or_default().push((ordinal, span));
                }
            }
        },
    )?;
    if request
        .occurrence
        .is_some_and(|occurrence| occurrence > total)
    {
        return Err("selected match no longer exists".into());
    }
    if replaced == 0 {
        return Err(if total == 0 {
            "no editable artwork matches"
        } else {
            "replacement would change no artwork text"
        }
        .into());
    }
    if replaced > MAX_REVIEW_MATCHES {
        return Err(format!(
            "review at most {MAX_REVIEW_MATCHES} changes at once; narrow the query or choose one match"
        ));
    }

    let mut layers = Vec::with_capacity(by_layer.len());
    let mut text_bytes = 0;
    let mut changes = Vec::with_capacity(by_layer.len());
    for (index, spans) in by_layer.into_iter().rev() {
        let layer = &document.layers[index];
        let text = layer
            .typography
            .as_ref()
            .expect("matched editable text")
            .component_text();
        let removed = spans.iter().map(|(_, span)| span.len()).sum::<usize>();
        let new_len = text.len() - removed + spans.len() * request.replacement.len();
        text_bytes += new_len + text.len();
        if new_len > MAX_REPLACEMENT_BYTES || text_bytes > MAX_REVIEW_TEXT_BYTES {
            return Err("replacement exceeds artwork text or review size limits".into());
        }
        let mut after = String::with_capacity(new_len);
        let mut previous = 0;
        let mut matches = Vec::with_capacity(spans.len());
        for (occurrence, span) in spans {
            after.push_str(&text[previous..span.start]);
            after.push_str(&request.replacement);
            previous = span.end;
            matches.push(hit(layer, text, occurrence, &span));
        }
        after.push_str(&text[previous..]);
        changes.push(Ok(Change::SetText(SetText::content(
            layer.id.clone(),
            after.clone(),
        ))));
        layers.push(LayerReview {
            layer: layer.id.clone(),
            name: layer.name.clone(),
            before: text.to_owned(),
            after,
            matches,
        });
    }
    let mut digest = Sha256::new();
    digest.update(b"liris-artwork-replace-v1\0");
    let project_path = project_path
        .canonicalize()
        .map_err(|_| "artwork review project path is unavailable")?;
    let path = project_path.as_os_str().as_encoded_bytes();
    digest.update((path.len() as u64).to_le_bytes());
    digest.update(path);
    // Bind to the full saved document, including style and all dependent artwork.
    let mut writer = DigestWriter(digest);
    serde_json::to_writer(&mut writer, &(revision, request, &layers, document))
        .map_err(|error| error.to_string())?;
    let plan = format!("{:x}", writer.0.finalize());
    if expected_plan.is_some_and(|expected| expected != plan) {
        return Err("replacement review no longer matches; review the saved artwork again".into());
    }
    let candidate = document.edited_changes(changes)?;
    Ok((
        Preview {
            revision,
            total,
            replaced,
            plan,
            layers,
            skipped,
        },
        candidate,
    ))
}

struct DigestWriter(Sha256);

impl std::io::Write for DigestWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
