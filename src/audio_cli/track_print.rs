use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-track-print", "print-track"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT SOURCE_TRACK NEW_TRACK NEW_CLIP --name NAME [--tail-samples N] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("source","saved-audio-track-id",true),
            argument("track","new-track-id",true),argument("clip","new-clip-id",true)],
        "options":[option("name","track-name",true),option("tail-samples","sample-frames",false),
            option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} session.json audio-1 wet-dialogue wet-take --name 'Wet dialogue' --if-revision 5")],
        "behavior":"Prints the whole audible source track after built-in strip processing into stereo Float32. New output and post-fader sends use the saved routes. The original is muted and retains its source clips and strip.",
        "scope":"Tail defaults to exact finite rack, filter and echo history. Shorter tails, pre-fader sends, connected sidechains, active rectifier and linked or Video timelines are refused."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, source, track, clip, flags @ ..] = args else {
        return Err("Provide project, source track, new track and new clip".into());
    };
    let mut fields = std::collections::BTreeMap::new();
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        if fields.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Track print options require values".into());
    }
    let name = fields.remove("--name").ok_or("Specify --name")?;
    let revision: u64 = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision")?
        .parse()
        .map_err(|_| "Invalid revision")?;
    let tail_samples = fields
        .remove("--tail-samples")
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "Invalid tail sample count")?;
    if let Some((name, _)) = fields.first_key_value() {
        return Err(format!("Unexpected track print option {name}"));
    }
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|err| err.to_string())?;
    if snapshot.revision != revision {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = json!({
        "op":"print_audio_track","source":source,"track":track,"clip":clip,"name":name,"tail_samples":tail_samples,
    });
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "print-track" {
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
