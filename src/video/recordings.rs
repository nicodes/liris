use std::path::Path;

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    recordings::{ColorMatrix, RecordingEdit, RecordingRoot},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

const MATRIX: &str = super::footage::MATRIX;

pub(crate) const VERBS: &[&str] = &[
    "browse-recordings",
    "probe-recording",
    "attach-recording",
    "list-recordings",
    "recording-status",
    "preview-relink-recording",
    "relink-recording",
    "set-recording-matrix",
    "remove-recording",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Browse {
        path: String,
    },
    Probe {
        path: String,
    },
    Attach {
        path: String,
        id: Option<String>,
        #[serde(default)]
        matrix: Option<String>,
    },
    List,
    Status {
        id: String,
    },
    PreviewRelink {
        id: String,
        path: String,
    },
    Relink {
        id: String,
        path: String,
    },
    SetMatrix {
        id: String,
        matrix: String,
    },
    Remove {
        id: String,
    },
}

struct Command {
    verb: &'static str,
    arguments: &'static [&'static str],
    root: bool,
    edit: bool,
    scope: &'static str,
}

fn command(verb: &str) -> Option<Command> {
    let &verb = VERBS.iter().find(|name| **name == verb)?;
    let (arguments, root, edit, scope) = match verb {
        "browse-recordings" => (
            &["folder"][..],
            true,
            false,
            "Browse a source folder. Omit FOLDER to start at the selected media root.",
        ),
        "probe-recording" => (
            &["path"][..],
            true,
            false,
            "Probe a self-contained MOV or MP4 and report its metadata and SHA-256.",
        ),
        "attach-recording" => (
            &["project", "path"][..],
            true,
            true,
            "Attach a recording to the project with a stable ID.",
        ),
        "list-recordings" => (
            &["project"][..],
            false,
            false,
            "Read all saved recording links and metadata.",
        ),
        "recording-status" => (
            &["project", "id"][..],
            true,
            false,
            "Verify the saved recording bytes under the selected root.",
        ),
        "preview-relink-recording" => (
            &["project", "id", "path"][..],
            true,
            false,
            "Compare a new path with the saved recording identity.",
        ),
        "relink-recording" => (
            &["project", "id", "path"][..],
            true,
            true,
            "Relink to a byte-identical recording at a different path.",
        ),
        "set-recording-matrix" => (
            &["project", "id", "matrix"][..],
            false,
            true,
            "Set the color matrix of a recording, if its colors are wrong. bt601 and bt709 win over the tag of the file. auto takes the tag, or bt601 if there is none: FFmpeg writes such files when it makes a video from pictures. It works for footage layers, scenes and episodes.",
        ),
        "remove-recording" => (
            &["project", "id"][..],
            false,
            true,
            "Remove the recording link from the project.",
        ),
        _ => unreachable!("recording verb"),
    };
    Some(Command {
        verb,
        arguments,
        root,
        edit,
        scope,
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let spec = command(verb)?;
    let mut syntax = format!("liris video {}", spec.verb);
    let mut positions = Vec::new();
    let mut options = Vec::new();
    for position in spec.arguments {
        let (kind, required) = match *position {
            "project" => ("project-file", true),
            "path" => ("root-relative-mov-or-mp4-path", true),
            "id" => ("recording-id", true),
            "matrix" => (MATRIX, true),
            _ => ("root-relative-folder", false),
        };
        let upper = position.to_ascii_uppercase();
        syntax.push_str(&if required {
            format!(" {upper}")
        } else {
            format!(" [{upper}]")
        });
        positions.push(argument(position, kind, required));
    }
    if spec.root {
        syntax.push_str(" [--media-root DIR]");
        options.push(option(
            "media-root",
            match verb {
                "browse-recordings" | "probe-recording" => {
                    "local-directory (defaults to LIRIS_MEDIA_ROOT)"
                }
                "recording-status" => super::MEDIA_ROOT,
                _ => {
                    "local-directory (defaults to LIRIS_MEDIA_ROOT, then the folder that the project keeps, then the project folder)"
                }
            },
            false,
        ));
    }
    if verb == "attach-recording" {
        syntax.push_str(" [--id ID] [--matrix bt601|bt709|auto]");
        options.push(option("id", "recording-id", false));
        options.push(option("matrix", MATRIX, false));
    }
    if spec.arguments.contains(&"project") {
        syntax.push_str(if spec.edit {
            " --if-revision N"
        } else {
            " [--if-revision N]"
        });
        options.push(option("if-revision", "nonnegative-integer", spec.edit));
    }
    let args = match verb {
        "browse-recordings" => "--media-root ./footage",
        "probe-recording" => "take.mp4 --media-root ./footage",
        "attach-recording" => "edit.json take.mp4 --media-root ./footage --id take --if-revision 0",
        "list-recordings" => "edit.json",
        "recording-status" => "edit.json take --media-root ./footage",
        "preview-relink-recording" => "edit.json take day-one/take.mp4 --media-root ./footage",
        "relink-recording" => {
            "edit.json take day-one/take.mp4 --media-root ./footage --if-revision 1"
        }
        "set-recording-matrix" => "edit.json take bt709 --if-revision 2",
        "remove-recording" => "edit.json take --if-revision 2",
        _ => unreachable!("recording verb"),
    };
    Some(json!({
        "verb":verb,"syntax":syntax,"arguments":positions,"options":options,
        "examples":[format!("liris video {verb} {args}")],
        "scope":spec.scope,
        "limits":{"recordings":liris::recordings::MAX_RECORDINGS},
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let spec = command(verb).expect("recording command");
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let count = if verb == "browse-recordings" && args.len().is_multiple_of(2) {
        0
    } else {
        spec.arguments.len()
    };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(invalid());
    }
    let project = spec
        .arguments
        .contains(&"project")
        .then(|| ProjectFile::new(&args[0]));
    let mut revision = None;
    let mut root = None;
    let mut id = None;
    let mut matrix = None;
    for option in args[count..].chunks_exact(2) {
        match option[0].as_str() {
            "--if-revision" if project.is_some() && revision.is_none() => {
                revision = Some(option[1].parse::<u64>().map_err(|_| invalid())?);
            }
            "--media-root" if spec.root && root.is_none() => root = Some(Path::new(&option[1])),
            "--id" if verb == "attach-recording" && id.is_none() => id = Some(option[1].clone()),
            "--matrix" if verb == "attach-recording" && matrix.is_none() => {
                matrix = Some(option[1].clone());
            }
            _ => return Err(invalid()),
        }
    }
    if spec.edit && revision.is_none() {
        return Err(invalid());
    }
    let operation = match verb {
        "browse-recordings" => Operation::Browse {
            path: args[..count].first().cloned().unwrap_or_default(),
        },
        "probe-recording" => Operation::Probe {
            path: args[0].clone(),
        },
        "attach-recording" => Operation::Attach {
            path: args[1].clone(),
            id,
            matrix,
        },
        "list-recordings" => Operation::List,
        "recording-status" => Operation::Status {
            id: args[1].clone(),
        },
        "preview-relink-recording" => Operation::PreviewRelink {
            id: args[1].clone(),
            path: args[2].clone(),
        },
        "relink-recording" => Operation::Relink {
            id: args[1].clone(),
            path: args[2].clone(),
        },
        "set-recording-matrix" => Operation::SetMatrix {
            id: args[1].clone(),
            matrix: args[2].clone(),
        },
        "remove-recording" => Operation::Remove {
            id: args[1].clone(),
        },
        _ => unreachable!(),
    };
    execute(operation, project.as_ref(), revision, root)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    operation: Operation,
    project: Option<&ProjectFile>,
    expected_revision: Option<u64>,
    explicit_root: Option<&Path>,
) -> std::result::Result<Value, ProjectError> {
    let project_required = || ProjectError::InvalidEdit("Choose a project".into());
    let invalid = ProjectError::InvalidEdit;
    // A path that is not in the project yet starts at the folder that the command got.
    let given = || match explicit_root {
        Some(path) => Some(RecordingRoot::new(path)),
        None => RecordingRoot::given_by_env(),
    };
    let root = || {
        given()
            .unwrap_or_else(RecordingRoot::from_env)
            .map_err(invalid)
    };
    let snapshot = project.map(ProjectFile::read).transpose()?;
    if let (Some(snapshot), Some(expected)) = (&snapshot, expected_revision)
        && snapshot.revision != expected
    {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    match operation {
        Operation::Browse { path } => {
            let entries = root()?.browse(&path).map_err(invalid)?;
            return Ok(json!({"path":path,"entries":entries}));
        }
        Operation::Probe { path } => {
            let prepared = root()?.prepare(&path).map_err(invalid)?;
            let mut result = json!({"source":prepared.source()});
            if let Some(warning) = prepared.matrix_warning() {
                result["warning"] = json!(warning);
            }
            return Ok(result);
        }
        _ => {}
    }
    let project = project.ok_or_else(project_required)?;
    let snapshot = snapshot.ok_or_else(project_required)?;
    let source = |id: &str| snapshot.document.recording(id).map_err(invalid);
    let kept = |given: Option<&Path>| {
        project
            .recording_root(&snapshot.document, given)
            .map_err(invalid)
    };
    let new_path = || given().map_or_else(|| kept(None), |root| root.map_err(invalid));
    let summaries = |document: &liris::Document| {
        document
            .recordings()
            .iter()
            .map(liris::recordings::RecordingSource::summary)
            .collect::<Vec<_>>()
    };
    let mut warning = None;
    let edit = match operation {
        Operation::List => {
            return Ok(json!({
                "revision":snapshot.revision,"recordings":summaries(&snapshot.document),
            }));
        }
        Operation::Status { id } => {
            let source = source(&id)?;
            let status = kept(explicit_root)?.status(source);
            return Ok(
                json!({"revision":snapshot.revision,"source":source.summary(),"status":status}),
            );
        }
        Operation::PreviewRelink { id, path } => {
            let preview = new_path()?.preview_relink(source(&id)?, &path);
            return Ok(json!({"revision":snapshot.revision,"preview":preview}));
        }
        Operation::Attach { path, id, matrix } => {
            let matrix = matrix.as_deref().unwrap_or("auto");
            let matrix = ColorMatrix::parse(matrix).map_err(invalid)?;
            let root = new_path()?;
            let prepared = match id {
                Some(id) => {
                    if source(&id).is_ok() {
                        return Err(invalid(format!("Recording ID {id} already exists")));
                    }
                    root.prepare_with_id(&path, &id)
                }
                None => root.prepare(&path),
            };
            let prepared = prepared.map_err(invalid)?.with_matrix(matrix);
            warning = prepared.matrix_warning();
            RecordingEdit::Attach(prepared)
        }
        Operation::Relink { id, path } => RecordingEdit::Relink(
            new_path()?
                .prepare_relink(source(&id)?, &path)
                .map_err(invalid)?,
        ),
        Operation::SetMatrix { id, matrix } => RecordingEdit::SetMatrix {
            id,
            matrix: ColorMatrix::parse(&matrix).map_err(invalid)?,
        },
        Operation::Remove { id } => RecordingEdit::Remove(id),
        _ => unreachable!(),
    };
    let saved = project.update(expected_revision, ProjectEdit::Recording(edit))?;
    let mut result = json!({"revision":saved.revision,"recordings":summaries(&saved.document)});
    if let Some(warning) = warning {
        result["warning"] = json!(warning);
    }
    Ok(result)
}
