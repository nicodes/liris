use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile, Snapshot,
    episode::{
        EPISODE_SAMPLE_RATE,
        audio::{EpisodeAudioPreview, EpisodeAudioSettings, preview_episode_audio},
    },
    recordings::{RECORDING_PREVIEW_MAX_MS, RecordingRoot},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "read-episode-audio",
    "set-episode-audio",
    "preview-episode-audio",
];
pub(crate) const MAX_BODY: u64 = 16 * 1024;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read,
    Save {
        settings: Option<EpisodeAudioSettings>,
    },
    Preview {
        first_sample: u64,
        duration_ms: u32,
        settings: Option<EpisodeAudioSettings>,
    },
}

#[derive(Clone, Copy)]
enum Output {
    Json,
    Dry,
    Processed,
}

enum Response {
    State(Value),
    Audition {
        revision: u64,
        preview: EpisodeAudioPreview,
    },
}

impl Response {
    fn json(self) -> Value {
        match self {
            Self::State(state) => state,
            Self::Audition { revision, preview } => json!({
                "revision":revision,
                "first_sample":preview.first_sample,"sample_count":preview.sample_count,
                "sample_rate":EPISODE_SAMPLE_RATE,"channels":2,
                "dry_wav":STANDARD.encode(preview.dry_wav),
                "processed_wav":STANDARD.encode(preview.processed_wav),
                "report":preview.report,
            }),
        }
    }
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, scope, example, revision, settings) = match verb {
        "read-episode-audio" => (
            "[--if-revision N]",
            "Read saved dialogue, mix settings and available Audio tracks.",
            "audio-episode.json --if-revision 6",
            false,
            false,
        ),
        "set-episode-audio" => (
            "(--spec JSON|--input FILE|-) --if-revision N",
            "Save an undoable episode audio edit. Use JSON null to restore unconfigured audio.",
            r#"audio-episode.json --spec '{"dialogue":{"noise":{"threshold_db":-45,"reduction_db":12},"fade_ms":12}}' --if-revision 6"#,
            true,
            true,
        ),
        "preview-episode-audio" => (
            "--from-sample N [--duration-ms N] [--spec JSON|--input FILE|-] --if-revision N [--media-root DIR] [--output json|dry|processed]",
            "Compare short dry and processed WAVs from the approved episode sample clock. The processed mix includes a clipping and loudness report.",
            "audio-episode.json --from-sample 0 --duration-ms 1000 --media-root recordings --if-revision 7 --output processed > audition.wav",
            true,
            true,
        ),
        _ => return None,
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", revision)];
    if settings {
        options.extend([
            option("spec", "episode-audio-json", false),
            option("input", "json-file-or-stdin", false),
        ]);
    }
    if verb == "preview-episode-audio" {
        options.extend([
            option("from-sample", "nonnegative-48-khz-program-sample", true),
            option("duration-ms", "1..2000 (default 1000)", false),
            option(
                "media-root",
                "local-directory (defaults to LIRIS_MEDIA_ROOT)",
                false,
            ),
            option("output", "json|dry|processed", false),
        ]);
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT {syntax}"),
        "arguments":[argument("project","project-file",true)],"options":options,"scope":scope,
        "examples":[format!("liris video {verb} {example}")],
        "settings_example":{"dialogue":{"noise":{"threshold_db":-45,"reduction_db":12},"fade_ms":12},
            "mix":{"dialogue_gain_db":1,"target_lufs":-14,"target_true_peak_dbtp":-1}},
        "preview_limit_ms":RECORDING_PREVIEW_MAX_MS,
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [project, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let preview = verb == "preview-episode-audio";
    let mut revision = None;
    let mut settings = None;
    let mut from = None;
    let mut duration = None;
    let mut root = None;
    let mut output = None;
    for pair in flags.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--spec" if settings.is_none() && verb != "read-episode-audio" => {
                settings = Some(read_settings(value.as_bytes())?);
            }
            "--input" if settings.is_none() && verb != "read-episode-audio" => {
                let mut bytes = Vec::new();
                if value == "-" {
                    io::stdin()
                        .lock()
                        .take(MAX_BODY + 1)
                        .read_to_end(&mut bytes)
                } else {
                    File::open(value)
                        .and_then(|file| file.take(MAX_BODY + 1).read_to_end(&mut bytes))
                }
                .map_err(|error| format!("Cannot read episode audio settings ({error})"))?;
                settings = Some(read_settings(&bytes)?);
            }
            "--from-sample" if preview && from.is_none() => {
                from = Some(value.parse().map_err(|_| invalid())?)
            }
            "--duration-ms" if preview && duration.is_none() => {
                duration = Some(value.parse().map_err(|_| invalid())?)
            }
            "--media-root" if preview && root.is_none() => root = Some(Path::new(value)),
            "--output" if preview && output.is_none() => {
                output = Some(match value.as_str() {
                    "json" => Output::Json,
                    "dry" => Output::Dry,
                    "processed" => Output::Processed,
                    _ => return Err(invalid()),
                });
            }
            _ => return Err(invalid()),
        }
    }
    let request = match verb {
        "read-episode-audio" => Request::Read,
        "set-episode-audio" => Request::Save {
            settings: settings.ok_or_else(invalid)?,
        },
        "preview-episode-audio" => Request::Preview {
            first_sample: from.ok_or_else(invalid)?,
            duration_ms: duration.unwrap_or(1_000),
            settings: settings.flatten(),
        },
        _ => unreachable!("episode audio command"),
    };
    let response = execute(
        &ProjectFile::new(project),
        revision,
        request,
        root,
        &mut || false,
    )
    .map_err(|error| error.to_string())?;
    match (output.unwrap_or(Output::Json), response) {
        (Output::Dry, Response::Audition { preview, .. }) => write_binary_stdout(&preview.dry_wav),
        (Output::Processed, Response::Audition { preview, .. }) => {
            write_binary_stdout(&preview.processed_wav)
        }
        (_, response) => Ok(Some(response.json())),
    }
}

