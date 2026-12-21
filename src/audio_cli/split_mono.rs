use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-split-mono", "split-track-mono"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT SOURCE_TRACK LEFT_TRACK RIGHT_TRACK [--left-name NAME] [--right-name NAME] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("source","audio-track-id",true),
            argument("left","new-audio-track-id",true),argument("right","new-audio-track-id",true)],
        "options":[option("left-name","track-name",false),option("right-name","track-name",false),option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} session.json audio-1 voice-left voice-right --if-revision 4")],
        "behavior":"Create independently editable mono copies with the exact left and right source samples at the original placements and bit depth. Keeps the stereo track muted, hard-pans the copies, retains clip gain, fades, trims and mute, and duplicates the source gain lane. A source solo moves to both outputs.",
        "limits":"Audio projects with a centered, unlocked stereo source routed directly to master. Muted source tracks, locked or linked clips, BWF and rendered alternates, pan automation, effects, external sends and sidechains are refused. Up to 32 MiB of derived WAV sources in one edit.",
        "batch_example":[{"op":"split_audio_track_mono","source":"audio-1","left":"voice-left","right":"voice-right"}]
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, source, left, right, arguments @ ..] = args else {
        return Err("Provide project, source Audio track ID and two new Audio track IDs".into());
    };
    let mut flags = super::plugin_bounce::flags(arguments)?;
    let revision = super::plugin_bounce::required(&mut flags, "--if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid project revision")?;
    let left_name = flags.remove("--left-name");
    let right_name = flags.remove("--right-name");
    super::plugin_bounce::no_leftover(flags)?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = json!({"op":"split_audio_track_mono","source":source,"left":left,"right":right,
        "left_name":left_name,"right_name":right_name});
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "split-track-mono" {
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
