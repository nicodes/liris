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
            ALIGNMENT_MAX_WINDOW_US, ALIGNMENT_PRESETS, LocalAlignmentPreview, LocalTranscription,
            MAX_TRANSCRIPT_INPUT, RETRY_EXTRA_SECONDS, RETRY_MAX_DEPTH, RETRY_MAX_SPLITS,
            RETRY_MIN_WINDOW_US, RETRY_RAW_TIMESTAMP_LIMIT_US, Transcript, preview_alignment,
            transcribe_retry_overhang, transcribe_with_report,
        },
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

mod review;
use review::SpeakerName;

pub(crate) const VERBS: &[&str] = &[
    "preview-transcript",
    "import-transcript",
    "read-transcript",
    "export-transcript",
    "remove-transcript",
    "transcribe-recording",
    "preview-transcript-alignment",
    "search-transcript",
    "list-transcript-speakers",
    "preview-transcript-speaker",
    "rename-transcript-speaker",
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
    Search {
        id: String,
        query: String,
        #[serde(default)]
        offset: usize,
        limit: usize,
    },
    Speakers {
        id: String,
    },
    PreviewSpeaker {
        id: String,
        speaker: String,
        name: SpeakerName,
    },
    RenameSpeaker {
        id: String,
        speaker: String,
        name: SpeakerName,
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
        Operation::Read { id } => return read_transcript(&snapshot, &id),
        Operation::Search {
            id,
            query,
            offset,
            limit,
        } => {
            let report = snapshot
                .document
                .recording(&id)
                .map_err(invalid)?
                .search_transcript(&query, offset, limit)
                .map_err(invalid)?;
            return Ok(json!({"revision":revision,"id":id,"report":report}));
        }
        Operation::Speakers { id } => {
            let speakers = snapshot
                .document
                .recording(&id)
                .map_err(invalid)?
                .transcript_speakers()
                .map_err(invalid)?;
            return Ok(json!({"revision":revision,"id":id,"speakers":speakers}));
        }
        Operation::PreviewSpeaker { id, speaker, name } => {
            let report = snapshot
                .document
                .recording(&id)
                .map_err(invalid)?
                .preview_speaker_name(&speaker, name.as_deref())
                .map_err(invalid)?;
            return Ok(json!({"revision":revision,"id":id,"review":report}));
        }
        Operation::RenameSpeaker { id, speaker, name } => {
            let report = snapshot
                .document
                .recording(&id)
                .map_err(invalid)?
                .preview_speaker_name(&speaker, name.as_deref())
                .map_err(invalid)?;
            let updated = project.update(
                Some(revision),
                ProjectEdit::Recording(RecordingEdit::SetTranscriptSpeaker {
                    id: id.clone(),
                    speaker,
                    name: name.into_option(),
                }),
            )?;
            return Ok(json!({"revision":updated.revision,"id":id,"review":report}));
        }
        Operation::Preview { id, data } => return Ok(response(&id, &imported(&id, data)?)),
        Operation::Import { id, data, replace } => {
            let transcript = imported(&id, data)?;
            let snapshot = project.update(
                Some(revision),
                ProjectEdit::Recording(RecordingEdit::SetTranscript {
                    id: id.clone(),
                    transcript,
                    replace,
                }),
            )?;
            let speakers = snapshot
                .document
                .recording(&id)
                .map_err(invalid)?
                .transcript_speakers()
                .map_err(invalid)?;
            return Ok(json!({"revision":snapshot.revision,"id":id,"speakers":speakers}));
        }
        Operation::Remove { id } => RecordingEdit::RemoveTranscript(id),
    };
    let snapshot = project.update(Some(revision), ProjectEdit::Recording(edit))?;
    Ok(json!({"revision":snapshot.revision}))
}

