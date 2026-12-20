use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectError, ProjectFile,
    recordings::{
        RECORDING_PREVIEW_MAX_MS, RECORDING_PREVIEW_RATE, RecordingPicture, RecordingRoot,
        RecordingSound, RecordingTime,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

const DEFAULT_DURATION_MS: u32 = 500;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    id: String,
    time: Option<String>,
    frame: Option<u32>,
    duration_ms: Option<u32>,
}

#[derive(Clone, Copy)]
enum Output {
    Json,
    Png,
    Wav,
}

struct Preview {
    id: String,
    revision: u64,
    time: RecordingTime,
    origin_us: i64,
    picture: Option<RecordingPicture>,
    sound: Option<RecordingSound>,
}

impl Preview {
    fn json(self) -> Value {
        json!({
            "id":self.id, "revision":self.revision, "source_time":self.time, "container_origin_us":self.origin_us,
            "picture":self.picture.map(|picture| json!({
                "png":STANDARD.encode(picture.png), "timestamp":picture.timestamp,
                "time_base":picture.time_base, "width":picture.width, "height":picture.height,
            })),
            "sound":self.sound.map(|sound| json!({
                "wav":STANDARD.encode(sound.wav), "start_sample":sound.start_sample,
                "sample_count":sound.sample_count, "sample_rate":RECORDING_PREVIEW_RATE, "channels":2,
            })),
        })
    }
}

pub(crate) fn describe() -> Value {
    json!({
        "verb":"preview-recording",
        "syntax":"liris video preview-recording PROJECT ID (--time SECONDS|--frame N) --if-revision N [--duration-ms N] [--output json|png|wav] [--media-root DIR]",
        "arguments":[argument("project","project-file",true),argument("id","recording-id",true)],
        "options":[
            option("time","decimal-seconds-or-fraction",false),
            option("frame","zero-based-project-frame",false),
            option("if-revision","nonnegative-integer",true),
            option("duration-ms","integer-milliseconds",false),
            option("output","json|png|wav",false),
            option("media-root","local-directory (defaults to LIRIS_MEDIA_ROOT)",false),
        ],
        "examples":[
            "liris video preview-recording draft.json recording-ID --time 3003/1000 --duration-ms 250 --if-revision 1",
            "liris video preview-recording draft.json recording-ID --frame 90 --output png --if-revision 1",
        ],
        "behavior":"Preview a verified linked recording at a source time or a time on the saved project clock. JSON includes a base64 PNG and, when present, a base64 WAV. PNG and WAV modes write one binary preview to stdout. The project is unchanged.",
        "limits":{"duration_ms":RECORDING_PREVIEW_MAX_MS,"default_duration_ms":DEFAULT_DURATION_MS,"picture":[640,360],"sound_rate":RECORDING_PREVIEW_RATE},
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let invalid = || "Invalid arguments. Run liris video describe preview-recording".to_owned();
    let [file, id, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut request = Request {
        id: id.clone(),
        time: None,
        frame: None,
        duration_ms: None,
    };
    let mut revision = None;
    let mut root = None;
    let mut output = None;
    for pair in flags.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--time" if request.time.is_none() => request.time = Some(value.clone()),
            "--frame" if request.frame.is_none() => {
                request.frame = Some(value.parse().map_err(|_| invalid())?)
            }
            "--duration-ms" if request.duration_ms.is_none() => {
                request.duration_ms = Some(value.parse().map_err(|_| invalid())?)
            }
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--media-root" if root.is_none() => root = Some(Path::new(value)),
            "--output" if output.is_none() => {
                output = Some(match value.as_str() {
                    "json" => Output::Json,
                    "png" => Output::Png,
                    "wav" => Output::Wav,
                    _ => return Err(invalid()),
                })
            }
            _ => return Err(invalid()),
        }
    }
    let output = output.unwrap_or(Output::Json);
    let preview = execute(
        &ProjectFile::new(file),
        revision.ok_or_else(invalid)?,
        request,
        root,
        output,
        &mut || false,
    )
    .map_err(|error| error.to_string())?;
    match output {
        Output::Json => Ok(Some(preview.json())),
        Output::Png => write_binary_stdout(&preview.picture.ok_or("Recording has no picture")?.png),
        Output::Wav => {
            write_binary_stdout(&preview.sound.ok_or("Recording has no audio stream")?.wav)
        }
    }
}

pub(crate) fn studio(
    project: &ProjectFile,
    revision: u64,
    request: Request,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    execute(project, revision, request, None, Output::Json, cancelled).map(Preview::json)
}

fn execute(
    project: &ProjectFile,
    revision: u64,
    request: Request,
    explicit_root: Option<&Path>,
    output: Output,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Preview, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let guard = |current_revision| {
        if current_revision == revision {
            Ok(())
        } else {
            Err(ProjectError::Conflict { current_revision })
        }
    };
    let snapshot = project.read()?;
    guard(snapshot.revision)?;
    let time = match (request.time, request.frame) {
        (Some(seconds), None) => seconds.parse(),
        (None, Some(frame)) => RecordingTime::from_project_frame(&snapshot.document, frame),
        _ => Err("Choose exactly one source time or project frame".into()),
    }
    .map_err(invalid)?;
    let duration = request.duration_ms.unwrap_or(DEFAULT_DURATION_MS);
    if !(1..=RECORDING_PREVIEW_MAX_MS).contains(&duration) {
        return Err(invalid(format!(
            "Recording preview duration must be 1–{RECORDING_PREVIEW_MAX_MS} ms"
        )));
    }
    let source = snapshot.document.recording(&request.id).map_err(invalid)?;
    let root = match explicit_root {
        Some(path) => RecordingRoot::new(path),
        None => RecordingRoot::from_env(),
    }
    .map_err(invalid)?;
    let mut reader = root.preview_reader(source).map_err(invalid)?;
    let picture = if matches!(output, Output::Json | Output::Png) {
        Some(reader.picture_at(time, cancelled).map_err(invalid)?)
    } else {
        None
    };
    let sound = if matches!(output, Output::Json | Output::Wav) {
        reader
            .sound_at(time, duration, cancelled)
            .map_err(invalid)?
    } else {
        None
    };
    guard(project.read()?.revision)?;
    Ok(Preview {
        id: request.id,
        revision,
        time,
        origin_us: reader.origin_us(),
        picture,
        sound,
    })
}
