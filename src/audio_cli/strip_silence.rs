use std::collections::BTreeMap;

use liris::{ProjectEdit, ProjectError, ProjectFile, strip_silence::StripSilenceOptions};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "strip-silence-tracks",
    "preview-strip-silence",
    "strip-silence",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let prefix = format!("liris audio {verb}");
    let range = " --track ID [--from SAMPLE --to SAMPLE] [--threshold-db DBFS] [--min-length-ms MS] [--pad-before-ms MS] [--pad-after-ms MS]";
    let is_tracks = verb == "strip-silence-tracks";
    let example = if is_tracks {
        ""
    } else {
        " --track audio-1 --threshold-db -42 --min-length-ms 80"
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if !is_tracks {
        options.extend([
            json!({"name":"--track","type":"track-id","required":true}),
            json!({"name":"--from","type":"sample-frame","required":false,"requires":"--to"}),
            json!({"name":"--to","type":"sample-frame","required":false,"requires":"--from","exclusive":true}),
            json!({"name":"--threshold-db","type":"number","required":false,"minimum":-144,"maximum":0,"default":-48}),
            json!({"name":"--min-length-ms","type":"number","required":false,"minimum":0,"maximum":60000,"default":50}),
            json!({"name":"--pad-before-ms","type":"number","required":false,"minimum":0,"maximum":60000,"default":5}),
            json!({"name":"--pad-after-ms","type":"number","required":false,"minimum":0,"maximum":60000,"default":20}),
        ]);
    }
    Some(json!({
        "verb":verb, "syntax":format!("{prefix} PROJECT{} --if-revision N",if is_tracks { "" } else { range }),
        "examples":[format!("{prefix} session.json{example} --if-revision 1")],
        "arguments":[argument("project", "project-file", true)], "options":options,
        "range":"Integer project sample frames. Start inclusive, end exclusive. With both omitted, use the selected track’s clip extent.",
        "detector":"Absolute peak of either channel, with clip gain and fades before the mixer. Muted clips have no signal. Join interior quiet gaps shorter than the minimum, then round and add padding in samples.",
        "edit":"Retained clips keep their source offsets and timeline positions. Track automation and effects stay in place. Edits that would change retained fade samples or change locked or linked clips are refused. An applied change has one Undo."
    }))
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [verb, project, flags @ ..] = args else {
        return Err("strip silence requires a project filename".into());
    };
    let mut fields = BTreeMap::new();
    let mut pairs = flags.chunks_exact(2);
    for pair in &mut pairs {
        if fields.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated strip silence option {}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("Strip silence options require values".into());
    }
    let revision = fields
        .remove("--if-revision")
        .ok_or("Specify --if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid strip silence revision")?;
    let file = ProjectFile::new(project);
    if verb == "strip-silence" {
        let options = options(fields)?;
        let saved = file
            .update(Some(revision), ProjectEdit::StripSilence(options))
            .map_err(|err| err.to_string())?;
        return Ok(Some(
            json!({"revision":saved.revision,"changed":revision!=saved.revision}),
        ));
    }

    let saved = file.read().map_err(|err| err.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    let report = if verb == "strip-silence-tracks" {
        if !fields.is_empty() {
            return Err("Unexpected option for strip-silence-tracks".into());
        }
        let mut report = saved.document.strip_silence_tracks()?;
        report["revision"] = json!(revision);
        report
    } else {
        let options = options(fields)?;
        json!({"revision":revision,"options":options,"plan":saved.document.preview_strip_silence(&options)?})
    };
    Ok(Some(report))
}

fn options(fields: BTreeMap<&str, &str>) -> Result<StripSilenceOptions> {
    let mut options = json!({});
    for (name, value) in fields {
        let (key, value) = match name {
            "--track" => ("track", json!(value)),
            "--from" | "--to" => (
                if name == "--from" { "start" } else { "end" },
                json!(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("{name} requires an integer sample frame"))?
                ),
            ),
            "--threshold-db" | "--min-length-ms" | "--pad-before-ms" | "--pad-after-ms" => {
                let key = match name {
                    "--threshold-db" => "threshold_db",
                    "--min-length-ms" => "min_length_ms",
                    "--pad-before-ms" => "pad_before_ms",
                    _ => "pad_after_ms",
                };
                (key, json!(crate::finite_number(value, name)?))
            }
            _ => return Err(format!("Unexpected strip silence option {name}")),
        };
        options[key] = value;
    }
    serde_json::from_value(options).map_err(|err| err.to_string())
}
