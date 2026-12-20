use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    CaptionFormat, ProjectEdit, ProjectError, ProjectFile, Snapshot, episode::PublicationEdit,
    recordings::RecordingRoot,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "read-episode-publication",
    "edit-episode-publication",
    "export-episode-captions",
    "export-episode-metadata",
    "preview-episode-caption",
];
pub(crate) const MAX_BODY: usize = 32 * 1024;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read,
    Edit {
        edit: PublicationEdit,
    },
    CaptionFile {
        format: CaptionFormat,
    },
    MetadataFile,
    Frame {
        frame: u32,
        #[serde(default)]
        burn: bool,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (output, flags, behavior, example) = match verb {
        "read-episode-publication" => (
            false,
            "",
            "Read approved caption cues, source evidence, chapter times and publication copy.",
            "publication.json --if-revision 7",
        ),
        "edit-episode-publication" => (
            false,
            " --spec JSON",
            "Save or clear a reviewed caption correction, copy override or public chapter choice.",
            r#"publication.json --spec '{"action":"metadata","field":"title","text":"A harbor at work"}' --if-revision 6"#,
        ),
        "export-episode-captions" => (
            true,
            " --format srt|vtt",
            "Write approved captions to a new subtitle file or stdout.",
            "publication.json captions.vtt --format vtt --if-revision 7",
        ),
        "export-episode-metadata" => (
            true,
            "",
            "Write approved title, description, chapters and show notes to a new JSON file or stdout.",
            "publication.json publication-copy.json --if-revision 7",
        ),
        "preview-episode-caption" => (
            false,
            " --frame N [--burn true|false] [--media-root DIR]",
            "Show the approved picture, including a saved picture hold, with an optional burned-in cue.",
            "publication.json --frame 12 --burn true --media-root recordings --if-revision 7",
        ),
        _ => return None,
    };
    let mut arguments = vec![argument("project", "project-file", true)];
    if output {
        arguments.push(argument("output", "new-file-or-stdout", true));
    }
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    match verb {
        "edit-episode-publication" => options.push(option("spec", "json", true)),
        "export-episode-captions" => options.push(option("format", "srt|vtt", true)),
        "preview-episode-caption" => options.extend([
            option("frame", "zero-based-episode-frame", true),
            option("burn", "boolean", false),
            option("media-root", "local-directory", false),
        ]),
        _ => {}
    }
    Some(
        json!({"verb":verb,"syntax":format!("liris video {verb} PROJECT{}{} --if-revision N",if output {" OUTPUT|-"} else {""},flags),
            "examples":[format!("liris video {verb} {example}")],"arguments":arguments,"options":options,"behavior":behavior,
            "timebase":"Integer microseconds on the approved episode clock. Cue ends are exclusive.",
        }),
    )
}

fn guarded(file: &ProjectFile, revision: u64) -> std::result::Result<Snapshot, ProjectError> {
    let snapshot = file.read()?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    Ok(snapshot)
}

pub(crate) fn run(verb: &str, argv: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [project, tail @ ..] = argv else {
        return Err(invalid());
    };
    let export = matches!(verb, "export-episode-captions" | "export-episode-metadata");
    let (target, flags) = if export {
        let [target, flags @ ..] = tail else {
            return Err(invalid());
        };
        (Some(target.as_str()), flags)
    } else {
        (None, tail)
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut format = None;
    let mut spec = None;
    let mut frame = None;
    let mut burn = None;
    let mut root = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| invalid())?)
            }
            "--format" if format.is_none() && verb == "export-episode-captions" => {
                format = Some(CaptionFormat::parse(&pair[1])?)
            }
            "--spec"
                if spec.is_none()
                    && verb == "edit-episode-publication"
                    && pair[1].len() <= MAX_BODY =>
            {
                spec = Some(serde_json::from_str(&pair[1]).map_err(|error| error.to_string())?)
            }
            "--frame" if frame.is_none() && verb == "preview-episode-caption" => {
                frame = Some(pair[1].parse::<u32>().map_err(|_| invalid())?)
            }
            "--burn" if burn.is_none() && verb == "preview-episode-caption" => {
                burn = Some(pair[1].parse::<bool>().map_err(|_| invalid())?)
            }
            "--media-root" if root.is_none() && verb == "preview-episode-caption" => {
                root = Some(Path::new(&pair[1]))
            }
            _ => return Err(invalid()),
        }
    }
    let revision = revision.ok_or_else(invalid)?;
    let file = ProjectFile::new(project);
    if let Some(target) = target {
        let snapshot = guarded(&file, revision).map_err(|error| error.to_string())?;
        let preview = snapshot.document.preview_episode_publication()?;
        match verb {
            "export-episode-captions" => {
                let format = format.ok_or_else(invalid)?;
                if target == "-" {
                    return write_binary_stdout(preview.sidecar(format)?.as_bytes());
                }
                let bytes = preview
                    .write_sidecar(format, Path::new(target))
                    .map_err(|error| error.to_string())?;
                return Ok(Some(
                    json!({"revision":revision,"output":target,"bytes":bytes}),
                ));
            }
            "export-episode-metadata" => {
                if target == "-" {
                    return Ok(Some(preview.metadata()?));
                }
                let bytes = preview
                    .write_metadata(Path::new(target))
                    .map_err(|error| error.to_string())?;
                return Ok(Some(
                    json!({"revision":revision,"output":target,"bytes":bytes}),
                ));
            }
            _ => return Err(invalid()),
        }
    }
    let request = match verb {
        "read-episode-publication" => Request::Read,
        "edit-episode-publication" => Request::Edit {
            edit: spec.ok_or_else(invalid)?,
        },
        "preview-episode-caption" => Request::Frame {
            frame: frame.ok_or_else(invalid)?,
            burn: burn.unwrap_or(false),
        },
        _ => return Err(invalid()),
    };
    execute(&file, revision, request, root, &mut || false)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    file: &ProjectFile,
    revision: u64,
    request: Request,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let snapshot = guarded(file, revision)?;
    if let Request::Frame { frame, burn } = request {
        let root = match root {
            Some(path) => RecordingRoot::new(path),
            None => RecordingRoot::from_env(),
        }
        .map_err(invalid)?;
        let result = snapshot
            .document
            .preview_episode_caption_frame(&root, frame, burn, cancelled)
            .map_err(invalid)?;
        guarded(file, revision)?;
        let mut value = json!({"revision":revision,"frame":result.frame,"source_recording":result.source_recording,"source_time_us":result.source_time_us,
            "cue":result.cue,"png":STANDARD.encode(result.png)});
        if let Some(picture_frame) = result.held_picture_frame {
            value["held_picture_frame"] = json!(picture_frame);
        }
        if let Some(dissolve) = result.dissolve {
            value["dissolve"] = json!(dissolve);
        }
        return Ok(value);
    }
    let request = match request {
        Request::Edit { edit } => {
            let saved = file.update(Some(revision), ProjectEdit::EpisodePublication(edit))?;
            let preview = saved
                .document
                .preview_episode_publication()
                .map_err(invalid)?;
            return Ok(json!({"revision":saved.revision,"publication":preview}));
        }
        other => other,
    };
    let preview = snapshot
        .document
        .preview_episode_publication()
        .map_err(invalid)?;
    match request {
        Request::CaptionFile { format } => {
            Ok(json!({"revision":revision,"text":preview.sidecar(format).map_err(invalid)?}))
        }
        Request::MetadataFile => {
            Ok(json!({"revision":revision,"metadata":preview.metadata().map_err(invalid)?}))
        }
        _ => Ok(json!({"revision":snapshot.revision,"publication":preview})),
    }
}
