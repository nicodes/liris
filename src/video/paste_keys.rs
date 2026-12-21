use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, VideoKeyPaste};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-paste-keys", "paste-keys"];

pub(crate) fn help() -> Value {
    json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and change",
        "apply":"POST [PROJECT_PREFIX]/apply with revision and one change",
        "example":{"op":"paste_video_keys","source":"lead","destination":"echo","at":14,
            "keys":[{"frame":2,"property":"x"},{"frame":5,"property":"x"},{"frame":6,"property":"opacity"}]},
        "behavior":"Put the earliest selected source key at the requested absolute frame, preserving relative spacing across properties. Each copied key keeps its authored value and outgoing curve. Exact destination collisions are shown with before and after values. Replacement needs explicit permission. Other keys stay in place, and sampling between them can change as new keys divide the intervals.",
        "scope":"Select 1–512 exact scalar keys on one ordinary top-level layer. The destination may be the same layer and must be unlocked. Pasted keys must land within the timeline and the destination's active range. Grouped layers, shape keys, remapping, motion-path position keys, controlled layers and expressions are outside this workflow.",
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(||json!({
        "verb":verb,
        "syntax":format!("liris video {verb} FILE SOURCE DESTINATION --at FRAME --keys JSON --if-revision N [--replace true]"),
        "arguments":[argument("file","project-file",true),argument("source","source-layer-id-or-@selection",true),argument("destination","destination-layer-id-or-@selection",true)],
        "options":[option("at","zero-based-timeline-frame",true),option("keys","frame-and-property-object-array",true),
            option("if-revision","nonnegative-integer",true),option("replace","true|false",false)],
        "examples":[format!(r#"liris video {verb} motion.json lead echo --at 14 --keys '[{{"frame":2,"property":"x"}},{{"frame":5,"property":"x"}},{{"frame":6,"property":"opacity"}}]' --if-revision 4"#)],
        "requires_revision":true,"read_only":verb=="preview-paste-keys","key_paste":help(),
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [source, destination, flags @ ..] = args else {
        return Err("Choose a source and destination layer".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each paste option".into());
    }
    let mut revision = None;
    let mut at = None;
    let mut keys = None;
    let mut replace = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--at" if at.is_none() => at = Some(super::frame_number(&pair[1])?),
            "--keys" if keys.is_none() && pair[1].len() <= 64 * 1024 => {
                keys = Some(
                    serde_json::from_str::<Value>(&pair[1])
                        .map_err(|error| format!("Invalid key selection: {error}"))?,
                );
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?);
            }
            "--replace" if replace.is_none() => {
                replace = Some(
                    pair[1]
                        .parse::<bool>()
                        .map_err(|_| "--replace requires true or false")?,
                );
            }
            flag => {
                return Err(format!(
                    "Unexpected, repeated, or oversized paste option {flag}"
                ));
            }
        }
    }
    let revision = revision.ok_or("Supply --if-revision N")?;
    let mut change = json!({"source":source,"destination":destination,"at":at.ok_or("Supply --at FRAME")?,
        "keys":keys.ok_or("Supply --keys JSON")?,"replace":replace.unwrap_or(false)});
    let edit: VideoKeyPaste = serde_json::from_value(change.clone())
        .map_err(|error| format!("Invalid pasted key selection: {error}"))?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let plan = snapshot.document.preview_video_key_paste(&edit)?;
    if verb == VERBS[0] {
        return Ok(Some(json!({"revision":revision,"plan":plan})));
    }
    change["op"] = json!("paste_video_keys");
    let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"plan":plan}),
    ))
}
