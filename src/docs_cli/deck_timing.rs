use std::io::{self, Read};

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, SlideTimingEdit};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const PREVIEW: &str = "preview-slide-timing";
const EDIT: &str = "edit-slide-timing";
pub(crate) const VERBS: &[&str] = &[PREVIEW, EDIT];
pub(crate) const MAX_BODY: usize = 8192;

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb, "syntax":format!("liris docs {verb} PROJECT --spec JSON|- --if-revision N"),
        "arguments":[argument("file","project-file",true)],
        "options":[option("spec","slide-timing-json-or-stdin",true),option("if-revision","nonnegative-integer",true)],
        "examples":[
            format!("liris docs {verb} deck.json --spec '{{\"slide\":\"opening\",\"action\":{{\"kind\":\"copy\",\"source\":\"chart\",\"targets\":[\"caption\"]}}}}' --if-revision 5"),
            format!("liris docs {verb} deck.json --spec '{{\"slide\":\"opening\",\"action\":{{\"kind\":\"clear\"}}}}' --if-revision 5")
        ],
        "scope":{
            "copy":"Copy effect kinds, order, durations, delays and start modes to up to 16 objects on the same slide. Existing contiguous destination effects are replaced in place. Fresh destinations append in request order.",
            "guards":"Protect click groups and scheduled playback times of all source and unselected effects. Refuse interleaved target effects and source segments anchored in other objects. Relative starts require an existing destination that keeps its trigger time.",
            "clear":"Remove all object effects on this slide. Keep its artwork, transition, media and other slides.",
            "limits":{"effects_per_slide":32,"targets":16}
        }
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, spec_flag, spec, revision_flag, revision] = args else {
        return Err(format!(
            "Expected liris docs {verb} PROJECT --spec JSON|- --if-revision N"
        ));
    };
    if spec_flag != "--spec" || revision_flag != "--if-revision" {
        return Err(format!(
            "Supply --spec and --if-revision. Run liris docs describe {verb}"
        ));
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Invalid slide timing revision")?;
    let mut stdin = Vec::new();
    let bytes = if spec == "-" {
        io::stdin()
            .lock()
            .take(MAX_BODY as u64 + 1)
            .read_to_end(&mut stdin)
            .map_err(|error| error.to_string())?;
        stdin.as_slice()
    } else {
        spec.as_bytes()
    };
    if bytes.len() > MAX_BODY {
        return Err("Slide timing options exceed 8 KiB".into());
    }
    let request: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let edit: SlideTimingEdit =
        serde_json::from_value(request.clone()).map_err(|error| error.to_string())?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut plan = snapshot.document.preview_slide_timing(&edit)?;
    plan["revision"] = json!(revision);
    if verb == EDIT {
        let change = json!({"op":"edit_slide_timing","edit":request});
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        plan["revision"] = json!(saved.revision);
    }
    Ok(Some(plan))
}