fn read_transcript(snapshot: &Snapshot, id: &str) -> std::result::Result<Value, ProjectError> {
    let transcript = saved(snapshot, id)?;
    let speakers = snapshot
        .document
        .recording(id)
        .map_err(ProjectError::InvalidEdit)?
        .transcript_speakers()
        .map_err(ProjectError::InvalidEdit)?;
    Ok(json!({"revision":snapshot.revision,"id":id,"transcript":transcript,"speakers":speakers}))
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
    if let Some(help) = review::describe(verb) {
        return Some(help);
    }
    if verb == "preview-transcript-alignment" {
        return Some(json!({
            "verb":verb,
            "syntax":"liris video preview-transcript-alignment PROJECT ID --if-revision N --whisper EXE --model MODEL --dtw-preset PRESET --start-us N --end-us N [--media-root DIR]",
            "arguments":[argument("project","project-file",true),argument("id","recording-id",true)],
            "options":[option("if-revision","nonnegative-integer",true),
                option("whisper","absolute-local-path",true),option("model","absolute-local-path",true),
                option("dtw-preset","whisper-model-preset",true),option("start-us","integer-microseconds",true),
                option("end-us","integer-microseconds",true),option("media-root","local-directory",false)],
            "examples":[r#"liris video preview-transcript-alignment interview.json take --if-revision 3 --whisper "$PWD/whisper-cli" --model "$PWD/ggml-tiny.en.bin" --dtw-preset tiny.en --start-us 60000000 --end-us 85000000 --media-root recordings > alignment-review.json"#],
            "behavior":"Review reported speech timings and optional DTW start estimates from one verified audio window without saving a transcript. CPU decoding uses the chosen preset with flash attention disabled. Text may differ from an ordinary decode.",
            "presets":ALIGNMENT_PRESETS,
            "limits":{"audio_window_us":ALIGNMENT_MAX_WINDOW_US,"engine_json_bytes":MAX_TRANSCRIPT_INPUT},
            "timebase":"Integer microseconds from the recording origin. Start is inclusive and end is exclusive."
        }));
    }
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
            "Read the saved timestamped transcript and speaker summary at a project revision.",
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
        syntax.push_str(" --whisper EXE --model MODEL --cache-dir DIR [--media-root DIR] [--start-us N] [--end-us N] [--retry-overhang]");
        for name in ["whisper", "model", "cache-dir", "media-root"] {
            options.push(option(name, "local-path", name != "media-root"));
        }
        options.push(option("retry-overhang", "flag", false));
        for name in ["start-us", "end-us"] {
            options.push(option(name, "integer-microseconds", false));
        }
    }
    if matches!(verb, "transcribe-recording" | "import-transcript") {
        syntax.push_str(" [--replace]");
        options.push(option("replace", "flag", false));
    }
    let example = format!("liris video {verb} {example}");
    let mut examples = vec![example.clone()];
    if verb == "transcribe-recording" {
        examples.push(format!("{example} --retry-overhang"));
    }
    let mut help = json!({"verb":verb,"syntax":syntax,"examples":examples,"arguments":arguments,"options":options,"behavior":behavior,
        "timebase":"Integer microseconds from the recording origin. Start is inclusive and end is exclusive.",
    "format":"Native JSON format 1 stores source SHA-256, duration, audio stream, language, segment and word IDs, and available speaker labels and confidences. Import also accepts Whisper seconds or whisper.cpp millisecond offsets.",
        "limits":{"input_bytes":MAX_TRANSCRIPT_INPUT,"saved_bytes":liris::recordings::transcript::MAX_TRANSCRIPT_BYTES},
    });
    if verb == "transcribe-recording" {
        help["retry_overhang"] = json!({
            "scope":"Explicit fresh whisper.cpp mode. Valid raw timing overhang can split the window at its midpoint. Remove only a trailing standalone [BLANK_AUDIO] segment with optional >> speaker prefix and matching words or no words. The marker describes engine output rather than confirmed silence.",
            "limits":{"speech_overhang_us":2_000_000,"maximum_depth":RETRY_MAX_DEPTH,
                "maximum_extra_decodes_per_window":2*((1 << RETRY_MAX_DEPTH)-1),
                "maximum_splits_per_request":RETRY_MAX_SPLITS,"extra_process_seconds_per_run":RETRY_EXTRA_SECONDS,
                "minimum_child_us":RETRY_MIN_WINDOW_US,"raw_validation_timestamp_us":RETRY_RAW_TIMESTAMP_LIMIT_US},
            "checkpoints":"Separate recovery cache identity. Completed standard windows, including their recovery diagnostics, are reused only within the same exact mode and request. A failed window is decoded again on resume.",
            "response":"overhang_recovery gives split and removed sentinel counts, full source window ranges, overhangs, and engine-reported sentinel ranges in source microseconds. chunk_edge_adjustments reports bounded normalization on retained leaves."
        });
    }
    Some(help)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if review::VERBS.contains(&verb) {
        return review::run(verb, args).map(Some);
    }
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
    let mut retry_overhang = false;
    let mut remaining = args[count..].iter().map(String::as_str);
    while let Some(key) = remaining.next() {
        match key {
            "--replace"
                if !replace && matches!(verb, "transcribe-recording" | "import-transcript") =>
            {
                replace = true
            }
            "--retry-overhang" if !retry_overhang && verb == "transcribe-recording" => {
                retry_overhang = true
            }
            "--if-revision" => {
                if flags
                    .insert(key, remaining.next().ok_or_else(invalid)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            "--whisper" | "--model" | "--media-root" | "--start-us" | "--end-us"
                if matches!(
                    verb,
                    "transcribe-recording" | "preview-transcript-alignment"
                ) =>
            {
                if flags
                    .insert(key, remaining.next().ok_or_else(invalid)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            "--cache-dir" if verb == "transcribe-recording" => {
                if flags
                    .insert(key, remaining.next().ok_or_else(invalid)?)
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            "--dtw-preset" if verb == "preview-transcript-alignment" => {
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
    let mut recovery = None;
    let edit = match verb {
        "read-transcript" => {
            return read_transcript(&snapshot, id)
                .map(Some)
                .map_err(|error| error.to_string());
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
        "preview-transcript-alignment" => {
            let expected =
                revision.ok_or_else(|| "Alignment preview requires --if-revision".to_owned())?;
            let required = |key| flags.get(key).copied().ok_or_else(invalid);
            let root = match flags.get("--media-root") {
                Some(path) => RecordingRoot::new(Path::new(path)),
                None => RecordingRoot::from_env(),
            }?;
            let mut report = preview_alignment(
                &root,
                source,
                &LocalAlignmentPreview {
                    executable: PathBuf::from(required("--whisper")?),
                    model: PathBuf::from(required("--model")?),
                    dtw_preset: required("--dtw-preset")?.to_owned(),
                    start_us: numeric("--start-us")?.ok_or_else(invalid)?,
                    end_us: numeric("--end-us")?.ok_or_else(invalid)?,
                },
            )?;
            guarded(&project, Some(expected)).map_err(|error| error.to_string())?;
            report["revision"] = json!(expected);
            return Ok(Some(report));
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
            let options = LocalTranscription {
                executable: path("--whisper")?,
                model: path("--model")?,
                cache: path("--cache-dir")?,
                start_us: numeric("--start-us")?.unwrap_or(0),
                end_us: numeric("--end-us")?,
            };
            let (transcript, adjustments) = if retry_overhang {
                let (transcript, adjustments, report) =
                    transcribe_retry_overhang(&root, source, &options)?;
                recovery = Some(report);
                (transcript, adjustments)
            } else {
                transcribe_with_report(&root, source, &options)?
            };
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
    if let Some(recovery) = recovery {
        report["overhang_recovery"] = json!({
            "split_count":recovery.retries.len(),"extra_decodes":recovery.retries.len()*2,
            "removed_sentinel_count":recovery.removed_sentinels.len(),
            "retries":recovery.retries,"removed_sentinels":recovery.removed_sentinels
        });
    }
    Ok(Some(report))
}
