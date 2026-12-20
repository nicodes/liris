use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    Document, ProjectEdit, ProjectError, ProjectFile, Snapshot,
    episode::thumbnail::{
        CapturedThumbnailFrame, ThumbnailCrop, ThumbnailSpec, capture_thumbnail_frame,
    },
    recordings::RecordingRoot,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "preview-thumbnail",
    "create-thumbnail",
    "read-thumbnail",
    "set-thumbnail-crop",
    "check-thumbnail",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Preview {
        frame: u32,
        spec: Option<ThumbnailSpec>,
    },
    Create {
        frame: u32,
        spec: ThumbnailSpec,
    },
    Read,
    Crop {
        crop: ThumbnailCrop,
    },
}

pub(crate) enum Outcome {
    Json(Value),
    New(Box<Document>),
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, scope, example) = match verb {
        "preview-thumbnail" => (
            "EPISODE --frame N --if-revision N [--media-root DIR] [--spec JSON] [--output PNG|-]",
            "Read the exact original display frame from the approved episode, optionally with a small editable-crop proof.",
            "episode.json --frame 18 --if-revision 5 --media-root recordings --output frame.png",
        ),
        "create-thumbnail" => (
            "EPISODE PROJECT --frame N --if-revision N [--media-root DIR] [--spec JSON]",
            "Create an independent Photo project with the captured original frame and editable title, logo and crop.",
            r#"episode.json thumbnail.json --frame 18 --if-revision 5 --media-root recordings --spec '{"variant":"close-up","title":"Behind the edit","width":1280,"height":720}'"#,
        ),
        "read-thumbnail" => (
            "PROJECT [--if-revision N]",
            "Read saved original timestamps and the current frame asset status.",
            "thumbnail.json --if-revision 0",
        ),
        "set-thumbnail-crop" => (
            "PROJECT --spec JSON --if-revision N",
            "Change focal point and zoom as one reversible raster placement edit.",
            r#"thumbnail.json --spec '{"focus_x_bp":6800,"focus_y_bp":5100,"zoom_bp":12500}' --if-revision 0"#,
        ),
        "check-thumbnail" => (
            "PROJECT EPISODE [--if-revision N] [--media-root DIR]",
            "Compare a saved thumbnail with the current approved episode revision and original recording bytes.",
            "thumbnail.json episode.json --if-revision 1 --media-root recordings",
        ),
        _ => return None,
    };
    let project_required = !matches!(verb, "read-thumbnail" | "check-thumbnail");
    let captures = matches!(verb, "preview-thumbnail" | "create-thumbnail");
    let mut options = vec![option(
        "if-revision",
        "nonnegative-integer",
        project_required,
    )];
    if captures {
        options.push(option("frame", "zero-based-approved-program-frame", true));
    }
    if captures || verb == "check-thumbnail" {
        options.push(option(
            "media-root",
            "local-directory (defaults to LIRIS_MEDIA_ROOT)",
            false,
        ));
    }
    if captures || verb == "set-thumbnail-crop" {
        options.push(option(
            "spec",
            "thumbnail-options-json",
            verb == "set-thumbnail-crop",
        ));
    }
    if verb == "preview-thumbnail" {
        options.push(option("output", "native-png-file-or-stdout", false));
    }
    let mut positions = vec![argument(
        if captures { "episode" } else { "project" },
        "project-file",
        true,
    )];
    if verb == "create-thumbnail" {
        positions.push(argument("project", "new-project-file", true));
    }
    if verb == "check-thumbnail" {
        positions.push(argument("episode", "original-episode-project", true));
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris photo {verb} {syntax}"),
        "arguments":positions,"options":options,"scope":scope,
        "examples":[format!("liris photo {verb} {example}")],
        "example_options":{"variant":"close-up","title":"Behind the edit","width":1280,"height":720,
            "crop":{"focus_x_bp":6800,"focus_y_bp":5100,"zoom_bp":12500}},
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris photo describe {verb}");
    let [project, rest @ ..] = args else {
        return Err(invalid());
    };
    let another_path = matches!(verb, "create-thumbnail" | "check-thumbnail");
    if another_path && rest.is_empty() {
        return Err(invalid());
    }
    let (other, flags) = if another_path {
        (rest.first(), &rest[1..])
    } else {
        (None, rest)
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let captures = matches!(verb, "preview-thumbnail" | "create-thumbnail");
    let mut revision = None;
    let mut root = None;
    let mut frame = None;
    let mut spec = None;
    let mut output = None;
    for pair in flags.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--frame" if captures && frame.is_none() => {
                frame = Some(value.parse().map_err(|_| invalid())?)
            }
            "--media-root" if (captures || verb == "check-thumbnail") && root.is_none() => {
                root = Some(Path::new(value))
            }
            "--spec"
                if (captures || verb == "set-thumbnail-crop")
                    && spec.is_none()
                    && value.len() <= 4096 =>
            {
                spec = Some(value)
            }
            "--output" if verb == "preview-thumbnail" && output.is_none() => output = Some(value),
            _ => return Err(invalid()),
        }
    }
    let project = ProjectFile::new(project);
    let convert = |error: ProjectError| error.to_string();
    if verb == "check-thumbnail" {
        let current = guarded(&project, revision).map_err(convert)?;
        let episode = ProjectFile::new(other.ok_or_else(invalid)?)
            .read()
            .map_err(convert)?;
        let root = if root.is_some() || std::env::var_os("LIRIS_MEDIA_ROOT").is_some() {
            Some(media_root(root)?)
        } else {
            None
        };
        let review = current
            .document
            .review_thumbnail(Some((&episode.document, episode.revision)), root.as_ref())?;
        return Ok(Some(
            json!({"revision":current.revision,"episode_revision":episode.revision,"thumbnail":review}),
        ));
    }
    let thumbnail_spec = || {
        spec.map(|json| {
            serde_json::from_str(json)
                .map_err(|error| format!("Invalid thumbnail options ({error})"))
        })
        .transpose()
    };
    if verb == "preview-thumbnail"
        && let Some(output) = output
    {
        let (snapshot, captured) = capture(
            &project,
            revision,
            frame.ok_or_else(invalid)?,
            root,
            &mut || false,
        )
        .map_err(convert)?;
        if output == "-" {
            return write_binary_stdout(&captured.picture.png);
        }
        captured.write_png(Path::new(output)).map_err(convert)?;
        return Ok(Some(
            json!({"revision":snapshot.revision,"output":output,"source":captured.source}),
        ));
    }
    let request = match verb {
        "preview-thumbnail" => Request::Preview {
            frame: frame.ok_or_else(invalid)?,
            spec: thumbnail_spec()?,
        },
        "create-thumbnail" => Request::Create {
            frame: frame.ok_or_else(invalid)?,
            spec: thumbnail_spec()?.unwrap_or_default(),
        },
        "read-thumbnail" => Request::Read,
        "set-thumbnail-crop" => Request::Crop {
            crop: serde_json::from_str(spec.ok_or_else(invalid)?)
                .map_err(|error| format!("Invalid focal crop ({error})"))?,
        },
        _ => return Err(invalid()),
    };
    match execute(&project, revision, request, root, &mut || false).map_err(convert)? {
        Outcome::Json(data) => Ok(Some(data)),
        Outcome::New(document) => {
            let target = other.ok_or_else(invalid)?;
            let created = ProjectFile::new(target)
                .create(*document)
                .map_err(convert)?;
            Ok(Some(
                json!({"project":target,"revision":created.revision,"thumbnail":created.document.thumbnail_provenance()}),
            ))
        }
    }
}

