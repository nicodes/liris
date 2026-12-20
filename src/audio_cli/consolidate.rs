use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, consolidate::ConsolidateClips};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-consolidate-clips", "consolidate-clips"];

pub(crate) fn describe(verb: &str) -> Value {
    json!({
        "verb": verb,
        "syntax": format!("liris audio {verb} PROJECT ID --track TRACK --from SAMPLE --to SAMPLE [--allow-float32-rounding true] --if-revision N"),
        "arguments": [argument("project", "project-file", true), argument("id", "new-clip-id", true)],
        "options": [option("track", "track-id", true), option("from", "sample-frame", true),
            option("to", "exclusive-sample-frame", true), option("allow-float32-rounding","boolean",false), option("if-revision","nonnegative-integer",true)],
        "examples": [format!("liris audio {verb} session.json consolidated --track audio-1 --from 0 --to 3840 --if-revision 4")],
        "tracks": "Use strip-silence-tracks to read stable track IDs and sample extents.",
        "behavior": "Create one editable float32 clip on the same track, including gaps and clip gain and fades. Track and master processing stay live, and Undo restores the source clips. Preview returns the surviving source offsets and fade phases without saving.",
        "limits": "Same-channel unmuted PCM clips on one unlocked Audio track, up to 16 MiB normalized WAV. Video timelines and linked or provenance-bearing clips are refused. Cuts through retained fades require unchanged mixer input by default. Explicit float32 rounding permits at most 0.000001 full scale error at mixer input. Preview reports the measured peak. Retained source samples and fade phases stay exact. Trim, split, repeat, strip silence and linking to picture require replacing or clearing the retained fade fragment first."
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, id, flags @ ..] = args else {
        return Err("consolidate-clips requires a project filename and a new clip ID".into());
    };
    let mut fields = BTreeMap::new();
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        if fields.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Consolidation options require values".into());
    }
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let track = fields.remove("--track").ok_or("Specify --track")?;
    let mut read_sample = |name| -> Result<u32> {
        fields
            .remove(name)
            .ok_or_else(|| format!("Specify {name}"))?
            .parse()
            .map_err(|_| format!("{name} requires an integer sample frame"))
    };
    let start = read_sample("--from")?;
    let end = read_sample("--to")?;
    let allow_float32_rounding = fields
        .remove("--allow-float32-rounding")
        .map(str::parse::<bool>)
        .transpose()
        .map_err(|_| "--allow-float32-rounding requires true or false")?
        .unwrap_or(false);
    if let Some((name, _)) = fields.first_key_value() {
        return Err(format!("Unexpected consolidation option {name}"));
    }
    let file = ProjectFile::new(project);
    if verb == "preview-consolidate-clips" {
        let saved = file.read().map_err(|error| error.to_string())?;
        if saved.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: saved.revision,
            }
            .to_string());
        }
        let edit = ConsolidateClips::new(
            track.to_owned(),
            id.clone(),
            start,
            end,
            allow_float32_rounding,
        );
        let plan = saved.document.preview_consolidate_clips(&edit)?;
        return Ok(Some(json!({"revision":revision,"plan":plan})));
    }
    let batch = EditBatch::try_from(vec![
        json!({"op":"consolidate_clips","id":id,"track":track,"start":start,"end":end,"allow_float32_rounding":allow_float32_rounding}),
    ])
    .map_err(|error| error.to_string())?;
    let saved = file
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"id":id,"track":track,"start":start,"end":end,"allow_float32_rounding":allow_float32_rounding}),
    ))
}