fn read_settings(bytes: &[u8]) -> Result<Option<EpisodeAudioSettings>> {
    if bytes.len() as u64 > MAX_BODY {
        return Err("Episode audio settings exceed 16 KiB".into());
    }
    serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid episode audio settings ({error})"))
}

pub(crate) fn studio(
    project: &ProjectFile,
    revision: u64,
    request: Request,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    execute(project, Some(revision), request, None, cancelled).map(Response::json)
}

fn execute(
    project: &ProjectFile,
    revision: Option<u64>,
    request: Request,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Response, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let require_revision = || {
        revision.ok_or_else(|| {
            invalid("Episode audio edits and previews require an expected revision".into())
        })
    };
    if let Request::Save { settings } = request {
        let snapshot = project.update(
            Some(require_revision()?),
            ProjectEdit::EpisodeAudio(settings.map(Box::new)),
        )?;
        return state(snapshot);
    }
    let guard = |current_revision| {
        if revision.is_some_and(|expected| expected != current_revision) {
            return Err(ProjectError::Conflict { current_revision });
        }
        Ok(())
    };
    let snapshot = project.read()?;
    guard(snapshot.revision)?;
    if let Request::Preview {
        first_sample,
        duration_ms,
        settings,
    } = request
    {
        require_revision()?;
        let root = match root {
            Some(path) => RecordingRoot::new(path),
            None => RecordingRoot::from_env(),
        }
        .map_err(invalid)?;
        let preview = preview_episode_audio(
            &snapshot.document,
            &root,
            first_sample,
            duration_ms,
            settings.as_ref(),
            cancelled,
        )
        .map_err(invalid)?;
        guard(project.read()?.revision)?;
        return Ok(Response::Audition {
            revision: snapshot.revision,
            preview,
        });
    }
    state(snapshot)
}

fn state(snapshot: Snapshot) -> std::result::Result<Response, ProjectError> {
    let program = snapshot
        .document
        .resolve_episode_program()
        .map_err(ProjectError::InvalidEdit)?;
    Ok(Response::State(json!({
        "revision":snapshot.revision,
        "settings":snapshot.document.episode_audio(),
        "tracks":snapshot.document.episode_bed_tracks().map_err(ProjectError::InvalidEdit)?,
        "program_samples":program.map(|program| program.sample_count),
        "sample_rate":EPISODE_SAMPLE_RATE,
    })))
}
