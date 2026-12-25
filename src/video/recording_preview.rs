use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectError, ProjectFile,
    recordings::{
        RECORDING_PREVIEW_MAX_MS, RECORDING_PREVIEW_RATE, RecordingPicture, RecordingRational,
        RecordingReader, RecordingRoot, RecordingSound, RecordingSource, RecordingTime,
        proxy::{ProxyCache, ProxyResolution},
    },
};
use serde::{Deserialize, Serialize};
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
    representation: Option<Representation>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Representation {
    Original,
    Proxy,
    ProxyOrOriginal,
}

#[derive(Default)]
struct MediaLocation<'a> {
    root: Option<&'a Path>,
    cache: Option<&'a Path>,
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
    source_origin_us: i64,
    source_time_base: RecordingRational,
    source_start_sample: Option<i64>,
    representation: Representation,
    fallback_reason: Option<String>,
    picture: Option<RecordingPicture>,
    sound: Option<RecordingSound>,
}

impl Preview {
    fn json(self) -> Value {
        json!({
            "id":self.id, "revision":self.revision, "source_time":self.time,
            "representation":self.representation, "fallback_reason":self.fallback_reason,
            "container_origin_us":self.origin_us, "source_origin_us":self.source_origin_us,
            "source_time_base":self.source_time_base,
            "picture":self.picture.map(|picture| json!({
                "png":STANDARD.encode(picture.png), "timestamp":picture.timestamp,
                "time_base":picture.time_base, "width":picture.width, "height":picture.height,
            })),
            "sound":self.sound.map(|sound| {
                let mut report = json!({
                    "wav":STANDARD.encode(sound.wav), "start_sample":sound.start_sample,
                    "source_start_sample":self.source_start_sample,
                    "sample_count":sound.sample_count, "sample_rate":RECORDING_PREVIEW_RATE, "channels":2,
                });
                if let Some(warning) = sound.warning {
                    report["warning"] = json!(warning);
                }
                report
            }),
        })
    }
}

pub(crate) fn describe() -> Value {
    json!({
        "verb":"preview-recording",
        "syntax":"liris video preview-recording PROJECT ID (--time SECONDS|--frame N) --if-revision N [--duration-ms N] [--output json|png|wav] [--representation original|proxy|proxy-or-original] [--media-root DIR] [--proxy-cache DIR]",
        "arguments":[argument("project","project-file",true),argument("id","recording-id",true)],
        "options":[
            option("time","decimal-seconds-or-fraction",false),
            option("frame","zero-based-project-frame",false),
            option("if-revision","nonnegative-integer",true),
            option("duration-ms","integer-milliseconds",false),
            option("output","json|png|wav",false),
            option("media-root",crate::video::MEDIA_ROOT,false),
            option("proxy-cache","local-directory (defaults to LIRIS_PROXY_CACHE)",false),
            option("representation","original|proxy|proxy-or-original (defaults to original)",false),
        ],
        "examples":[
            "liris video preview-recording draft.json recording-ID --time 3003/1000 --duration-ms 250 --if-revision 1",
            "liris video preview-recording draft.json recording-ID --frame 90 --output png --if-revision 1",
        ],
        "behavior":"Preview a verified linked recording at a source time or a time on the saved project clock. JSON includes a base64 PNG and, when present, a base64 WAV. PNG and WAV modes write one binary preview to stdout. Choose proxy for offline cache-only preview, or proxy-or-original to allow explicit fallback. The response identifies the selected representation, its clock, and the original reference clock.",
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
        representation: None,
    };
    let mut revision = None;
    let mut location = MediaLocation::default();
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
            "--media-root" if location.root.is_none() => location.root = Some(Path::new(value)),
            "--proxy-cache" if location.cache.is_none() => location.cache = Some(Path::new(value)),
            "--representation" if request.representation.is_none() => {
                request.representation = Some(match value.as_str() {
                    "original" => Representation::Original,
                    "proxy" => Representation::Proxy,
                    "proxy-or-original" => Representation::ProxyOrOriginal,
                    _ => return Err(invalid()),
                });
            }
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
        location,
        output,
        &mut || false,
    )
    .map_err(|error| error.to_string())?;
    match output {
        Output::Json => Ok(Some(preview.json())),
        Output::Png => write_binary_stdout(&preview.picture.ok_or("Recording has no picture")?.png),
        Output::Wav => {
            let sound = preview.sound.ok_or("Recording has no audio stream")?;
            if let Some(warning) = sound.warning {
                eprintln!("{warning}");
            }
            write_binary_stdout(&sound.wav)
        }
    }
}

