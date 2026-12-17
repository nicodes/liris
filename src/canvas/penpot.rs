use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{PENPOT_MAX_BYTES, PreparedPenpot, ProjectEdit, ProjectFile, Snapshot};
use serde_json::{Value, json};

use crate::Result;

use super::publication::{Command, Options};

pub(crate) const MEDIA: &str = "application/vnd.penpot";
const SOURCE: (&str, &str) = ("source", "penpot-file-or-stdin");
const LOSS: (&str, &str, bool, &[&str]) = ("allow-loss", "boolean", false, &["true", "false"]);
const LIBRARY: (&str, &str, bool, &[&str]) = ("library-only", "boolean", false, &["true", "false"]);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "inspect-penpot",
        action: "inspect",
        arguments: &[SOURCE],
        flags: &[],
        example: "design.penpot",
    },
    Command {
        verb: "import-penpot",
        action: "import",
        arguments: &[SOURCE],
        flags: &[LOSS],
        example: "design.json design.penpot",
    },
    Command {
        verb: "inspect-penpot-place",
        action: "place-report",
        arguments: &[SOURCE],
        flags: &[LIBRARY],
        example: "design.json library.penpot --library-only true --if-revision 2",
    },
    Command {
        verb: "place-penpot",
        action: "place",
        arguments: &[SOURCE],
        flags: &[LOSS, LIBRARY],
        example: "design.json library.penpot --library-only true --if-revision 2",
    },
    Command {
        verb: "inspect-penpot-refresh",
        action: "refresh-report",
        arguments: &[SOURCE],
        flags: &[],
        example: "design.json library-v2.penpot --if-revision 3",
    },
    Command {
        verb: "refresh-penpot-library",
        action: "refresh",
        arguments: &[SOURCE],
        flags: &[LOSS],
        example: "design.json library-v2.penpot --if-revision 3",
    },
    Command {
        verb: "inspect-penpot-export",
        action: "preflight",
        arguments: &[],
        flags: &[],
        example: "design.json --if-revision 3",
    },
    Command {
        verb: "export-penpot",
        action: "export",
        arguments: &[("output", "penpot-file-or-stdout")],
        flags: &[LOSS],
        example: "design.json exchange.penpot --if-revision 3",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command|command.verb).collect::<Vec<_>>(),
        "maximum_bytes":PENPOT_MAX_BYTES,
        "media_type":MEDIA,
        "scope":"Editable Penpot 2.x ZIP with geometry, named screens, basic flex layout, local components and compatible variants, color token modes and paint bindings, point text and simple prototype links.",
        "library_only":"Place editable local component sources and color tokens from a Penpot archive and remember their source for an explicit refresh. Collisions require resolution before placement.",
        "refresh":"Preview a newer archive from that same Penpot file with inspect-penpot-refresh. Save with refresh-penpot-library and a matching revision. Existing roles and links must remain compatible. Local instance overrides and locally changed color values are kept. To track an older imported copy, supply its original archive once before supplying the replacement.",
        "losses":"Inspect first. Penpot exchange with warnings requires --allow-loss true.",
        "revision":"Placement requires --if-revision and commits one undoable edit. Exports accept --if-revision. Import creates a fresh project and never replaces an existing file."
    })
}

fn read(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(PENPOT_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > PENPOT_MAX_BYTES {
        return Err("Penpot input exceeds the 16 MiB limit".into());
    }
    Ok(bytes)
}

fn load(source: &str, library_only: bool) -> Result<PreparedPenpot> {
    let bytes = if source == "-" {
        read(io::stdin().lock())?
    } else {
        let file = File::open(source).map_err(|error| error.to_string())?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("Penpot input must be a regular file or stdin".into());
        }
        read(file)?
    };
    PreparedPenpot::read(&bytes, library_only)
}

fn current(project: &ProjectFile, expected: Option<u64>) -> Result<Snapshot> {
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(liris::ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    Ok(snapshot)
}

pub(crate) fn inspect(args: &[String]) -> Result<Option<Value>> {
    let [source] = args else {
        return Err("Expected liris canvas inspect-penpot INPUT.penpot|-".into());
    };
    Ok(Some(json!(load(source, false)?.report())))
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    mut options: Options<'_>,
    revision: Option<u64>,
) -> Result<Option<Value>> {
    if let Some(option) = options.keys().find(|name| {
        !command
            .flags
            .iter()
            .any(|(flag, _, _, _)| name.strip_prefix("--") == Some(*flag))
    }) {
        return Err(format!("invalid Penpot option {option:?}"));
    }
    let allow_loss = flag(&mut options, "--allow-loss")?;
    let library_only = flag(&mut options, "--library-only")?;
    match command.action {
        "import" => {
            if revision.is_some() {
                return Err("new Penpot imports do not accept a revision check".into());
            }
            project
                .check_new_destination()
                .map_err(|error| error.to_string())?;
            let source = load(&args[0], false)?;
            let report = source.report().clone();
            let data = project
                .create(source.document(allow_loss)?)
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":data.revision,"action":command.verb,"report":report}),
            ))
        }
        "place-report" | "place" => {
            if command.action == "place" && revision.is_none() {
                return Err("Penpot placement requires --if-revision".into());
            }
            let snapshot = current(project, revision)?;
            let source = load(&args[0], library_only)?;
            let report = source.placement_report(&snapshot.document);
            if command.action == "place-report" {
                return Ok(Some(json!({
                    "revision":snapshot.revision,"report":report,"collisions":source.collisions(&snapshot.document)
                })));
            }
            let saved = project
                .update(
                    revision,
                    ProjectEdit::PlacePenpot(Box::new(source), allow_loss),
                )
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":saved.revision,"action":command.verb,"report":report}),
            ))
        }
        "refresh-report" | "refresh" => {
            if command.action == "refresh" && revision.is_none() {
                return Err("Penpot library refresh requires --if-revision".into());
            }
            let snapshot = current(project, revision)?;
            let source = load(&args[0], true)?;
            let report = source.preview_library_refresh(&snapshot.document)?;
            if command.action == "refresh-report" {
                return Ok(Some(json!({"revision":snapshot.revision,"refresh":report})));
            }
            let saved = project
                .update(
                    revision,
                    ProjectEdit::RefreshPenpotLibrary(Box::new(source), allow_loss),
                )
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":saved.revision,"action":command.verb,"refresh":report}),
            ))
        }
        "preflight" | "export" => {
            let snapshot = current(project, revision)?;
            if command.action == "preflight" {
                return Ok(Some(
                    json!({"revision":snapshot.revision,"report":snapshot.document.penpot_report()?}),
                ));
            }
            if args[0] == "-" {
                let (bytes, report) = snapshot.document.export_penpot(allow_loss)?;
                if !report.warnings.is_empty() {
                    crate::diagnostic(json!({"warnings":report.warnings}));
                }
                return crate::write_binary_stdout(&bytes);
            }
            let (bytes, report) = snapshot
                .write_penpot(Path::new(&args[0]), allow_loss)
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":args[0],"bytes":bytes,"report":report}),
            ))
        }
        _ => Err("run inspect-penpot with a Penpot archive".into()),
    }
}

fn flag(options: &mut Options<'_>, name: &str) -> Result<bool> {
    match options.remove(name) {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(format!("{name} requires true or false")),
    }
}
