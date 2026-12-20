use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, waveform_sync::SyncRequest};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-waveform-sync", "apply-waveform-sync"];

pub(crate) fn describe(verb: &str) -> Value {
    let apply = verb == "apply-waveform-sync";
    let approval = if apply { " --at REVIEWED_SAMPLE" } else { "" };
    let mut options = vec![
        option("reference", "reference-audio-clip-id", true),
        option("from", "first-candidate-target-start", true),
        option("to", "exclusive-candidate-target-start", true),
        option("anchor", "offset-in-trimmed-target", false),
        option("length", "comparison-samples", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    if apply {
        options.push(option("at", "reviewed-target-start-sample", true));
    }
    json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT TARGET --reference ID --from SAMPLE --to SAMPLE [--anchor SAMPLE] --length SAMPLES{approval} --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("target","target-audio-clip-id",true)],
        "options":options,
        "examples":[format!("liris audio {verb} session.json recorder --reference scratch --from 10000 --to 28000 --length 12000{} --if-revision 3", if apply {" --at 20037"} else {""})],
        "behavior":"Compares trimmed source samples at the project rate. The search bounds are absolute candidate starts for the entire recorder clip. Anchor is the comparison offset inside the trimmed recorder, default zero. Apply requires the proposed start and the same saved revision and moves only that clip.",
        "limits":"Search 2 ms to 4 seconds of candidate starts with a 1/8 to 2 second comparison. Positive normalized waveform correlation of at least 0.80 and at least 0.06 above a distinct runner-up are required. Stereo is averaged to mono. Silent, repeated, weak or inverted signals and locked, linked or retimed targets are refused. The reference may remain linked to picture. Source gain, fades and mixer processing are excluded."
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, target, flags @ ..] = args else {
        return Err("Specify a project and a target Audio clip ID".into());
    };
    let apply = verb == "apply-waveform-sync";
    let mut fields = super::plugin_bounce::flags(flags)?;
    let reference = fields
        .remove("--reference")
        .ok_or("Specify --reference")?
        .to_owned();
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    let anchor = fields
        .remove("--anchor")
        .map(str::parse::<u32>)
        .transpose()
        .map_err(|_| "--anchor requires a nonnegative sample offset")?
        .unwrap_or(0);
    let mut sample = |name| -> Result<u32> {
        fields
            .remove(name)
            .ok_or_else(|| format!("Specify {name}"))?
            .parse()
            .map_err(|_| format!("{name} requires a nonnegative sample frame"))
    };
    let request = SyncRequest {
        target: target.clone(),
        reference,
        from: sample("--from")?,
        to: sample("--to")?,
        length: sample("--length")?,
        anchor,
    };
    let reviewed = if apply { Some(sample("--at")?) } else { None };
    super::plugin_bounce::no_leftover(fields)?;
    let project = ProjectFile::new(file);
    if let Some(at) = reviewed {
        let batch = EditBatch::try_from(vec![
            json!({"op":"apply_waveform_sync","request":request,"at":at}),
        ])
        .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":saved.revision,"target":target,"reference":request.reference,"start":at}),
        ));
    }
    let saved = project.read().map_err(|error| error.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    let report = saved.document.preview_waveform_sync(&request)?;
    Ok(Some(json!({"revision":revision,"match":report})))
}
