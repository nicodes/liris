use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{PreparedSketchDesign, ProjectError, ProjectFile, SKETCH_DESIGN_MAX_BYTES};
use serde_json::{Value, json};

use super::publication::{Command, Options};
use crate::Result;

pub(crate) const MEDIA: &str = "application/vnd.sketch";
const LOSS: (&str, &str, bool, &[&str]) = ("allow-loss", "boolean", false, &["true", "false"]);
const SOURCE: (&str, &str) = ("source", "sketch-file-or-stdin");

pub(super) const COMMANDS: &[Command] = &[
    Command {
        verb: "inspect-sketch",
        action: "inspect",
        arguments: &[SOURCE],
        flags: &[],
        example: "design.sketch",
    },
    Command {
        verb: "import-sketch",
        action: "import",
        arguments: &[SOURCE],
        flags: &[LOSS],
        example: "design.json design.sketch",
    },
    Command {
        verb: "inspect-sketch-export",
        action: "preflight",
        arguments: &[],
        flags: &[],
        example: "design.json --if-revision 3",
    },
    Command {
        verb: "export-sketch",
        action: "export",
        arguments: &[("output", "sketch-file-or-stdout")],
        flags: &[LOSS],
        example: "design.json edited.sketch --if-revision 3",
    },
];

pub(crate) fn help() -> Value {
    json!({
        "commands":COMMANDS.iter().map(|command| command.verb).collect::<Vec<_>>(),
        "media_type":MEDIA,
        "maximum_bytes":SKETCH_DESIGN_MAX_BYTES,
        "scope":"Editable modern Sketch ZIP. Named artboards, groups, rectangles, ellipses, simple cubic paths, point text and embedded PNG or JPEG images. Multiple incoming pages are arranged vertically on one Canvas. Exports write one Sketch page.",
        "review":"Use inspect-sketch or inspect-sketch-export first. Exchanges with listed changes require --allow-loss true. Open creates a fresh native project. Exports accept --if-revision and protect existing destinations."
    })
}

fn load(source: &str) -> Result<PreparedSketchDesign> {
    fn read(reader: impl Read) -> Result<PreparedSketchDesign> {
        let mut bytes = Vec::new();
        reader
            .take(SKETCH_DESIGN_MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        PreparedSketchDesign::read(&bytes)
    }
    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| error.to_string())?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("Sketch input must be a regular file or stdin".into());
        }
        read(file)
    }
}

pub(crate) fn inspect(args: &[String]) -> Result<Option<Value>> {
    let [source] = args else {
        return Err("Expected liris canvas inspect-sketch INPUT.sketch|-".into());
    };
    Ok(Some(json!(load(source)?.report())))
}

pub(super) fn run(
    project: &ProjectFile,
    command: &Command,
    args: &[String],
    mut options: Options<'_>,
    expected: Option<u64>,
) -> Result<Option<Value>> {
    let allow_loss = if command.flags.is_empty() {
        false
    } else {
        match options.remove("--allow-loss") {
            None | Some("false") => false,
            Some("true") => true,
            _ => return Err("--allow-loss requires true or false".into()),
        }
    };
    if let Some(option) = options.keys().next() {
        return Err(format!("invalid Sketch option {option:?}"));
    }
    if command.action == "import" {
        if expected.is_some() {
            return Err("new Sketch projects do not accept a revision check".into());
        }
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
        let prepared = load(&args[0])?;
        let report = prepared.report().clone();
        let saved = project
            .create(prepared.into_document(allow_loss)?)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":saved.revision,"action":command.verb,"report":report}),
        ));
    }
    let saved = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|expected| expected != saved.revision) {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    if command.action == "preflight" {
        return Ok(Some(
            json!({"revision":saved.revision,"report":saved.document.sketch_design_report()?}),
        ));
    }
    if command.action != "export" {
        return Err("run inspect-sketch with a Sketch archive".into());
    }
    let target = &args[0];
    if target == "-" {
        let (bytes, report) = saved.document.export_sketch_design(allow_loss)?;
        if !report.warnings.is_empty() {
            crate::diagnostic(json!({"warnings":report.warnings}));
        }
        return crate::write_binary_stdout(&bytes);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sketch"))
    {
        return Err("Sketch output requires a .sketch filename or - for stdout".into());
    }
    let (bytes, report) = saved
        .write_sketch_design(path, allow_loss)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":saved.revision,"output":target,"bytes":bytes,"report":report}),
    ))
}
