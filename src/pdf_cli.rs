use std::{collections::BTreeMap, io::ErrorKind, path::Path};

use liris::{
    Document, EditBatch, PDF_IMPORT_MAX_BYTES, PDF_MAX_ANNOTATIONS, PDF_MAX_LOCATIONS,
    PDF_MAX_PAGES, PDF_MAX_QUERY_BYTES, PdfInput, ProjectEdit, ProjectError, ProjectFile, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, read_source, write_binary_stdout};

pub(super) const VERBS: &[&str] = &[
    "import-pdf",
    "read-pdf",
    "search-pdf",
    "move-pdf-page",
    "rotate-pdf-page",
    "remove-pdf-page",
    "set-pdf-annotation",
    "remove-pdf-annotation",
    "save-pdf-location",
    "remove-pdf-location",
    "export-pdf",
];

pub(super) fn help() -> Value {
    json!({
        "import":"Static PDF 1.0–1.7 with a classic cross-reference table, generation-zero objects, and a valid page tree. Imports from a PDF file or stdin. Existing native projects require explicit replacement of their PDF.",
        "edit":"Stable source page IDs survive moves and quarter-turn rotations. Page positions and search hit numbers start at 1. Removing a page also removes its annotations and saved locations from the active document. Undo restores them.",
        "search":"Case-insensitive, whitespace-normalized matches from supported simple font text. Reports missing or simplified content per page. Search locations save a result's source coordinates and stable page ID.",
        "positions":"Rectangles are X0,Y0,X1,Y1 in points from the unrotated crop's top-left, increasing right and down. Reads report both source bounds and quarter-turned display bounds.",
        "preview":"Local SVG preview supports simple vector paint, common uncompressed or Flate image streams, JPEG images, and simple-font text. Complex graphics, unsupported encodings, and scanned pages have limited or unavailable preview/search.",
        "export":"Writes a standalone PDF. Preserves retained page content and resource streams byte-for-byte. Emits editable Text notes and rectangular Highlight annotations.",
        "unsupported":["encryption","active actions","external streams","interactive forms","incremental and hybrid xrefs","object streams","PDF 2.0","OCR"],
        "limits":{"input_bytes":PDF_IMPORT_MAX_BYTES,"pages":PDF_MAX_PAGES,"annotations":PDF_MAX_ANNOTATIONS,
            "locations":PDF_MAX_LOCATIONS,"query_bytes":PDF_MAX_QUERY_BYTES},
        "batch_example":[{"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-5","degrees":90}}]
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let file = argument("file", "project-file", true);
    let page = || argument("page", "stable-pdf-page-id", true);
    let id = || argument("id", "pdf-item-id", true);
    let page_option = || option("page", "stable-pdf-page-id", false);
    let (arguments, mut options, syntax, example) = match verb {
        "import-pdf" => (
            vec![file, argument("source", "pdf-file-or-stdin", true)],
            vec![option("replace", "true|false", false)],
            "FILE SOURCE.pdf|- [--replace BOOL]",
            "field.json notes.pdf",
        ),
        "read-pdf" => (
            vec![file],
            vec![page_option()],
            "FILE [--page ID]",
            "field.json --page page-5",
        ),
        "search-pdf" => (
            vec![file, argument("query", "plain-text", true)],
            vec![page_option()],
            "FILE QUERY [--page ID]",
            "field.json 'Repeat marker'",
        ),
        "move-pdf-page" => (
            vec![file, page()],
            vec![option("to", "one-based-page-position", true)],
            "FILE ID --to N",
            "field.json page-9 --to 1",
        ),
        "rotate-pdf-page" => (
            vec![file, page()],
            vec![option("degrees", "signed-multiple-of-90", true)],
            "FILE ID --degrees N",
            "field.json page-5 --degrees 90",
        ),
        "remove-pdf-page" => (vec![file, page()], vec![], "FILE ID", "field.json page-7"),
        "set-pdf-annotation" => (
            vec![file, id()],
            vec![
                option("page", "stable-pdf-page-id", true),
                option("kind", "note|highlight", true),
                option("bounds", "x0,y0,x1,y1-points", true),
                option("text", "plain-text", false),
            ],
            "FILE ID --page ID --kind note|highlight --bounds X0,Y0,X1,Y1 [--text TEXT]",
            "field.json margin-note --page page-5 --kind note --bounds 54,110,70,126 --text 'Check measurement'",
        ),
        "remove-pdf-annotation" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json margin-note",
        ),
        "save-pdf-location" => (
            vec![file, id()],
            vec![
                option("query", "plain-text", true),
                option("hit", "one-based-search-hit", true),
                page_option(),
            ],
            "FILE ID --query TEXT --hit N [--page ID]",
            "field.json repeat-note --query 'Repeat marker' --hit 1",
        ),
        "remove-pdf-location" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "field.json repeat-note",
        ),
        "export-pdf" => (
            vec![file, argument("output", "new-pdf-file-or-stdout", true)],
            vec![],
            "FILE OUTPUT.pdf|-",
            "field.json reviewed.pdf",
        ),
        _ => return None,
    };
    options.push(option("if-revision", "nonnegative-integer", false));
    Some(
        json!({"verb":verb,"syntax":format!("liris docs {verb} {syntax} [--if-revision N]"),
        "arguments":arguments,"options":options,"examples":[format!("liris docs {verb} {example}")],"pdf":help()}),
    )
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let count = if verb == "read-pdf" { 1 } else { 2 };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Missing PDF arguments or options. Run liris docs describe {verb}"
        ));
    }
    let mut flags = BTreeMap::new();
    for pair in args[count..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated PDF option {}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(&args[0]);
    if verb == "import-pdf" {
        let replace = flags
            .remove("--replace")
            .map(str::parse::<bool>)
            .transpose()
            .map_err(|_| "--replace expects true or false")?
            .unwrap_or(false);
        check(&flags)?;
        let input = PdfInput::read(read_source(&args[1], PDF_IMPORT_MAX_BYTES, "PDF")?)?;
        let snapshot = match project.read() {
            Ok(current) => {
                guard(&current, revision)?;
                project
                    .update(
                        Some(current.revision),
                        ProjectEdit::ImportPdf(input, replace),
                    )
                    .map_err(|error| error.to_string())?
            }
            Err(ProjectError::Storage { source, .. })
                if source.kind() == ErrorKind::NotFound && revision.is_none() =>
            {
                project
                    .create(Document::from_pdf(input)?)
                    .map_err(|error| error.to_string())?
            }
            Err(error) => return Err(error.to_string()),
        };
        return Ok(Some(json!({"action":verb,"revision":snapshot.revision})));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    guard(&snapshot, revision)?;
    let mut report = match verb {
        "read-pdf" | "search-pdf" => {
            let page = flags.remove("--page");
            check(&flags)?;
            if verb == "read-pdf" {
                snapshot.document.read_pdf(page)?
            } else {
                snapshot.document.search_pdf(&args[1], page)?
            }
        }
        "export-pdf" => {
            check(&flags)?;
            let output = &args[1];
            if output == "-" {
                return write_binary_stdout(&snapshot.document.export_pdf_document()?);
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                return Err("PDF export requires a .pdf filename or -".into());
            }
            let bytes = snapshot
                .write_pdf_document(path)
                .map_err(|error| error.to_string())?;
            json!({"output":output,"bytes":bytes})
        }
        _ => {
            let edit = edit(verb, &args[1], flags)?;
            let batch = EditBatch::try_from(vec![json!({"op":"edit_pdf","edit":edit})])
                .map_err(|error| error.to_string())?;
            let saved = project
                .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?;
            return Ok(Some(json!({"action":verb,"revision":saved.revision})));
        }
    };
    report["revision"] = json!(snapshot.revision);
    Ok(Some(report))
}

fn guard(snapshot: &Snapshot, revision: Option<u64>) -> Result<()> {
    if revision.is_some_and(|rev| rev != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    Ok(())
}

fn edit(verb: &str, id: &str, mut flags: BTreeMap<&str, &str>) -> Result<Value> {
    let result = match verb {
        "move-pdf-page" => {
            json!({"kind":"move_page","page":id,"to":required(&mut flags,"--to")?.parse::<usize>().map_err(|_|"--to requires a page position")?})
        }
        "rotate-pdf-page" => {
            json!({"kind":"rotate_page","page":id,"degrees":required(&mut flags,"--degrees")?.parse::<i32>().map_err(|_|"--degrees requires signed integer degrees")?})
        }
        "remove-pdf-page" => json!({"kind":"remove_page","page":id}),
        "set-pdf-annotation" => {
            let page = required(&mut flags, "--page")?;
            let kind = required(&mut flags, "--kind")?;
            let bounds = required(&mut flags, "--bounds")?
                .split(',')
                .map(|value| finite_number(value, "--bounds"))
                .collect::<Result<Vec<_>>>()?;
            if bounds.len() != 4 {
                return Err("--bounds requires x0,y0,x1,y1 in points".into());
            }
            json!({"kind":"set_annotation","id":id,"page":page,"annotation":kind,"bounds":bounds,
                "text":flags.remove("--text").unwrap_or_default()})
        }
        "remove-pdf-annotation" => json!({"kind":"remove_annotation","id":id}),
        "save-pdf-location" => {
            json!({"kind":"save_location","id":id,"query":required(&mut flags,"--query")?,
            "hit":required(&mut flags,"--hit")?.parse::<usize>().map_err(|_|"--hit requires a search hit number")?,
            "page":flags.remove("--page")})
        }
        "remove-pdf-location" => json!({"kind":"remove_location","id":id}),
        _ => return Err("unknown PDF edit".into()),
    };
    check(&flags)?;
    Ok(result)
}

fn required<'a>(flags: &mut BTreeMap<&str, &'a str>, name: &str) -> Result<&'a str> {
    flags
        .remove(name)
        .ok_or_else(|| format!("Missing required {name}"))
}

fn check(flags: &BTreeMap<&str, &str>) -> Result<()> {
    if let Some((name, _)) = flags.first_key_value() {
        return Err(format!("Unknown PDF option {name}"));
    }
    Ok(())
}
