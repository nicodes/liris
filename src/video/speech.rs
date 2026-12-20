use std::path::Path;

use crate::{Result, argument, option};
use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    episode::{SpeechSearch, SpeechSelection, WordTimingQuery},
    recordings::{RecordingEdit, transcript::WordId},
};
use serde::Deserialize;
use serde_json::{Value, json};

mod segment;
mod timing;

pub(crate) const VERBS: &[&str] = &[
    "search-speech",
    timing::VERB,
    "preview-speech-range",
    "correct-transcript-word",
    "read-transcript-segment",
    "preview-transcript-segment-correction",
    "correct-transcript-segment",
];
pub(crate) const MAX_BODY: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Timing { query: WordTimingQuery },
    Search { search: SpeechSearch },
    Preview { preview: Preview },
    Correct { correction: Correction },
    ReadSegment { segment: segment::Read },
    PreviewSegment { correction: segment::Request },
    CorrectSegment { apply: segment::Apply },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preview {
    selection: SpeechSelection,
    #[serde(default)]
    media: Option<MediaPosition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MediaPosition {
    Before,
    Start,
    End,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Correction {
    recording: String,
    word: WordId,
    text: String,
    segment_text: Option<String>,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if verb == timing::VERB {
        return Some(timing::describe());
    }
    let (behavior, spec) = match verb {
        "search-speech" => (
            "Find exact normalized transcript phrases and timestamp gaps for comparison.",
            r#"{"phrase":"check the microphone","minimum_pause_us":1000000}"#,
        ),
        "preview-speech-range" => (
            "Resolve inclusive word IDs or one segment ID to a half-open media range and optionally preview a nearby frame and audio excerpt.",
            r#"{"selection":{"recording":"take","first_word":1,"last_word":3},"media":"start"}"#,
        ),
        "correct-transcript-word" => (
            "Correct text while preserving word IDs, source time and the saved episode.",
            r#"{"recording":"take","word":2,"text":"microphone"}"#,
        ),
        "read-transcript-segment" => (
            "Read one saved segment and up to 128 of its words.",
            r#"{"recording":"take","segment":1}"#,
        ),
        "preview-transcript-segment-correction" => (
            "Review explicit source microsecond and text changes with regenerated caption and graphic differences. Omitted fields are preserved.",
            r#"{"recording":"take","patch":{"segment":1,"end_us":1800000,"words":[{"id":2,"end_us":1750000}]}}"#,
        ),
        "correct-transcript-segment" => (
            "Apply the reviewed segment change with its review digest and revision. Existing cuts remain fixed.",
            "",
        ),

        _ => return None,
    };
    let mut options = vec![
        option("spec", "json", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    let root = if verb == "preview-speech-range" {
        options.push(option(
            "media-root",
            "local-directory (defaults to LIRIS_MEDIA_ROOT)",
            false,
        ));
        " [--media-root DIR]"
    } else {
        ""
    };
    let example = if verb == "correct-transcript-segment" {
        r#"spec='{"recording":"take","patch":{"segment":1,"end_us":1800000,"words":[{"id":2,"end_us":1750000}]}}'
preview=$(liris video preview-transcript-segment-correction episode.json --spec "$spec" --if-revision 4) &&
apply=$(printf '%s' "$preview" | python3 -c 'import json,sys; print(json.dumps(dict(correction=json.loads(sys.argv[1]),review=json.load(sys.stdin)["review"])))' "$spec") &&
liris video correct-transcript-segment episode.json --spec "$apply" --if-revision 4"#.to_owned()
    } else {
        format!("liris video {verb} episode.json --spec '{spec}' --if-revision 4")
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris video {verb} PROJECT --spec JSON --if-revision N{root}"),
            "behavior":behavior,"arguments":[argument("project","project-file",true)],"options":options,
            "examples":[example],
            "episode":"Use edit-episode-choice stage_speech or trim_speech with the same selection. Existing choices can be reordered or rejected before applying the draft.",
        }),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == timing::VERB {
        return timing::run(args);
    }
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut spec = None;
    let mut revision = None;
    let mut root = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--spec" if spec.is_none() && pair[1].len() <= MAX_BODY => {
                spec = Some(pair[1].as_str())
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| invalid())?)
            }
            "--media-root" if root.is_none() && verb == "preview-speech-range" => {
                root = Some(Path::new(&pair[1]))
            }
            _ => return Err(invalid()),
        }
    }
    let data: Value =
        serde_json::from_str(spec.ok_or_else(invalid)?).map_err(|error| error.to_string())?;
    let payload = match verb {
        "search-speech" => json!({"action":"search","search":data}),
        "preview-speech-range" => json!({"action":"preview","preview":data}),
        "correct-transcript-word" => json!({"action":"correct","correction":data}),
        "read-transcript-segment" => json!({"action":"read_segment","segment":data}),
        "preview-transcript-segment-correction" => {
            json!({"action":"preview_segment","correction":data})
        }
        "correct-transcript-segment" => json!({"action":"correct_segment","apply":data}),
        _ => return Err(invalid()),
    };
    let request = serde_json::from_value(payload).map_err(|error| error.to_string())?;
    execute(
        &ProjectFile::new(path),
        revision.ok_or_else(invalid)?,
        request,
        root,
        &mut || false,
    )
    .map(Some)
    .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    project: &ProjectFile,
    revision: u64,
    request: Request,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let snapshot = project.read()?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    match request {
        Request::Timing { query } => {
            let report = snapshot
                .document
                .check_word_timing(&query)
                .map_err(ProjectError::InvalidEdit)?;
            Ok(json!({"revision":revision,"timing":report}))
        }

        Request::ReadSegment { segment: request } => {
            segment::read(&snapshot.document, revision, request)
        }
        Request::PreviewSegment { correction } => {
            segment::preview(&snapshot.document, revision, &correction)
        }
        Request::CorrectSegment { apply } => {
            segment::apply(project, &snapshot.document, revision, apply)
        }
        Request::Search { search } => {
            let result = snapshot.document.search_speech(&search).map_err(invalid)?;
            Ok(json!({"revision":revision,"results":result}))
        }
        Request::Preview { preview } => {
            let proof = snapshot
                .document
                .speech_range(&preview.selection)
                .map_err(invalid)?;
            let media = preview
                .media
                .map(|position| {
                    let start = match position {
                        MediaPosition::Before => proof.source.start_us.saturating_sub(250_000),
                        MediaPosition::Start => proof.source.start_us,
                        MediaPosition::End => proof
                            .source
                            .end_us
                            .saturating_sub(250_000)
                            .max(proof.source.start_us),
                    };
                    super::recording_preview::speech(
                        project,
                        revision,
                        &proof.source,
                        start,
                        root,
                        cancelled,
                    )
                })
                .transpose()?;
            Ok(json!({"revision":revision,"proof":proof,"media":media}))
        }
        Request::Correct { correction } => {
            let edit = RecordingEdit::CorrectTranscriptWord {
                id: correction.recording,
                word: correction.word,
                text: correction.text,
                segment_text: correction.segment_text,
            };
            let saved = project.update(Some(revision), ProjectEdit::Recording(edit))?;
            Ok(json!({"revision":saved.revision,"word":correction.word}))
        }
    }
}
