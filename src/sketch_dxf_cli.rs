use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{MAX_DXF_BYTES, ProjectEdit, ProjectError, ProjectFile, SketchDxfImport};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(super) const VERBS: &[&str] = &["read-dxf", "import-dxf", "read-sketch-dxf", "export-dxf"];

pub(super) fn help() -> Value {
    json!({
        "format":"UTF-8 or ASCII text DXF",
        "workspace":"Sculpt drafting",
        "scope":"Planar model-space LINE, CIRCLE, closed axis-aligned rectangular LWPOLYLINE, named primitive blocks and uniform INSERT, single-family patterned section HATCH, and horizontal, vertical or aligned DIMENSION.",
        "units":"$INSUNITS controls physical scale. Millimetres, centimetres and inches retain their display units. Some other units convert to millimetres. Unitless drawings require explicit acceptance of millimetres.",
        "losses":"Read-only preflight lists normalization and losses. Recognized fidelity losses require --allow-loss true. Unsupported model geometry stops exchange. Native driving constraints, plot setup and unsupported styling do not exchange.",
        "max_input_bytes":MAX_DXF_BYTES,
        "workflows":{
            "import":["read-dxf","import-dxf"],
            "export":["read-sketch-dxf","export-dxf"]
        }
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let file = argument("file", "project-file", true);
    let source = argument("source", "text-dxf-file-or-stdin", true);
    let output = argument("output", "text-dxf-file-or-stdout", true);
    let revision = option("if-revision", "nonnegative-integer", false);
    let allow = option("allow-loss", "boolean", false);
    let (syntax, args, options, behavior, example) = match verb {
        "read-dxf" => (
            "SOURCE.dxf|-",
            vec![source],
            vec![],
            "Inspect a DXF drawing and list any losses without writing a project.",
            "panel.dxf",
        ),
        "import-dxf" => (
            "FILE SOURCE.dxf|- [--if-revision N] [--allow-loss true|false]",
            vec![file, source],
            vec![revision, allow],
            "Open as a new project, or attach in one undoable edit to an existing project without a sketch using its revision.",
            "draft.json panel.dxf",
        ),
        "read-sketch-dxf" => (
            "FILE [--if-revision N]",
            vec![file],
            vec![revision],
            "Preflight the sketch's model-space DXF export without making a file.",
            "draft.json",
        ),
        "export-dxf" => (
            "FILE OUTPUT.dxf|- [--if-revision N] [--allow-loss true|false]",
            vec![file, output],
            vec![revision, allow],
            "Write an editable text DXF from one saved revision. Existing outputs are protected.",
            "draft.json revised.dxf --if-revision 3",
        ),
        _ => return None,
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris sculpt {verb} {syntax}"),"arguments":args,"options":options,"behavior":behavior,"examples":[format!("liris sculpt {verb} {example}")],"dxf":help()}),
    )
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let count = if matches!(verb, "export-dxf" | "import-dxf") {
        2
    } else {
        1
    };
    if args.len() < count {
        return Err(format!(
            "Missing arguments. Run liris sculpt describe {verb}"
        ));
    }
    let (positionals, flags) = args.split_at(count);
    if !flags.len().is_multiple_of(2) || verb == "read-dxf" && !flags.is_empty() {
        return Err(format!("Invalid options. Run liris sculpt describe {verb}"));
    }
    let mut revision = None;
    let mut loss = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--allow-loss" if loss.is_none() && verb != "read-sketch-dxf" => {
                loss = Some(
                    pair[1]
                        .parse::<bool>()
                        .map_err(|_| "--allow-loss expects true or false")?,
                );
            }
            _ => return Err(format!("Unknown or repeated option {}", pair[0])),
        }
    }
    let allow_loss = loss.unwrap_or(false);
    if verb == "read-dxf" {
        return Ok(Some(read(&positionals[0])?.report()));
    }
    let project = ProjectFile::new(&positionals[0]);
    if verb == "import-dxf" {
        if revision.is_none() {
            project
                .check_new_destination()
                .map_err(|error| match error {
                    ProjectError::AlreadyExists(_) => {
                        "An existing project requires --if-revision N for DXF import".into()
                    }
                    _ => error.to_string(),
                })?;
        }
        let imported = read(&positionals[1])?;
        let mut report = imported.report();
        let applied = if let Some(revision) = revision {
            project.update(
                Some(revision),
                ProjectEdit::ImportSketchDxf(imported, allow_loss),
            )
        } else {
            project.create(imported.into_document(allow_loss)?)
        }
        .map_err(|error| error.to_string())?;
        report["revision"] = json!(applied.revision);
        report["action"] = json!("import-dxf");
        return Ok(Some(report));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "read-sketch-dxf" {
        let mut report = snapshot.document.sketch_dxf_report()?;
        report["revision"] = json!(snapshot.revision);
        return Ok(Some(report));
    }
    let target = &positionals[1];
    if target == "-" {
        return write_binary_stdout(&snapshot.document.export_sketch_dxf(allow_loss)?);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dxf"))
    {
        return Err("DXF export requires a .dxf destination or - for stdout".into());
    }
    let mut report = snapshot.document.sketch_dxf_report()?;
    let bytes = snapshot
        .write_sketch_dxf(path, allow_loss)
        .map_err(|error| error.to_string())?;
    report["revision"] = json!(snapshot.revision);
    report["bytes"] = json!(bytes);
    report["output"] = json!(target);
    Ok(Some(report))
}

fn read(path: &str) -> Result<SketchDxfImport> {
    fn bytes(source: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        source
            .take((MAX_DXF_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }
    let payload = if path == "-" {
        bytes(io::stdin().lock())?
    } else {
        bytes(File::open(path).map_err(|error| format!("Cannot read {path}: {error}"))?)?
    };
    SketchDxfImport::read(&payload)
}
