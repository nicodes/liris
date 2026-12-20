use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-title-keys", "set-title-key", "remove-title-key"];

pub(crate) fn help() -> Value {
    json!({
        "behavior":"An editable point text layer with a Video span can hold replacement text from a zero-based frame. The base text appears before the first key. The title's saved font, styling and transforms apply to every value.",
        "timing":"Move shifts the keys with the title. Trim keeps keys and can start inside a prior hold. Set or replace keys inside the visible span. Remove any saved key.",
        "storage":"Up to 64 keys per title within the shared text layout and project outline budgets. Clear span and Outline Text require removing the keys first.",
        "exchange":"Native projects retain editable keys. Video render and frames-mode Lottie render their held outlines. Editable vector Lottie, OTIO and FCPXML do not support these animated titles."
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (flags, example) = match verb {
        "read-title-keys" => ("[--frame FRAME]", "--frame 10"),
        "set-title-key" => (
            "--frame FRAME --text TEXT",
            "--frame 10 --text 'North pier'",
        ),
        "remove-title-key" => ("--frame FRAME", "--frame 10"),
        _ => return None,
    };
    let mut options = vec![
        option("frame", "zero-based-frame", verb != "read-title-keys"),
        option("if-revision", "nonnegative-integer", true),
    ];
    if verb == "set-title-key" {
        options.push(option("text", "editable-title-text", true));
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT ID {flags} --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("id","layer-id-or-@selection",true)],
        "options":options,"requires_revision":true,"title_keys":help(),
        "examples":[format!("liris video {verb} edit.json title {example} --if-revision 4")],
        "batch_example":[{"op":"set_title_key","id":"title","frame":10,"text":"North pier"}]
    }))
}

pub(crate) fn run(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
    revision: Option<u64>,
) -> Result<Option<Value>> {
    let revision = revision.ok_or("title key commands require --if-revision N")?;
    let [id, flags @ ..] = args else {
        return Err("provide a title layer ID".into());
    };
    let mut frame = None;
    let mut text = None;
    let pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("title key options require values".into());
    }
    for pair in pairs {
        match pair[0].as_str() {
            "--frame" if frame.is_none() => frame = Some(super::frame_number(&pair[1])?),
            "--text" if text.is_none() && verb == "set-title-key" => text = Some(&pair[1]),
            flag => return Err(format!("unknown or repeated title key option {flag:?}")),
        }
    }
    let snapshot = if verb == "read-title-keys" {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        snapshot
    } else {
        let frame = frame.ok_or("specify --frame FRAME")?;
        let change = match verb {
            "set-title-key" => json!({"op":"set_title_key","id":id,"frame":frame,
                "text":text.ok_or("specify --text TEXT")?}),
            "remove-title-key" => json!({"op":"remove_title_key","id":id,"frame":frame}),
            _ => unreachable!("known title key command"),
        };
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    };
    let mut report = snapshot.document.read_title_keys(id, frame)?;
    report["revision"] = json!(snapshot.revision);
    Ok(Some(report))
}
