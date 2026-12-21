use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-mix-transfer", "transfer-mix-automation"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let example = json!({
        "action":"copy","source":"audio:audio-1","lane":"gain","start":1000,"end":2200,
        "destination":"audio:audio-2","at":48000
    });
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT EDIT_JSON|- --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("edit","mixer-range-transfer-json-or-stdin",true)],
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} session.json '{example}' --if-revision 4")],
        "behavior":"Copy or move effective gain or pan automation to an explicit track and absolute sample position, or clear a source range to the current static channel value. The range includes start and excludes end. Preview reports exact resulting segments, edge values and automation collisions. No clipboard is used.",
        "limits":"Audio projects only. Move and clear preserve underlying keys. Overlapping moves within one lane are refused. An occupied target requires replace:true. Locked destinations and locked move or clear sources are refused. A pan edit that would split mono routing differently is refused. DSP with memory can propagate audible changes beyond the edited lane ranges. Plug-in automation is stored separately in offline effect requests.",
        "operations":[example,{"action":"clear","source":"audio:audio-1","lane":"pan","start":0,"end":240}]
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, input, flag, revision] = args else {
        return Err("Provide PROJECT EDIT_JSON|- --if-revision N".into());
    };
    if flag != "--if-revision" {
        return Err("Supply --if-revision N".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    const LIMIT: usize = 8192;
    let loaded;
    let input = if input == "-" {
        loaded = crate::read_source("-", LIMIT, "mixer range transfer")?;
        loaded.as_slice()
    } else {
        if input.len() > LIMIT {
            return Err("Mixer range transfer exceeds 8 KiB".into());
        }
        input.as_bytes()
    };
    let mut change: Value = serde_json::from_slice(input)
        .map_err(|error| format!("Invalid mixer range transfer: {error}"))?;
    let content = change.as_object_mut().ok_or("Provide a JSON edit object")?;
    if content
        .insert("op".into(), json!("transfer_mix_automation"))
        .is_some()
    {
        return Err("Use the transfer fields without an op field".into());
    }
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == "transfer-mix-automation" {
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
