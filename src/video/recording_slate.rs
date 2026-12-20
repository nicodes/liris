use liris::{ProjectError, ProjectFile, recordings::slate::Patch};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-recording-slate",
    "preview-recording-slate",
    "set-recording-slate",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Read {
        id: Option<String>,
        query: Option<String>,
    },
    Preview {
        id: String,
        patch: Patch,
    },
    Apply {
        id: String,
        patch: Patch,
        plan: String,
    },
}

pub(crate) fn help() -> Value {
    json!({
        "scope":"Project-local source logging for linked recordings. Existing Episode choices, applied shots and protected moments look up the same recording ID. A byte-identical relink keeps logging; a replacement uses the destination recording's logging. Clip names, trim, playback, media bytes, embedded metadata and transcript text are independent.",
        "fields":{
            "scene":"Scene code or name","take":"Take identifier","shot":"Shot identifier","camera_angle":"Camera designation",
            "description":"Editorial description","log_note":"Production or review note"
        },
        "patch":"Omit a field to keep it or pass an empty string to clear it. Scene, take, shot and camera angle accept up to 128 UTF-8 bytes each. Description and log note accept up to 1024 bytes each and may include LF line breaks.",
        "lookup":"Use --id for one source or --query for a literal case-insensitive, NFC-equivalent substring match in the source ID and any logging field. Results include each matching recording's slate and saved Episode references, independent of source-file availability.",
        "studio":"POST [PROJECT_PREFIX]/recording-slate?revision=N with action read, preview or apply.",
        "review":"Preview at the saved revision, then set $plan to the returned plan and use the same patch and revision to apply. This creates one Undo step. Empty or unchanged updates leave the project alone."
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, mut options, example) = match verb {
        "read-recording-slate" => (
            "[--id RECORDING] [--query TEXT] [--if-revision N]",
            vec![option("id","recording-id",false),option("query","literal-text",false)],
            "liris video read-recording-slate edit.json --query 'Shore 07'".to_owned(),
        ),
        "preview-recording-slate" => (
            "--id RECORDING --patch JSON --if-revision N",
            vec![option("id","recording-id",true),option("patch","recording-slate-json",true)],
            r#"liris video preview-recording-slate edit.json --id shore --patch '{"scene":"Shore 07","take":"2"}' --if-revision 2"#.to_owned(),
        ),
        "set-recording-slate" => (
            "--id RECORDING --patch JSON --plan SHA256 --if-revision N",
            vec![option("id","recording-id",true),option("patch","recording-slate-json",true),option("plan","hex-sha256",true)],
            r#"liris video set-recording-slate edit.json --id shore --patch '{"scene":"Shore 07","take":"2"}' --plan "$plan" --if-revision 2"#.to_owned(),
        ),
        _ => return None,
    };
    options.push(option(
        "if-revision",
        "nonnegative-integer",
        verb != "read-recording-slate",
    ));
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT {syntax}"),
        "arguments":[argument("project","project-file",true)],"options":options,
        "examples":[example],"recording_slate":help()
    }))
}

pub(crate) fn execute(
    project: &ProjectFile,
    revision: Option<u64>,
    operation: Operation,
) -> std::result::Result<Value, ProjectError> {
    let required = || {
        revision.ok_or_else(|| {
            ProjectError::InvalidEdit(
                "Recording slate preview and apply require a saved revision".into(),
            )
        })
    };
    match operation {
        Operation::Read { id, query } => {
            project.read_recording_slates(revision, id.as_deref(), query.as_deref())
        }
        Operation::Preview { id, patch } => {
            project.preview_recording_slate(required()?, &id, &patch)
        }
        Operation::Apply { id, patch, plan } => {
            let saved = project.edit_recording_slate(required()?, id.clone(), patch, plan)?;
            let source = saved
                .document
                .recording(&id)
                .map_err(ProjectError::InvalidEdit)?;
            Ok(json!({"revision":saved.revision,"id":id,"slate":source.slate}))
        }
    }
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, flags @ ..] = args else {
        return Err("Provide a project file".into());
    };
    let mut options = std::collections::BTreeMap::new();
    let pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Recording slate options require values".into());
    }
    for pair in pairs {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated recording slate option {:?}", pair[0]));
        }
    }
    let revision = options
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Invalid --if-revision")?;
    let id = options.remove("--id").map(str::to_owned);
    let operation = if verb == "read-recording-slate" {
        Operation::Read {
            id,
            query: options.remove("--query").map(str::to_owned),
        }
    } else {
        let id = id.ok_or("Provide --id RECORDING")?;
        let input = options.remove("--patch").ok_or("Provide --patch JSON")?;
        if input.len() > 24 * 1024 {
            return Err("Recording slate patch exceeds its JSON size limit".into());
        }
        let patch = serde_json::from_str(input).map_err(|error| error.to_string())?;
        if verb == "preview-recording-slate" {
            Operation::Preview { id, patch }
        } else {
            let plan = options
                .remove("--plan")
                .ok_or("Provide the preview --plan")?
                .to_owned();
            Operation::Apply { id, patch, plan }
        }
    };
    if !options.is_empty() {
        return Err("Unsupported recording slate option".into());
    }
    execute(&ProjectFile::new(file), revision, operation)
        .map(Some)
        .map_err(|error| error.to_string())
}
