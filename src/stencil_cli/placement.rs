use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

const PREVIEW: &str = "preview-stencil-placement";
const APPLY: &str = "apply-stencil-placement";
pub(super) const VERBS: &[&str] = &[PREVIEW, APPLY];

pub(super) fn scope() -> Value {
    json!({
        "array":"Horizontal arrays extend right, vertical arrays extend down. Count (2–32) includes the original selection. Gap is measured between group bounds.",
        "mirror":"A reflected copy goes left, right, above or below at the requested gap. Sheet coordinates increase downward. Above decreases Y and below increases Y.",
        "scope":"Select 1–16 distinct whole pieces and add up to 96 new pieces. The operation preserves their editable curves, holes and fill rules.",
        "stock":"Copies must fit on the original sheet and pass the current production plan. New copies use automatic stock and existing manual assignments stay in place."
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| json!({
        "syntax":format!("liris sculpt {verb} PROJECT --pieces ID[,ID...] (--axis horizontal|vertical --count N | --mirror left|right|above|below) --gap MM --if-revision N"),
        "verb":verb,"arguments":[argument("project","project-file",true)],
        "options":[option("pieces","comma-separated-stencil-piece-ids",true),
                   option("gap","nonnegative-millimetres",true),
                   option("axis","horizontal-or-vertical",false),option("count","integer-2-through-32",false),
                   option("mirror","left-right-above-or-below",false),option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris sculpt {verb} card.json --pieces contour-1,contour-3 --axis horizontal --count 2 --gap 5 --if-revision 0"),
                    format!("liris sculpt {verb} card.json --pieces contour-1 --mirror left --gap 4 --if-revision 0")],
        "stencil_placement":scope(),
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, tail @ ..] = args else {
        return Err("Supply a Stencil project and placement options".into());
    };
    if !tail.len().is_multiple_of(2) {
        return Err("Each stencil placement option requires a value".into());
    }
    let mut options = BTreeMap::new();
    for pair in tail.chunks_exact(2) {
        let key = pair[0].as_str();
        if !matches!(
            key,
            "--pieces" | "--gap" | "--axis" | "--count" | "--mirror" | "--if-revision"
        ) {
            return Err(format!("Unknown stencil placement option {key:?}"));
        }
        if options.insert(key, pair[1].as_str()).is_some() {
            return Err(format!("Repeated stencil placement option {key}"));
        }
    }
    let pieces: Vec<_> = options
        .remove("--pieces")
        .ok_or("Supply --pieces ID[,ID...]")?
        .split(',')
        .map(str::trim)
        .collect();
    if pieces.iter().any(|id| id.is_empty()) {
        return Err("Supply distinct, nonempty piece IDs".into());
    }
    let gap = finite_number(options.remove("--gap").ok_or("Supply --gap MM")?, "--gap")?;
    let revision = options
        .remove("--if-revision")
        .and_then(|raw| raw.parse::<u64>().ok())
        .ok_or("Stencil placement requires --if-revision N")?;
    let operation = match (
        options.remove("--axis"),
        options.remove("--count"),
        options.remove("--mirror"),
    ) {
        (Some(axis), Some(count), None) => json!({"mode":"array","axis":axis,
            "count":count.parse::<usize>().map_err(|_| "--count requires a positive integer")?}),
        (None, None, Some(side)) => json!({"mode":"mirror","side":side}),
        _ => {
            return Err(
                "Supply --axis and --count for an array or --mirror SIDE for a reflected copy"
                    .into(),
            );
        }
    };
    let change = json!({"op":"edit_stencil","edit":{"kind":"place_copies",
        "placement":{"pieces":pieces,"gap_mm":gap,"operation":operation}}});
    let project = ProjectFile::new(file);
    let snapshot = super::pinned(&project, Some(revision))?;
    let mut report = snapshot.document.preview_edit(change.clone())?;
    report["reviewed_revision"] = json!(revision);
    let saved = if verb == APPLY {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(saved);
    Ok(Some(report))
}