pub(crate) fn studio(
    project: &ProjectFile,
    revision: u64,
    request: Request,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    execute(
        project,
        revision,
        request,
        MediaLocation::default(),
        Output::Json,
        cancelled,
    )
    .map(Preview::json)
}

pub(crate) fn speech(
    project: &ProjectFile,
    revision: u64,
    source: &liris::episode::SourceRange,
    start_us: u64,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    let duration_ms = (source.end_us.saturating_sub(start_us))
        .div_ceil(1000)
        .clamp(1, u64::from(RECORDING_PREVIEW_MAX_MS)) as u32;
    execute(
        project,
        revision,
        Request {
            id: source.recording.clone(),
            time: Some(format!("{start_us}/1000000")),
            frame: None,
            duration_ms: Some(duration_ms),
            representation: None,
        },
        MediaLocation { root, cache: None },
        Output::Json,
        cancelled,
    )
    .map(Preview::json)
}

fn execute(
    project: &ProjectFile,
    revision: u64,
    request: Request,
    location: MediaLocation<'_>,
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
    let (mut reader, representation, fallback_reason) = preview_reader(
        source,
        request.representation.unwrap_or(Representation::Original),
        location.cache,
        || project.recording_root(&snapshot.document, location.root),
    )
    .map_err(invalid)?;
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
    let (source_origin_us, source_time_base) = reader.source_clock();
    let source_start_sample = if sound.is_some() {
        Some(reader.source_sample_at(time).map_err(invalid)?)
    } else {
        None
    };
    Ok(Preview {
        id: request.id,
        revision,
        time,
        origin_us: reader.origin_us(),
        source_origin_us,
        source_time_base,
        source_start_sample,
        representation,
        fallback_reason,
        picture,
        sound,
    })
}

fn preview_reader(
    source: &RecordingSource,
    representation: Representation,
    cache: Option<&Path>,
    root: impl FnOnce() -> Result<RecordingRoot>,
) -> Result<(RecordingReader, Representation, Option<String>)> {
    let fallback = match representation {
        Representation::Original => None,
        Representation::Proxy | Representation::ProxyOrOriginal => {
            match proxy_reader(cache, source) {
                Ok(reader) => return Ok((reader, Representation::Proxy, None)),
                Err(error) if matches!(representation, Representation::ProxyOrOriginal) => {
                    Some(error)
                }
                Err(error) => return Err(error),
            }
        }
    };
    let reader = root()
        .and_then(|root| root.preview_reader(source))
        .map_err(|error| {
            fallback.as_ref().map_or_else(
                || error.clone(),
                |reason| format!("{reason}. Original preview failed ({error})"),
            )
        })?;
    Ok((reader, Representation::Original, fallback))
}

fn proxy_reader(cache: Option<&Path>, source: &RecordingSource) -> Result<RecordingReader> {
    let cache = match cache {
        Some(path) => ProxyCache::new(path),
        None => ProxyCache::from_env(),
    }?;
    match cache.open(source) {
        ProxyResolution::Ready(proxy) => RecordingReader::from_proxy(source, *proxy),
        ProxyResolution::Missing => Err("No cached proxy is available".into()),
        ProxyResolution::Stale => Err("The cached proxy is stale".into()),
        ProxyResolution::Invalid(detail) => Err(format!("The cached proxy is invalid ({detail})")),
    }
}
