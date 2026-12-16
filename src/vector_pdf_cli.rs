use std::{collections::BTreeMap, path::Path};

use liris::{
    PDF_IMPORT_MAX_BYTES, PreparedVectorPdf, ProjectEdit, ProjectError, ProjectFile, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, read_source, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "inspect-vector-pdf",
    "import-vector-pdf",
    "place-vector-pdf",
    "inspect-vector-pdf-export",
    "export-vector-pdf",
];

pub(crate) fn help() -> Value {
    json!({
        "commands": VERBS,
        "format":"Classic PDF 1.0–1.7 cross references and the same portable vector content in PDF-compatible AI. Each drawing unit is one PDF point.",
        "import":"Inspect one-based page numbers, geometry and omissions first. Import starts a native drawing. Place adds a cropped page as one editable group and requires an expected revision.",
        "export":"Inspect the selected artboard or all artboards. Export produces real PDF paths and common extended RGB linear/radial gradients. The .ai form contains portable PDF artwork; Illustrator private editing information is absent.",
        "unsupported":["legacy PostScript AI","xref/object streams","raster images","unconverted PDF fonts","arbitrary color spaces, shadings, filters and blend modes"],
        "input_bytes":PDF_IMPORT_MAX_BYTES
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let project = || argument("project", "project-file", true);
    let source = || argument("source", "PDF-or-AI-file-or-stdin", true);
    let board = || option("board", "artboard-id", false);
    let page = || option("page", "one-based-page", false);
    let consent = || option("allow-loss", "boolean", false);
    let (syntax, arguments, options, example) = match verb {
        "inspect-vector-pdf" => (
            "SOURCE.pdf|SOURCE.ai|- [--page N]",
            vec![source()],
            vec![page()],
            "motif.ai --page 1",
        ),
        "import-vector-pdf" => (
            "NEW_PROJECT SOURCE.pdf|SOURCE.ai|- [--page N] [--allow-loss BOOL]",
            vec![project(), source()],
            vec![page(), consent()],
            "motif.json motif.ai --allow-loss true",
        ),
        "place-vector-pdf" => (
            "PROJECT SOURCE.pdf|SOURCE.ai|- GROUP [--page N] [--x X] [--y Y] [--allow-loss BOOL] --if-revision N",
            vec![project(), source(), argument("group", "new-group-id", true)],
            vec![
                page(),
                option("x", "drawing-units", false),
                option("y", "drawing-units", false),
                consent(),
                option("if-revision", "nonnegative-integer", true),
            ],
            "poster.json motif.pdf badge --x 30 --y 18 --if-revision 4",
        ),
        "inspect-vector-pdf-export" => (
            "PROJECT [--board ID | --all true] [--if-revision N]",
            vec![project()],
            vec![
                board(),
                option("all", "boolean", false),
                option("if-revision", "nonnegative-integer", false),
            ],
            "poster.json --board main",
        ),
        "export-vector-pdf" => (
            "PROJECT OUTPUT.pdf|OUTPUT.ai|- [--format pdf|ai] [--board ID | --all true] [--allow-loss BOOL] [--if-revision N]",
            vec![
                project(),
                argument("output", "new-PDF-or-AI-file-or-stdout", true),
            ],
            vec![
                option("format", "pdf|ai", false),
                board(),
                option("all", "boolean", false),
                consent(),
                option("if-revision", "nonnegative-integer", false),
            ],
            "poster.json output.pdf --board main",
        ),
        _ => return None,
    };
    Some(
        json!({"verb":verb,"syntax":syntax,"arguments":arguments,"options":options,
        "examples":[format!("liris draw {verb} {example}")],"vector_pdf":help()}),
    )
}

fn split(args: &[String]) -> Result<(&[String], BTreeMap<&str, &str>)> {
    let at = args
        .iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(args.len());
    let (pos, tail) = args.split_at(at);
    if tail.len() % 2 != 0 {
        return Err("Draw PDF options require flag/value pairs".into());
    }
    let mut flags = BTreeMap::new();
    for pair in tail.chunks_exact(2) {
        if !pair[0].starts_with("--") || flags.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err("invalid or repeated Draw PDF option".into());
        }
    }
    Ok((pos, flags))
}

fn boolean(flags: &mut BTreeMap<&str, &str>, key: &str) -> Result<bool> {
    flags
        .remove(key)
        .map(str::parse)
        .transpose()
        .map(|value| value.unwrap_or(false))
        .map_err(|_| format!("{key} expects true or false"))
}

fn complete(flags: BTreeMap<&str, &str>) -> Result<()> {
    if let Some(key) = flags.keys().next() {
        return Err(format!("unsupported Draw PDF option {key:?}"));
    }
    Ok(())
}

fn revision(flags: &mut BTreeMap<&str, &str>) -> Result<Option<u64>> {
    flags
        .remove("--if-revision")
        .map(str::parse)
        .transpose()
        .map_err(|_| "--if-revision expects a nonnegative integer".into())
}

fn input(source: &str, page: usize) -> Result<PreparedVectorPdf> {
    if source != "-"
        && !Path::new(source)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf") || ext.eq_ignore_ascii_case("ai"))
    {
        return Err("editable Draw PDF source requires a .pdf or .ai filename, or stdin".into());
    }
    PreparedVectorPdf::read(
        read_source(source, PDF_IMPORT_MAX_BYTES, "PDF illustration")?,
        page,
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (pos, mut flags) = split(args)?;
    let invalid = || {
        format!(
            "Expected liris draw {verb} {}",
            describe(verb).expect("Draw PDF verb")["syntax"]
                .as_str()
                .unwrap_or_default()
        )
    };
    match (verb, pos) {
        ("inspect-vector-pdf", [source]) => {
            let page = page(&mut flags)?;
            complete(flags)?;
            Ok(Some(input(source, page)?.report().clone()))
        }
        ("import-vector-pdf", [target, source]) => {
            let page = page(&mut flags)?;
            let allowed = boolean(&mut flags, "--allow-loss")?;
            complete(flags)?;
            let project = ProjectFile::new(target);
            project
                .check_new_destination()
                .map_err(|error| error.to_string())?;
            let input = input(source, page)?;
            let report = input.report().clone();
            let snapshot = project
                .create(input.into_document(allowed)?)
                .map_err(|error| error.to_string())?;
            Ok(Some(json!({"revision":snapshot.revision,"import":report})))
        }
        ("place-vector-pdf", [target, source, group]) => {
            let page = page(&mut flags)?;
            let allowed = boolean(&mut flags, "--allow-loss")?;
            let expected = revision(&mut flags)?.ok_or("placement requires --if-revision")?;
            let x = flags
                .remove("--x")
                .map(|value| finite_number(value, "--x"))
                .transpose()?
                .unwrap_or(0.0);
            let y = flags
                .remove("--y")
                .map(|value| finite_number(value, "--y"))
                .transpose()?
                .unwrap_or(0.0);
            complete(flags)?;
            let prepared = input(source, page)?;
            let report = prepared.report().clone();
            let snapshot = ProjectFile::new(target)
                .update(
                    Some(expected),
                    ProjectEdit::PlaceVectorPdf(Box::new(prepared), group.clone(), x, y, allowed),
                )
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"group":group,"import":report}),
            ))
        }
        ("inspect-vector-pdf-export", [target]) => {
            let target = read(target, revision(&mut flags)?)?;
            let board = flags.remove("--board");
            let all = boolean(&mut flags, "--all")?;
            complete(flags)?;
            let (_, mut report) = target.document.export_vector_pdf(board, all)?;
            report["revision"] = json!(target.revision);
            Ok(Some(report))
        }
        ("export-vector-pdf", [target, output]) => {
            let target = read(target, revision(&mut flags)?)?;
            let board = flags.remove("--board");
            let all = boolean(&mut flags, "--all")?;
            let allowed = boolean(&mut flags, "--allow-loss")?;
            let ext = Path::new(output)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase);
            let format = flags.remove("--format").or(ext.as_deref()).unwrap_or("pdf");
            if !matches!(format, "pdf" | "ai") || output != "-" && ext.as_deref() != Some(format) {
                return Err(
                    "Draw illustration export needs a matching .pdf or .ai filename, or stdout"
                        .into(),
                );
            }
            complete(flags)?;
            let (data, mut report) = target.document.export_vector_pdf(board, all)?;
            require_export_consent(&report, allowed)?;
            if output == "-" {
                crate::diagnostic(
                    json!({"revision":target.revision,"format":format,"export":report}),
                );
                return write_binary_stdout(&data);
            }
            target
                .write_vector_pdf_data(Path::new(output), &data)
                .map_err(|error| error.to_string())?;
            report["output"] = json!(output);
            report["revision"] = json!(target.revision);
            report["format"] = json!(format);
            report["pdf_compatible"] = json!(true);
            Ok(Some(report))
        }
        _ => Err(invalid()),
    }
}

fn read(target: &str, expected: Option<u64>) -> Result<Snapshot> {
    let snapshot = ProjectFile::new(target)
        .read()
        .map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    Ok(snapshot)
}

fn page(flags: &mut BTreeMap<&str, &str>) -> Result<usize> {
    flags
        .remove("--page")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "--page expects a one-based integer".into())
        .map(|ordinal| ordinal.unwrap_or(1))
}

pub(crate) fn require_export_consent(report: &Value, allowed: bool) -> Result<()> {
    if !allowed
        && report["warnings"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    {
        return Err(
            "PDF illustration export has reported losses; inspect the export before allowing them"
                .into(),
        );
    }
    Ok(())
}