fn media_root(root: Option<&Path>) -> Result<RecordingRoot> {
    match root {
        Some(path) => RecordingRoot::new(path),
        None => RecordingRoot::from_env(),
    }
}

fn guarded(
    project: &ProjectFile,
    revision: Option<u64>,
) -> std::result::Result<Snapshot, ProjectError> {
    let snapshot = project.read()?;
    if revision.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    Ok(snapshot)
}

fn require_revision(revision: Option<u64>) -> std::result::Result<u64, ProjectError> {
    revision.ok_or_else(|| {
        ProjectError::InvalidEdit("Thumbnail capture and edits require an expected revision".into())
    })
}

fn capture(
    project: &ProjectFile,
    revision: Option<u64>,
    frame: u32,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<(Snapshot, CapturedThumbnailFrame), ProjectError> {
    let revision = require_revision(revision)?;
    let snapshot = guarded(project, Some(revision))?;
    let root = media_root(root).map_err(ProjectError::InvalidEdit)?;
    let captured = capture_thumbnail_frame(&snapshot.document, &root, revision, frame, cancelled)
        .map_err(ProjectError::InvalidEdit)?;
    guarded(project, Some(revision))?;
    Ok((snapshot, captured))
}

pub(crate) fn execute(
    project: &ProjectFile,
    revision: Option<u64>,
    request: Request,
    root: Option<&Path>,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Outcome, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    match request {
        Request::Preview { frame, spec } => {
            let (snapshot, captured) = capture(project, revision, frame, root, cancelled)?;
            let source = captured.source.clone();
            let native = STANDARD.encode(&captured.picture.png);
            let proof = spec
                .map(|spec| {
                    captured
                        .variant_proof(&snapshot.document, &spec)
                        .map(|proof| STANDARD.encode(proof))
                })
                .transpose()
                .map_err(invalid)?;
            guarded(project, revision)?;
            Ok(Outcome::Json(
                json!({"revision":snapshot.revision,"source":source,"original_png":native,"proof_png":proof}),
            ))
        }
        Request::Create { frame, spec } => {
            let (snapshot, captured) = capture(project, revision, frame, root, cancelled)?;
            let document = captured
                .create_document(&snapshot.document, &spec)
                .map_err(invalid)?;
            guarded(project, revision)?;
            Ok(Outcome::New(Box::new(document)))
        }
        Request::Read => {
            let snapshot = guarded(project, revision)?;
            state(snapshot)
        }
        Request::Crop { crop } => {
            let snapshot = project.update(
                Some(require_revision(revision)?),
                ProjectEdit::ThumbnailCrop(crop),
            )?;
            state(snapshot)
        }
    }
}

fn state(snapshot: Snapshot) -> std::result::Result<Outcome, ProjectError> {
    let review = snapshot
        .document
        .review_thumbnail(None, None)
        .map_err(ProjectError::InvalidEdit)?;
    Ok(Outcome::Json(
        json!({"revision":snapshot.revision,"thumbnail":review}),
    ))
}
