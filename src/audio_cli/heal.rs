use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-heal-clip", "heal-clip"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT LEFT RIGHT --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("left","earlier-audio-clip-id",true),
            argument("right","later-audio-clip-id",true)],
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} session.json tone tone-tail --if-revision 4")],
        "behavior":"Remove one separation where two neighboring PCM clips already meet in timeline and source samples. Keeps the earlier clip ID, the embedded source, matching gain and mute and any compatible outer fades. Reports input and merged sample windows with exclusive ends.",
        "track":"Both clips must be on the same saved Audio track. An unmixed standalone session with only the two clips can also heal using its automatic layout. Saved track processing and automation stay on the same route.",
        "refusals":"Protected, picture-linked, retimed, processed-provenance or differently labeled clips, separated source or arrangement windows, and fades at the cut or retained fade fragments.",
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, left, right, revision_flag, revision] = args else {
        return Err(format!(
            "Expected liris audio {verb} PROJECT LEFT RIGHT --if-revision N"
        ));
    };
    if revision_flag != "--if-revision" {
        return Err("Specify --if-revision N".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = json!({"op":"heal_audio_clip","left":left,"right":right});
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "heal-clip" {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
