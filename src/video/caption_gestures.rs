use std::collections::BTreeMap;

use liris::{
    CaptionGesture, CaptionGestureKind, EditBatch, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-caption-gesture", "apply-caption-gesture"];

pub(crate) fn help() -> Value {
    json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and change",
        "apply":"POST [PROJECT_PREFIX]/apply with revision and one change",
        "example":{"op":"edit_caption_gesture","track":"en","cues":["intro","reply"],"action":"move","frames":-4},
        "behavior":"Use signed frame deltas and explicit cue IDs on one track. Moves keep duration and spacing. Trim only the chosen edge and keep at least one frame. Unselected neighbors and timeline boundaries stop the shared delta. A zero applied delta leaves the revision and history unchanged.",
        "units":"Timeline frames, with inclusive starts and exclusive ends.",
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris video {verb} FILE TRACK --cues ID[,ID...] --action move|trim-start|trim-end --frames DELTA --if-revision N"),
        "arguments":[argument("file","project-file",true),argument("track","caption-track-id",true)],
        "options":[option("cues","comma-separated-distinct-cue-ids",true),option("action","move|trim-start|trim-end",true),
          option("frames","signed-frame-delta",true),option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} film.json en --cues intro,reply --action move --frames -4 --if-revision 5")],
        "requires_revision":true,"read_only":verb=="preview-caption-gesture","caption_gesture":help(),
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [track, options @ ..] = args else {
        return Err("Choose a saved caption track".into());
    };
    if !options.len().is_multiple_of(2) {
        return Err("Provide one value for each caption timing option".into());
    }
    let mut flags = BTreeMap::new();
    for pair in options.chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    let action = match flags.remove("--action") {
        Some("move") => CaptionGestureKind::Move,
        Some("trim-start") => CaptionGestureKind::TrimStart,
        Some("trim-end") => CaptionGestureKind::TrimEnd,
        _ => return Err("--action requires move, trim-start or trim-end".into()),
    };
    let ids = flags.remove("--cues").ok_or("--cues is required")?;
    if ids.len() > 128 * 1024 || ids.split(',').any(str::is_empty) {
        return Err("Supply nonempty comma-separated cue IDs within 128 KiB".into());
    }
    let frames = flags
        .remove("--frames")
        .ok_or("--frames is required")?
        .parse::<i32>()
        .map_err(|_| "--frames requires a signed 32-bit integer")?;
    let revision = flags
        .remove("--if-revision")
        .ok_or("--if-revision is required")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    if let Some(flag) = flags.keys().next() {
        return Err(format!("Unexpected option {flag}"));
    }
    let gesture = CaptionGesture {
        track: track.clone(),
        cues: ids.split(',').map(str::to_owned).collect(),
        action,
        frames,
    };
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let plan = snapshot.document.preview_caption_gesture(&gesture)?;
    if verb == "preview-caption-gesture" {
        return Ok(Some(json!({"revision":revision,"plan":plan})));
    }
    let mut change = serde_json::to_value(&gesture).map_err(|error| error.to_string())?;
    change["op"] = json!("edit_caption_gesture");
    let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"changed":plan.applied_frames!=0,"plan":plan}),
    ))
}
