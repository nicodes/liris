use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-repeat-clip", "repeat-clip"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT CLIP --length SAMPLES --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("clip","audio-clip-id",true)],
        "options":[option("length","whole-range-sample-frames",true),option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} session.json cue --length 2400 --if-revision 4")],
        "range":"The range begins at the original clip start. Its length includes the original period. Repeat to the exclusive end, shortening the final piece when needed.",
        "behavior":"New clips share the original WAV, source offset, gain and individual fade curves. Fades that exceed the last piece are clamped independently. The original stays unchanged and an adjacent clip remains intact.",
        "limits":"Refuses same-track overlap, locked clips or tracks, retimed or provenance-bearing sources and linked or Video timelines."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, id, flags @ ..] = args else {
        return Err("Provide a project and Audio clip ID".into());
    };
    let mut length = None;
    let mut revision = None;
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        match pair[0].as_str() {
            "--length" if length.is_none() => {
                length = Some(
                    pair[1]
                        .parse::<u32>()
                        .map_err(|_| "Invalid sample length")?,
                )
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            _ => return Err(format!("Unknown or repeated repeat option {}", pair[0])),
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Clip repeat options require values".into());
    }
    let length = length.ok_or("Specify --length in sample frames")?;
    let revision = revision.ok_or("Specify --if-revision")?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|err| err.to_string())?;
    if snapshot.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = json!({"op":"repeat_audio_clip","id":id,"length":length});
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "repeat-clip" {
        let batch = EditBatch::try_from(vec![change]).map_err(|err| err.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|err| err.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
