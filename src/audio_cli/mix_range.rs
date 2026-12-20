use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "preview-mix-range",
    "write-mix-range",
    "preview-mix-thinning",
    "thin-mix-automation",
];

fn thinning(verb: &str) -> bool {
    matches!(verb, "preview-mix-thinning" | "thin-mix-automation")
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if thinning(verb) {
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris audio {verb} PROJECT --track TRACK --lane gain|pan --start SAMPLE --end SAMPLE --tolerance NUMBER --if-revision N"),
            "arguments":[argument("project","project-file",true)],
            "options":[option("track","mixer-track-id",true),option("lane","gain|pan",true),
                option("start","inclusive-absolute-sample",true),option("end","exclusive-absolute-sample",true),
                option("tolerance","nonnegative-number-in-lane-units",true),option("if-revision","nonnegative-integer",true)],
            "examples":[format!("liris audio {verb} session.json --track audio:audio-1 --lane gain --start 0 --end 481 --tolerance 0.02 --if-revision 4")],
            "behavior":"Thins interior keys in one saved automation lane, retaining its first and last selected key, every outside sample and all range holds. Reports original and resulting point counts and maximum per-sample error versus the saved lane.",
            "limits":"Tolerance is in dB (0–180) or balance units (0–2). A zero tolerance requires exact computed samples. Locked Audio tracks and Video projects are refused."
        }));
    }
    VERBS.contains(&verb).then(|| json!({
        "verb":verb,
        "syntax":format!("liris audio {verb} PROJECT TRACK --lane gain|pan --from SAMPLE --to SAMPLE --value NUMBER --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("track","mixer-track-id",true)],
        "options":[option("lane","gain|pan",true),option("from","inclusive-absolute-sample",true),
            option("to","exclusive-absolute-sample",true),option("value","finite-number",true),
            option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris audio {verb} session.json audio:audio-1 --lane gain --from 120 --to 400 --value -6 --if-revision 4")],
        "behavior":"Writes one constant value across an exact absolute sample interval. Underlying keys and interpolation are retained, and values outside the interval stay exactly as before. Later overlapping holds supersede only the intersecting samples.",
        "limits":"Gain is in dB from -144 to 36. Pan is from -1 to 1. Up to 128 saved ranges per lane. Locked Audio tracks, Video projects and a pan change requiring regrouping of mixed mono/stereo source clips are refused."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let thin = thinning(verb);
    let [file, rest @ ..] = args else {
        return Err("Provide a project file".into());
    };
    let (track, flags) = if thin {
        (None, rest)
    } else {
        let [track, flags @ ..] = rest else {
            return Err("Provide a mixer track ID".into());
        };
        (Some(track.as_str()), flags)
    };
    let mut fields = super::plugin_bounce::flags(flags)?;
    let mut required = |name| fields.remove(name).ok_or_else(|| format!("Specify {name}"));
    let track = match track {
        Some(track) => track,
        None => required("--track")?,
    };
    let lane = required("--lane")?;
    let start = required(if thin { "--start" } else { "--from" })?
        .parse::<u32>()
        .map_err(|_| "Invalid first sample")?;
    let end = required(if thin { "--end" } else { "--to" })?
        .parse::<u32>()
        .map_err(|_| "Invalid exclusive end sample")?;
    let field = if thin { "--tolerance" } else { "--value" };
    let value = crate::finite_number(required(field)?, field)?;
    let revision = required("--if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision")?;
    super::plugin_bounce::no_leftover(fields)?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let change = if thin {
        json!({"op":"thin_mix_automation","track":track,"lane":lane,"start":start,"end":end,"tolerance":value})
    } else {
        json!({"op":"write_mix_range","track":track,"lane":lane,"start":start,"end":end,"value":value})
    };
    let mut report = snapshot.document.preview_edit(change.clone())?;
    let revision = if matches!(verb, "write-mix-range" | "thin-mix-automation") {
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
