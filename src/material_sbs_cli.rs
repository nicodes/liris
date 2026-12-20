use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{MAX_SBS_BYTES, MaterialSbsImport, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(super) const VERBS: &[&str] = &["read-sbs", "import-sbs", "read-material-sbs", "export-sbs"];

pub(super) fn help() -> Value {
    json!({
        "format":"Standalone UTF-8 Substance SBS XML package",
        "scope":"One editable material graph with an absolute nonnegative signed 32-bit seed; uniform RGB or grayscale, linear X/Y coordinate gradients, seeded random pixels with a constant maximum in 0..=1, two-stop linear RGB Gradient maps, clamped neutral-midpoint grayscale Levels, and OpenGL Normal with height in alpha disabled.",
        "outputs":["base-color","height","normal","roughness","metallic"],
        "workflow":["read-sbs","import-sbs","read-material-sbs","export-sbs"],
        "export":"Choose the sbs graph preset to start with compatible nodes. Use SBS ramp and normal methods, and set Levels gamma to 1.",
        "losses":"Explicit acceptance for color rounding, omitted annotations or normalized positions. Unsupported node types, shader programs, external dependencies, archives and binary materials are rejected.",
        "bypass":"Connected Levels nodes use the materialcraftDisabled bypass flag. Export requires --allow-loss true because other SBS readers may ignore it.",
        "limits":{"max_bytes":MAX_SBS_BYTES,"max_nodes":64,"max_links":128,"max_dag_depth":32},
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let project = argument("project", "project-file", true);
    let source = argument("source", "sbs-xml-file-or-stdin", true);
    let output = argument("output", "sbs-xml-file-or-stdout", true);
    let revision = option("if-revision", "nonnegative-integer", false);
    let allow = option("allow-loss", "boolean", false);
    let (args, options, behavior, syntax, example) = match verb {
        "read-sbs" => (
            vec![source],
            vec![],
            "Validate editable SBS and list diagnostics without writing a project.",
            "SOURCE.sbs|-",
            "stone.sbs",
        ),
        "import-sbs" => (
            vec![project, source],
            vec![revision, allow],
            "Open an SBS graph as a new project or attach to a revision of a project without a material.",
            "PROJECT SOURCE.sbs|- [--if-revision N] [--allow-loss true|false]",
            "stone.json stone.sbs",
        ),
        "read-material-sbs" => (
            vec![project],
            vec![revision],
            "Inspect whether the native graph can be exported as editable SBS.",
            "PROJECT [--if-revision N]",
            "stone.json",
        ),
        "export-sbs" => (
            vec![project, output],
            vec![revision, allow],
            "Write one editable SBS graph without replacing existing files.",
            "PROJECT OUTPUT.sbs|- [--if-revision N] [--allow-loss true|false]",
            "stone.json revised.sbs --if-revision 2",
        ),
        _ => return None,
    };
    Some(
        json!({"verb":verb,"arguments":args,"options":options,"behavior":behavior,"syntax":syntax,"examples":[format!("liris sculpt {verb} {example}")],"sbs":help()}),
    )
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let count = if matches!(verb, "import-sbs" | "export-sbs") {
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
    if !flags.len().is_multiple_of(2) || verb == "read-sbs" && !flags.is_empty() {
        return Err(format!("Invalid options. Run liris sculpt describe {verb}"));
    }
    let mut revision = None;
    let mut allow = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "invalid revision")?)
            }
            "--allow-loss" if allow.is_none() && verb != "read-material-sbs" => {
                allow = Some(
                    pair[1]
                        .parse::<bool>()
                        .map_err(|_| "--allow-loss expects true or false")?,
                );
            }
            _ => return Err(format!("unknown or repeated SBS option {}", pair[0])),
        }
    }
    let allow = allow.unwrap_or(false);
    if verb == "read-sbs" {
        return Ok(Some(read(&positionals[0])?.report()));
    }
    let project = ProjectFile::new(&positionals[0]);
    if verb == "import-sbs" {
        if revision.is_none() {
            project
                .check_new_destination()
                .map_err(|error| match error {
                    ProjectError::AlreadyExists(_) => {
                        "An existing project requires --if-revision N for SBS import".into()
                    }
                    _ => error.to_string(),
                })?;
        }
        let imported = read(&positionals[1])?;
        let mut info = imported.report();
        let saved = if let Some(revision) = revision {
            project.update(
                Some(revision),
                ProjectEdit::ImportMaterialSbs(imported, allow),
            )
        } else {
            project.create(imported.into_document(allow)?)
        }
        .map_err(|error| error.to_string())?;
        info["revision"] = json!(saved.revision);
        info["action"] = json!(verb);
        return Ok(Some(info));
    }
    let saved = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|expected| expected != saved.revision) {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    let mut info = saved.document.material_sbs_report()?;
    info["revision"] = json!(saved.revision);
    if verb == "read-material-sbs" {
        return Ok(Some(info));
    }
    let destination = &positionals[1];
    if destination == "-" {
        return write_binary_stdout(&saved.document.material_sbs(allow)?);
    }
    let path = Path::new(destination);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sbs"))
    {
        return Err("SBS export requires a .sbs destination or - for stdout".into());
    }
    let bytes = saved.document.material_sbs(allow)?;
    let count = saved
        .write_material_sbs(path, &bytes)
        .map_err(|error| error.to_string())?;
    info["output"] = json!(destination);
    info["bytes"] = json!(count);
    Ok(Some(info))
}

fn read(path: &str) -> Result<MaterialSbsImport> {
    fn bytes(reader: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        reader
            .take((MAX_SBS_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }
    let data = if path == "-" {
        bytes(io::stdin().lock())?
    } else {
        bytes(File::open(path).map_err(|error| format!("Cannot read {path}: {error}"))?)?
    };
    MaterialSbsImport::read(&data)
}
