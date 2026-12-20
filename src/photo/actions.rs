use std::{
    io::{self, Read},
    path::Path,
};

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    photo_action::{Definition, Edit, MAX_ACTIONS, MAX_PIXEL_STEPS, MAX_STEPS},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const MAX_BODY: usize = 8 * 1024;
pub(crate) const VERBS: &[&str] = &[
    "list-actions",
    "read-action",
    "save-action",
    "remove-action",
    "preview-action",
    "replay-action",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub revision: u64,
    pub operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    List,
    Read {
        id: String,
    },
    Save {
        definition: Definition,
        #[serde(default)]
        replace: bool,
    },
    Remove {
        id: String,
    },
    Preview {
        id: String,
        target: String,
        #[serde(default)]
        view: View,
    },
    Replay {
        id: String,
        target: String,
    },
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum View {
    Before,
    #[default]
    Result,
}

pub(crate) enum Output {
    Json(Value),
    Png(Vec<u8>),
}

pub(crate) fn execute(
    project: &ProjectFile,
    request: Request,
) -> std::result::Result<Output, ProjectError> {
    let snapshot = project.read()?;
    let revision = request.revision;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    let doc = &snapshot.document;
    let invalid = ProjectError::InvalidEdit;
    let edit = match request.operation {
        Operation::List => {
            return Ok(Output::Json(
                json!({"revision":revision,"actions":doc.photo_action_definitions()}),
            ));
        }
        Operation::Read { id } => {
            return Ok(Output::Json(json!(
                doc.photo_action_definition(&id).map_err(invalid)?
            )));
        }
        Operation::Preview { id, target, view } => {
            doc.photo_action_definition(&id).map_err(invalid)?;
            let png = match view {
                View::Before => doc
                    .photo_action_target_png(&target)
                    .map_err(invalid)?
                    .to_vec(),
                View::Result => doc
                    .preview_photo_action(&id, &target)
                    .map_err(invalid)?
                    .photo_action_target_png(&target)
                    .map_err(invalid)?
                    .to_vec(),
            };
            return Ok(Output::Png(png));
        }
        Operation::Save {
            definition,
            replace,
        } => Edit::Save {
            action: definition,
            replace,
        },
        Operation::Remove { id } => Edit::Remove { id },
        Operation::Replay { id, target } => Edit::Replay { id, target },
    };
    let saved = project.update(Some(revision), ProjectEdit::PhotoAction(edit))?;
    Ok(Output::Json(json!({"revision":saved.revision})))
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let id = argument("id", "photo-action-id", true);
    let target = argument("layer", "editable-raster-layer-id", true);
    let (suffix, behavior, example) = match verb {
        "list-actions" => (
            "",
            "Read all ordered definitions saved in this project.",
            "photo.json --if-revision 0",
        ),
        "read-action" => {
            arguments.push(id);
            (
                " ID",
                "Read one portable version 1 JSON definition, suitable for saving in another project.",
                "photo.json dusk --if-revision 1 > dusk.json",
            )
        }
        "save-action" => {
            options.push(option("spec", "json-or-stdin", true));
            options.push(option("replace", "boolean", false));
            (
                " --spec JSON|- [--replace true|false]",
                "Save a portable action definition. Explicitly replace an existing stable ID to revise names or steps.",
                r#"photo.json --spec '{"version":1,"id":"dusk","name":"Dusk proof","steps":[{"kind":"exposure","stops":-0.5},{"kind":"posterize","levels":8}]}' --if-revision 0"#,
            )
        }
        "remove-action" => {
            arguments.push(id);
            (
                " ID",
                "Remove one saved definition in an undoable edit.",
                "photo.json dusk --if-revision 1",
            )
        }
        "preview-action" => {
            arguments.extend([id, target, argument("output", "png-path-or-stdout", true)]);
            options.push(json!({"name":"--view","required":false,"type":"enum","values":["before","result"],"default":"result"}));
            (
                " ID LAYER OUTPUT.png|- [--view before|result]",
                "Read the saved source raster or the privately evaluated result as PNG; the project remains unchanged.",
                "photo.json dusk image proof.png --if-revision 1",
            )
        }
        "replay-action" => {
            arguments.extend([id, target]);
            (
                " ID LAYER",
                "Apply the saved steps to one explicit editable raster, atomically, in one undo step.",
                "photo.json dusk image --if-revision 1",
            )
        }
        _ => return None,
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris photo {verb} PROJECT{suffix} --if-revision N"),
        "behavior":behavior,"arguments":arguments,"options":options,
        "examples":[format!("liris photo {verb} {example}")],
        "steps":["exposure","posterize","threshold","desaturate","invert"],
        "limits":{"actions":MAX_ACTIONS,"steps_per_action":MAX_STEPS,"adjusted_source_pixels_per_batch":MAX_PIXEL_STEPS},
        "scope":"Project-local names. Transfer only the portable definition. No recording, scripts, linked files, or conversion from external action formats."}),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let bad = || format!("Invalid arguments. Run liris photo describe {verb}");
    let [path, args @ ..] = args else {
        return Err(bad());
    };
    let cut = args
        .iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(args.len());
    let (positionals, flags) = args.split_at(cut);
    if !flags.len().is_multiple_of(2) {
        return Err(bad());
    }
    let mut revision = None;
    let mut definition = None;
    let mut replace = None;
    let mut view = None;
    for flag in flags.chunks_exact(2) {
        let value = &flag[1];
        match flag[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| bad())?)
            }
            "--spec" if verb == "save-action" && definition.is_none() => {
                let bytes = if value == "-" {
                    let mut bytes = Vec::new();
                    io::stdin()
                        .lock()
                        .take(MAX_BODY as u64 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| e.to_string())?;
                    bytes
                } else {
                    value.as_bytes().to_vec()
                };
                if bytes.len() > MAX_BODY {
                    return Err("Photo action JSON exceeds 8 KiB".into());
                }
                definition = Some(serde_json::from_slice(&bytes).map_err(|e| e.to_string())?);
            }
            "--replace" if verb == "save-action" && replace.is_none() => {
                replace = Some(value.parse().map_err(|_| bad())?)
            }
            "--view" if verb == "preview-action" && view.is_none() => {
                view = Some(match value.as_str() {
                    "before" => View::Before,
                    "result" => View::Result,
                    _ => return Err(bad()),
                })
            }
            _ => return Err(bad()),
        }
    }
    let mut output = None;
    let operation = match (verb, positionals) {
        ("list-actions", []) => Operation::List,
        ("read-action", [id]) => Operation::Read { id: id.clone() },
        ("save-action", []) => Operation::Save {
            definition: definition.ok_or_else(bad)?,
            replace: replace.unwrap_or(false),
        },
        ("remove-action", [id]) => Operation::Remove { id: id.clone() },
        ("preview-action", [id, target, path]) => {
            output = Some(path);
            Operation::Preview {
                id: id.clone(),
                target: target.clone(),
                view: view.unwrap_or_default(),
            }
        }
        ("replay-action", [id, target]) => Operation::Replay {
            id: id.clone(),
            target: target.clone(),
        },
        _ => return Err(bad()),
    };
    let revision = revision.ok_or("Photo actions require --if-revision")?;
    let project = ProjectFile::new(path);
    match execute(
        &project,
        Request {
            revision,
            operation,
        },
    )
    .map_err(|e| e.to_string())?
    {
        Output::Json(value) => Ok(Some(value)),
        Output::Png(bytes) => {
            let output = output.expect("preview supplies an output");
            if output == "-" {
                return crate::write_binary_stdout(&bytes);
            }
            crate::jpeg_cli::check_extension(output, false)?;
            liris::write_photo_action_preview(Path::new(output), &bytes)
                .map_err(|e| e.to_string())?;
            Ok(Some(
                json!({"revision":revision,"format":"png","bytes":bytes.len(),"output":output}),
            ))
        }
    }
}
