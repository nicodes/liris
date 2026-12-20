use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use liris::{
    ProjectEdit, ProjectError, ProjectFile, Snapshot,
    recordings::{
        RecordingEdit, RecordingRoot,
        transcript::{
            LocalTranscription, MAX_TRANSCRIPT_INPUT, Transcript, transcribe_with_report,
        },
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "preview-transcript",
    "import-transcript",
    "read-transcript",
    "export-transcript",
    "remove-transcript",
    "transcribe-recording",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Read {
        id: String,
    },
    Preview {
        id: String,
        data: Value,
    },
    Import {
        id: String,
        data: Value,
        #[serde(default)]
        replace: bool,
    },
    Remove {
        id: String,
    },
}

pub(crate) fn execute(
    project: &ProjectFile,
    revision: u64,
    operation: Operation,
) -> std::result::Result<Value, ProjectError> {
    let snapshot = guarded(project, Some(revision))?;
    let invalid = ProjectError::InvalidEdit;
    let response = |id: &str, transcript: &Transcript| json!({"revision":revision,"id":id,"transcript":transcript});
    let imported = |id: &str, data: Value| {
        let bytes = serde_json::to_vec(&data).map_err(|error| invalid(error.to_string()))?;
        let source = snapshot.document.recording(id).map_err(invalid)?;
        Transcript::import(source, &bytes).map_err(invalid)
    };
    let edit = match operation {
        Operation::Read { id } => return Ok(response(&id, saved(&snapshot, &id)?)),
        Operation::Preview { id, data } => return Ok(response(&id, &imported(&id, data)?)),
        Operation::Import { id, data, replace } => {
            let transcript = imported(&id, data)?;
            RecordingEdit::SetTranscript {
                id,
                transcript,
                replace,
            }
        }
        Operation::Remove { id } => RecordingEdit::RemoveTranscript(id),
    };
    let snapshot = project.update(Some(revision), ProjectEdit::Recording(edit))?;
    Ok(json!({"revision":snapshot.revision}))
}

fn guarded(
    project: &ProjectFile,
    revision: Option<u64>,
) -> std::result::Result<Snapshot, ProjectError> {
    let snapshot = project.read()?;
    if revision.is_some_and(|expected| snapshot.revision != expected) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    Ok(snapshot)
}

fn saved<'a>(
    snapshot: &'a Snapshot,
    id: &str,
) -> std::result::Result<&'a Transcript, ProjectError> {
    snapshot
        .document
        .recording(id)
        .map_err(ProjectError::InvalidEdit)?
        .transcript
        .as_ref()
        .ok_or_else(|| ProjectError::InvalidEdit("This recording has no transcript".into()))
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (file, edit, behavior, example) = match verb {
        "preview-transcript" => (
            Some("INPUT.json"),
            false,
            "Validate and preview native or Whisper transcript JSON.",
            "interview.json take transcript.json --if-revision 1",
        ),
        "import-transcript" => (
            Some("INPUT.json"),
            true,
            "Associate validated word and segment timestamps with a linked recording.",
            "interview.json take transcript.json --if-revision 1",
        ),
        "read-transcript" => (
            None,
            false,
            "Read the saved timestamped transcript at a project revision.",
            "interview.json take --if-revision 2",
        ),
        "export-transcript" => (
            Some("OUTPUT.json|-"),
            false,
            "Export portable native transcript JSON to a new file or stdout.",
            "interview.json take transcript-native.json --if-revision 2",
        ),
        "remove-transcript" => (
            None,
            true,
            "Remove the recording's transcript in one undoable edit.",
            "interview.json take --if-revision 2",
        ),
        "transcribe-recording" => (
            None,
            true,
            "Run local whisper.cpp on verified recording audio. Fresh results can be adjusted within two seconds of a chunk boundary, with counts in chunk_edge_adjustments. Timestamp control tokens are removed from new results. Automatic text, language and timing are estimates and may omit undecodable speech.",
            r#"interview.json take --if-revision 3 --whisper "$PWD/whisper-cli" --model "$PWD/ggml-tiny.bin" --cache-dir "$PWD/transcript-cache" --media-root recordings"#,
        ),
        _ => return None,
    };
    let mut syntax = format!("liris video {verb} PROJECT ID");
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("id", "recording-id", true),
    ];
    if let Some(file) = file {
        syntax.push(' ');
        syntax.push_str(file);
        arguments.push(argument(
            if verb == "export-transcript" {
                "output"
            } else {
                "input"
            },
            "transcript-json",
            true,
        ));
    }
    syntax.push_str(if edit {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    });
    let mut options = vec![option("if-revision", "nonnegative-integer", edit)];
    if verb == "transcribe-recording" {
        syntax.push_str(" --whisper EXE --model MODEL --cache-dir DIR [--media-root DIR] [--start-us N] [--end-us N]");
        for name in ["whisper", "model", "cache-dir", "media-root"] {
            options.push(option(name, "local-path", name != "media-root"));
        }
        for name in ["start-us", "end-us"] {
            options.push(option(name, "integer-microseconds", false));
        }
    }
    if matches!(verb, "transcribe-recording" | "import-transcript") {
        syntax.push_str(" [--replace]");
        options.push(option("replace", "flag", false));
    }
    Some(
        json!({"verb":verb,"syntax":syntax,"examples":[format!("liris video {verb} {example}")],"arguments":arguments,"options":options,"behavior":behavior,
            "timebase":"Integer microseconds from the recording origin. Start is inclusive and end is exclusive.",
        "format":"Native JSON format 1 stores source SHA-256, duration, audio stream, language, segment and word IDs, and available speaker labels and confidences. Import also accepts Whisper seconds or whisper.cpp millisecond offsets.",
            "limits":{"input_bytes":MAX_TRANSCRIPT_INPUT,"saved_bytes":liris::recordings::transcript::MAX_TRANSCRIPT_BYTES},
        }),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let files = matches!(
        verb,
        "preview-transcript" | "import-transcript" | "export-transcript"
    );
    let count = if files { 3 } else { 2 };
    let [path, id, ..] = args else {
        return Err(invalid());
    };
    if args.len() < count || args[..count].iter().any(|arg| arg.starts_with("--")) {
        return Err(invalid());
    }
    let mut flags = BTreeMap::new();
    let mut replace = false;
    let mut remaining = args[count..].iter().map(String::as_str);
    while let Some(key) = remaining.next() {
        match key {
            "--replace"
                if !replace && matches!(verb, "transcribe-recording" | "import-transcript") =>
            {
                replace = true
            }
            "--if-revision" => {
                if flags
                    .insert(key, remaining.next().ok_or_else(invalid)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            "--whisper" | "--model" | "--cache-dir" | "--media-root" | "--start-us"
            | "--end-us"
                if verb == "transcribe-recording" =>
            {
                if flags
                    .insert(key, remaining.next().ok_or_else(invalid)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    let numeric = |key: &str| {
        flags
            .get(key)
            .map(|value| value.parse::<u64>().map_err(|_| invalid()))
            .transpose()
    };
    let revision = numeric("--if-revision")?;
    let project = ProjectFile::new(path);
    let snapshot = guarded(&project, revision).map_err(|error| error.to_string())?;
    let source = snapshot.document.recording(id)?;
    let mut edge_adjustments = None;
    let edit = match verb {
        "read-transcript" => {
            return Ok(Some(json!({"revision":snapshot.revision,"id":id,
            "transcript":saved(&snapshot, id).map_err(|error| error.to_string())?})));
        }
        "export-transcript" => {
            let transcript = saved(&snapshot, id).map_err(|error| error.to_string())?;
            if args[2] == "-" {
                return Ok(Some(json!(transcript)));
            }
            let bytes = transcript
                .write(Path::new(&args[2]))
                .map_err(|error| error.to_string())?;
            return Ok(Some(
                json!({"revision":snapshot.revision,"output":args[2],"bytes":bytes}),
            ));
        }
        "preview-transcript" | "import-transcript" => {
            let mut bytes = Vec::new();
            if !std::fs::metadata(&args[2])
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err("Choose a local regular JSON transcript file".into());
            }
            let file = File::open(&args[2]).map_err(|error| error.to_string())?;
            if !file
                .metadata()
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err("Choose a local regular JSON transcript file".into());
            }
            file.take(MAX_TRANSCRIPT_INPUT as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            let transcript = Transcript::import(source, &bytes)?;
            if verb == "preview-transcript" {
                return Ok(Some(
                    json!({"revision":snapshot.revision,"id":id,"transcript":transcript}),
                ));
            }
            RecordingEdit::SetTranscript {
                id: id.clone(),
                transcript,
                replace,
            }
        }
        "transcribe-recording" => {
            if revision.is_none() || source.transcript.is_some() && !replace {
                return Err(
                    "Transcription requires --if-revision and --replace when a transcript exists"
                        .into(),
                );
            }
            let path = |key| flags.get(key).map(PathBuf::from).ok_or_else(invalid);
            let root = match flags.get("--media-root") {
                Some(path) => RecordingRoot::new(Path::new(path)),
                None => RecordingRoot::from_env(),
            }?;
            let (transcript, adjustments) = transcribe_with_report(
                &root,
                source,
                &LocalTranscription {
                    executable: path("--whisper")?,
                    model: path("--model")?,
                    cache: path("--cache-dir")?,
                    start_us: numeric("--start-us")?.unwrap_or(0),
                    end_us: numeric("--end-us")?,
                },
            )?;
            if !adjustments.is_empty() {
                edge_adjustments = Some(adjustments);
            }
            RecordingEdit::SetTranscript {
                id: id.clone(),
                transcript,
                replace,
            }
        }
        "remove-transcript" => RecordingEdit::RemoveTranscript(id.clone()),
        _ => unreachable!(),
    };
    if revision.is_none() {
        return Err("Changing a transcript requires --if-revision".into());
    }
    let snapshot = project
        .update(revision, ProjectEdit::Recording(edit))
        .map_err(|error| error.to_string())?;
    let mut report = json!({"revision":snapshot.revision,"id":id});
    if let Some(adjustments) = edge_adjustments {
        report["chunk_edge_adjustments"] = json!(adjustments);
    }
    Ok(Some(report))
}
