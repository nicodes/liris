use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-clip-labels", "set-clip-label"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let writing = verb == "set-clip-label";
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let syntax = if writing {
        arguments.extend([
            argument("label", "editorial-slot-id-or-none", true),
            argument("clips", "one-or-more-prefixed-clip-ids", true),
        ]);
        "LABEL|none VIDEO_OR_AUDIO_ID..."
    } else {
        options.extend([
            option("label", "editorial-slot-id-or-none", false),
            option("kind", "video|audio", false),
        ]);
        "[--label LABEL|none] [--kind video|audio]"
    };
    let example = if writing {
        "rose video:cutaway audio:ambience"
    } else {
        "--label rose"
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT {syntax} --if-revision N"),
        "arguments":arguments,"options":options,
        "behavior":"Review or edit editorial timeline labels without changing the source, color grade, sound or clip timing. Timed picture layers and audio clips have independent labels, including linked pairs. Use the stable slot ID even when an active preset shows a custom swatch name.",
        "limits":"Only the current Video timeline. Episode choices, untimed artwork, guides and adjustment layers are outside the label workflow. Set or clear up to 128 unlocked clips as one edit.",
        "examples":[format!("liris video {verb} edit.json {example} --if-revision 4")],
        "batch_example":[{"op":"set_clip_label","clips":["video:cutaway","audio:ambience"],"label":"rose"}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, rest @ ..] = args else {
        return Err("Provide a project file".into());
    };
    let boundary = rest
        .iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(rest.len());
    let (positional, remaining) = rest.split_at(boundary);
    let mut pairs = remaining.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Clip label options require values".into());
    }
    let mut fields = std::collections::BTreeMap::new();
    for pair in &mut pairs {
        if fields.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated clip label option {:?}", pair[0]));
        }
    }
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision N")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let before = project.read().map_err(|error| error.to_string())?;
    if before.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    if verb == "set-clip-label" {
        let [label, clips @ ..] = positional else {
            return Err("Provide a label and one or more clip IDs".into());
        };
        if !fields.is_empty() {
            return Err("Unknown set-clip-label option".into());
        }
        let label = (label != "none").then_some(label);
        let batch = EditBatch::try_from(vec![
            json!({"op":"set_clip_label","clips":clips,"label":label}),
        ])
        .map_err(|error| error.to_string())?;
        let after = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":after.revision,"ids":clips,"label":label}),
        ));
    }
    if !positional.is_empty() {
        return Err("Unknown read-clip-labels argument".into());
    }
    let label = fields.remove("--label");
    let kind = fields.remove("--kind");
    if !fields.is_empty() {
        return Err("Unknown read-clip-labels option".into());
    }
    let mut report = before.document.read_clip_labels(label, kind)?;
    report["revision"] = json!(revision);
    Ok(Some(report))
}
