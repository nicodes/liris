use liris::{MIX_AUDITION_MAX_SECONDS, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERB: &str = "audition-mix-range";

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio audition-mix-range PROJECT --from SAMPLE --to SAMPLE --if-revision N [--output json|wav]",
        "arguments":[argument("project","project-file",true)],
        "options":[option("from","inclusive-sample-frame",true),option("to","exclusive-sample-frame",true),
            option("if-revision","nonnegative-integer",true),option("output","json|wav",false)],
        "examples":["liris audio audition-mix-range session.json --from 2400 --to 12000 --if-revision 5",
            "liris audio audition-mix-range session.json --from 2400 --to 12000 --if-revision 5 --output wav > window.wav"],
        "range":"A nonempty range inside the saved Audio mix. WAV output is the identical stereo float32 slice of the saved native bounce, with preceding effect history.",
        "max_seconds":MIX_AUDITION_MAX_SECONDS,
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [path, flags @ ..] = args else {
        return Err("Provide a project and audition range".into());
    };
    let mut start = None;
    let mut end = None;
    let mut revision = None;
    let mut output = None;
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        let value = &pair[1];
        match pair[0].as_str() {
            "--from" if start.is_none() => {
                start = Some(value.parse::<u32>().map_err(|_| "Invalid first sample")?)
            }
            "--to" if end.is_none() => {
                end = Some(value.parse::<u32>().map_err(|_| "Invalid end sample")?)
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--output" if output.is_none() && matches!(value.as_str(), "json" | "wav") => {
                output = Some(value.as_str())
            }
            _ => return Err(format!("Invalid or repeated audition option {}", pair[0])),
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Audition options require values".into());
    }
    let start = start.ok_or("Specify --from")?;
    let end = end.ok_or("Specify --to")?;
    let revision = revision.ok_or("Specify --if-revision")?;
    let project = ProjectFile::new(path);
    let pinned = || {
        let snapshot = project.read().map_err(|err| err.to_string())?;
        if snapshot.revision != revision {
            return Err(liris::ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        Ok(snapshot)
    };
    let snapshot = pinned()?;
    if output == Some("wav") {
        let bytes = snapshot
            .document
            .render_mix_audition(start, end, || false)?;
        pinned()?;
        write_binary_stdout(&bytes)
    } else {
        let mut result = json!(snapshot.document.mix_audition_range(start, end)?);
        result["revision"] = json!(revision);
        Ok(Some(result))
    }
}
