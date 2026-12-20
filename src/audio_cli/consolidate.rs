use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERB: &str = "consolidate-clips";

pub(crate) fn describe() -> Value {
    json!({
        "verb": VERB,
        "syntax": "liris audio consolidate-clips PROJECT ID --track TRACK --from SAMPLE --to SAMPLE --if-revision N",
        "arguments": [argument("project", "project-file", true), argument("id", "new-clip-id", true)],
        "options": [option("track", "track-id", true), option("from", "sample-frame", true),
            option("to", "exclusive-sample-frame", true), option("if-revision","nonnegative-integer",true)],
        "examples": ["liris audio consolidate-clips session.json consolidated --track audio-1 --from 0 --to 3840 --if-revision 4"],
        "tracks": "Use strip-silence-tracks to read stable track IDs and sample extents.",
        "behavior": "Create one editable float32 clip on the same track, including gaps and clip gain and fades. Track and master processing stay live, and Undo restores the source clips.",
        "limits": "Same-channel unmuted PCM clips on one unlocked Audio track, up to 16 MiB normalized WAV. Video timelines, linked or provenance-bearing clips and cuts through retained fades are refused."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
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
    if let Some((name, _)) = fields.first_key_value() {
        return Err(format!("Unexpected consolidation option {name}"));
    }
    let batch = EditBatch::try_from(vec![
        json!({"op":"consolidate_clips","id":id,"track":track,"start":start,"end":end}),
    ])
    .map_err(|error| error.to_string())?;
    let saved = ProjectFile::new(project)
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"id":id,"track":track,"start":start,"end":end}),
    ))
}
