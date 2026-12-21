use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, VideoKeyReverse};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-reverse-keys", "reverse-keys"];

pub(crate) fn help() -> Value {
    json!({
        "preview":"POST [PROJECT_PREFIX]/preview-edit with revision and change",
        "apply":"POST [PROJECT_PREFIX]/apply with revision and one change",
        "example":{"op":"reverse_video_keys","id":"badge","keys":[{"frame":2,"property":"x"},{"frame":5,"property":"x"},{"frame":11,"property":"x"}]},
        "behavior":"Mirror each selected property's saved key times around its own first and last selected frames. Reverse the selected segments' easing, including position points and handles. Other properties and easing outside the selected segments remain in place.",
        "scope":"Select two or more contiguous scalar keys per channel, up to 512 selections on one top-level layer. Interior same-channel keys, holds, shape keys, overlapping motion paths, controllers and expressions are refused.",
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    VERBS.contains(&verb).then(||json!({
        "verb":verb,"syntax":format!("liris video {verb} FILE LAYER --keys JSON --if-revision N"),
        "arguments":[argument("file","project-file",true),argument("layer","editable-layer-id",true)],
        "options":[option("keys","frame-and-property-object-array",true),option("if-revision","nonnegative-integer",true)],
        "examples":[format!(r#"liris video {verb} motion.json badge --keys '[{{"frame":2,"property":"x"}},{{"frame":5,"property":"x"}},{{"frame":11,"property":"x"}}]' --if-revision 4"#)],
        "requires_revision":true,"read_only":verb=="preview-reverse-keys","key_reversal":help(),
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [id, key_flag, keys, revision_flag, revision] = args else {
        return Err(format!(
            "Run liris video describe {verb} for the expected arguments"
        ));
    };
    if key_flag != "--keys" || revision_flag != "--if-revision" {
        return Err("Supply --keys JSON followed by --if-revision N".into());
    }
    if keys.len() > 64 * 1024 {
        return Err("Key selection exceeds 64 KiB".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let keys = serde_json::from_str::<Value>(keys)
        .map_err(|error| format!("Invalid key selection: {error}"))?;
    let mut change = json!({"id":id,"keys":keys});
    let selection: VideoKeyReverse = serde_json::from_value(change.clone())
        .map_err(|error| format!("Invalid key selection: {error}"))?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let plan = snapshot.document.preview_video_key_reverse(&selection)?;
    if verb == "preview-reverse-keys" {
        return Ok(Some(json!({"revision":revision,"plan":plan})));
    }
    change["op"] = json!("reverse_video_keys");
    let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"action":verb,"revision":saved.revision,"plan":plan}),
    ))
}
