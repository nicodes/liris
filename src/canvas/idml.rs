use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{IDML_MAX_BYTES, PreparedIdml, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use super::publication::{Command, Options};
use crate::Result;

pub(crate) const MEDIA: &str = "application/vnd.adobe.indesign-idml-package";
const SOURCE: (&str, &str) = ("source", "idml-file-or-stdin");
const LOSS: (&str, &str, bool, &[&str]) = ("allow-loss", "boolean", false, &["true", "false"]);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "inspect-idml",
        action: "inspect",
        arguments: &[SOURCE],
        flags: &[],
        example: "book.idml",
    },
    Command {
        verb: "import-idml",
        action: "import",
        arguments: &[SOURCE],
        flags: &[LOSS],
        example: "book.json book.idml",
    },
    Command {
        verb: "place-idml",
        action: "place",
        arguments: &[SOURCE],
        flags: &[LOSS],
        example: "book.json book.idml --if-revision 2",
    },
    Command {
        verb: "inspect-idml-export",
        action: "preflight",
        arguments: &[],
        flags: &[],
        example: "book.json --if-revision 3",
    },
    Command {
        verb: "export-idml",
        action: "export",
        arguments: &[("output", "idml-file-or-stdout")],
        flags: &[LOSS],
        example: "book.json proof.idml --if-revision 3",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command|command.verb).collect::<Vec<_>>(),
        "maximum_bytes":IDML_MAX_BYTES,
        "media_type":MEDIA,
        "scope":"Editable uniform-size publication pages, facing spreads, simple parent artwork, ordered text threads, plain Unicode text with line breaks, basic paragraph styles, and top-level rectangle and ellipse artwork.",
        "losses":"Inspect source or project first. If the report contains warnings, exchange requires --allow-loss true. Linked graphics, unsafe ZIP paths and invalid thread links are refused.",
        "revision":"Placing IDML into an existing project is one undoable revision. The project must have no publication. Import creates a new project and output paths never overwrite existing files."
    })
}

pub(crate) fn inspect(args: &[String]) -> Result<Option<Value>> {
    let [source] = args else {
        return Err("Expected liris canvas inspect-idml INPUT.idml|-".into());
    };
    let prepared = load(source)?;
    prepared.validate()?;
    Ok(Some(json!(prepared.report())))
}

fn load(source: &str) -> Result<PreparedIdml> {
    let bytes = if source == "-" {
        read(io::stdin().lock())?
    } else {
        let file = File::open(source).map_err(|error| error.to_string())?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("IDML input must be a regular file or stdin".into());
        }
        read(file)?
    };
    PreparedIdml::read(&bytes)
}

fn read(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(IDML_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > IDML_MAX_BYTES {
        return Err("IDML input exceeds 16 MiB".into());
    }
    Ok(bytes)
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    mut options: Options<'_>,
    revision: Option<u64>,
) -> Result<Option<Value>> {
    let allow = match options.remove("--allow-loss") {
        None | Some("false") => false,
        Some("true") => true,
        _ => return Err("--allow-loss requires true or false".into()),
    };
    if let Some(flag) = options.keys().next() {
        return Err(format!("invalid IDML option {flag:?}"));
    }
    match command.action {
        "import" | "place" => {
            let source = load(&args[0])?;
            let report = source.report();
            let snapshot = if command.action == "import" {
                if revision.is_some() {
                    return Err("new IDML imports do not accept a revision check".into());
                }
                project.check_new_destination().map_err(|e| e.to_string())?;
                project.create(source.document(allow)?)
            } else {
                project.update(revision, ProjectEdit::PlaceIdml(source, allow))
            }
            .map_err(|e| e.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"action":command.verb,"report":report}),
            ))
        }
        "preflight" | "export" => {
            let snapshot = project.read().map_err(|e| e.to_string())?;
            if revision.is_some_and(|revision| revision != snapshot.revision) {
                return Err(liris::ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }
                .to_string());
            }
            if command.action == "preflight" {
                return Ok(Some(
                    json!({"revision":snapshot.revision,"report":snapshot.document.idml_export_report()?}),
                ));
            }
            let target = &args[0];
            if target == "-" {
                let (bytes, report) = snapshot.document.export_idml(allow)?;
                if !report.warnings.is_empty() {
                    eprintln!("{}", json!({"warnings":report.warnings}));
                }
                return crate::write_binary_stdout(&bytes);
            }
            let (bytes, report) = snapshot
                .write_idml(Path::new(target), allow)
                .map_err(|e| e.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":target,"bytes":bytes,"report":report}),
            ))
        }
        _ => Err("run inspect-idml with an IDML source file".into()),
    }
}
