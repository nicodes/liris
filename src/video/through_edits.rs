use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "find-through-edits",
    "preview-join-through-edit",
    "join-through-edit",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let mut args = vec![argument("file", "project-file", true)];
    let (pair, example) = if verb == "find-through-edits" {
        ("", "program.json --if-revision 7")
    } else {
        args.extend([
            argument("left", "earlier-clip-id", true),
            argument("right", "later-clip-id", true),
        ]);
        (" LEFT RIGHT", "program.json walk walk-tail --if-revision 7")
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} FILE{pair} --if-revision N"),
        "arguments":args,"options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} {example}")],
        "requires_revision":true,
        "model":"Find and inspect stack-adjacent ordinary PNG-sequence or imported movie clips with the same source map and continuous source time. Apply retains the earlier picture ID and earlier linked sound ID. Timeline frames and samples stay unchanged. Untimed artwork views show one layer after the join.",
        "limits":"Both halves must have equal saved appearance, animation and editorial state, and the same picture track. External effects, assemblies and retimed footage are refused. Linked sound must match source, track, gain and calibration and have no fade at the cut. Outer fades are kept.",
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (pair, flag, revision) = match args {
        [flag, revision] if verb == "find-through-edits" => (None, flag, revision),
        [left, right, flag, revision] if verb != "find-through-edits" => {
            (Some((left, right)), flag, revision)
        }
        _ => {
            return Err(format!(
                "Run liris video describe {verb} for the expected arguments"
            ));
        }
    };
    if flag != "--if-revision" {
        return Err("--if-revision is required".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    if verb == "join-through-edit" {
        let (left, right) = pair.expect("join takes a pair");
        let batch = EditBatch::try_from(vec![
            json!({"op":"join_through_edit","left":left,"right":right}),
        ])
        .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"action":verb,"revision":saved.revision,"kept":left,"removed":right}),
        ));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = if let Some((left, right)) = pair {
        snapshot.document.preview_join_through_edit(left, right)?
    } else {
        snapshot.document.read_through_edits()?
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
