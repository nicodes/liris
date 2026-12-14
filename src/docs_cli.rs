use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

use liris::{
    DOCX_IMPORT_MAX_BYTES, Document, GRID_MAX_CELLS, GRID_MAX_COLUMNS, GRID_MAX_INPUT_BYTES,
    GRID_MAX_ROWS, GRID_MAX_SHEETS, GRID_MAX_TOTAL_INPUT_BYTES, ProjectFile, Snapshot,
    TXT_IMPORT_MAX_BYTES,
};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "inspect",
    "add-paragraph",
    "set-paragraph",
    "format-text",
    "move-paragraph",
    "remove-paragraph",
    "add-sheet",
    "rename-sheet",
    "remove-sheet",
    "set-cell",
    "set-range",
    "clear-range",
    "read-range",
    "export",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const DOCX_SCOPE: &str = "DOCX interchange preserves paragraph text, supported paragraph styles, and direct bold, italic, single underline, and strikethrough. Page layout is outside its scope. Export creates a fresh DOCX package.";
pub(super) const INLINE_MARKS: &[&str] = &["bold", "italic", "underline", "strike"];

pub(super) fn inline_format_help() -> Value {
    json!({
        "offsets":"Zero-based Unicode scalar offsets. Start is inclusive and end is exclusive.",
        "marks":INLINE_MARKS,
        "values":"true turns a mark on, false turns it off, and an absent mark inherits the paragraph style.",
        "runs":"Runs are nonempty and non-overlapping in ascending order. Adjacent runs with equal marks merge.",
        "runs_example":[{"start":0,"end":5,"bold":true,"underline":false}],
        "maximum_runs_per_paragraph":2048,
        "maximum_runs_per_document":16384,
        "export":"DOCX preserves direct marks. TXT and paragraph-style Markdown omit them."
    })
}

pub(super) const STYLES: &[&str] = &["normal", "heading-1", "heading-2", "heading-3", "quote"];
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"add_paragraph","id":"title","text":"Morning light","style":"heading-1"},{"op":"add_paragraph","id":"opening","text":"The ridge glows.","after":"title"}]"#;

pub(super) fn spreadsheet_help() -> Value {
    json!({
        "grid":"A1:IV65536",
        "maximum_columns":GRID_MAX_COLUMNS,
        "maximum_rows":GRID_MAX_ROWS,
        "maximum_sheets":GRID_MAX_SHEETS,
        "maximum_populated_or_spill_cells":GRID_MAX_CELLS,
        "maximum_cells_per_range":GRID_MAX_CELLS,
        "maximum_cell_input_utf8_bytes":GRID_MAX_INPUT_BYTES,
        "maximum_total_input_utf8_bytes":GRID_MAX_TOTAL_INPUT_BYTES,
        "input":"Use strings for text, numbers, booleans or formulas beginning with =. Prefix an apostrophe to force literal text, including a leading = or another apostrophe. An empty string clears a cell. Accepted range values are strings, numbers, booleans and null.",
        "functions":["SUM","AVERAGE","MIN","MAX","COUNT","IF","IFERROR","SEQUENCE"],
        "references":"Use A1 references within the current sheet. Formulas also accept absolute $ references. Use A1# to refer to a spill range.",
        "computed_values":"Inspect docs.sheets to find sheets and their sparse cell maps. Use read-range for rectangular rows with null for blank cells. The range limit counts every cell in the rectangle, including blanks. Computed errors have null value and an error code. Spill children have spill_from and omit input."
    })
}

pub(super) fn sheet_change(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("add-sheet" | "remove-sheet", [id]) => Ok(json!({"id":id})),
        ("add-sheet" | "rename-sheet", [id, flag, name]) if flag == "--name" => {
            Ok(json!({"id":id,"name":name}))
        }
        ("set-cell", [sheet, cell, flag, input]) if flag == "--input" => {
            Ok(json!({"sheet":sheet,"cell":cell,"input":input}))
        }
        ("set-range", [sheet, start, flag, values]) if flag == "--values" => {
            let stdin;
            let source = if values == "-" {
                stdin = crate::data(io::stdin().lock())?;
                stdin.as_slice()
            } else {
                values.as_bytes()
            };
            let values: Value = serde_json::from_slice(source)
                .map_err(|error| format!("Invalid --values JSON: {error}"))?;
            if !values.is_array() {
                return Err("--values requires a rectangular JSON array of rows".into());
            }
            Ok(json!({"sheet":sheet,"start":start,"values":values}))
        }
        ("clear-range", [sheet, range]) => Ok(json!({"sheet":sheet,"range":range})),
        _ => Err(format!("Invalid arguments. Run liris docs {verb} --help")),
    }
}

pub(super) fn read_range(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let [sheet, range] = args else {
        return Err("Expected liris docs read-range PROJECT SHEET RANGE".into());
    };
    let mut result = snapshot.document.sheet_range(sheet, range)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(super) fn new(args: &[String]) -> Result<Document> {
    if !args.is_empty() {
        return Err("Expected liris docs new PROJECT".into());
    }
    Document::new_docs()
}

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let (source, docx) = match args {
        [source] => (
            source,
            Path::new(source)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("docx")),
        ),
        [source, flag, format]
            if flag == "--format" && matches!(format.as_str(), "txt" | "docx") =>
        {
            (source, format == "docx")
        }
        _ => return Err("Expected liris docs import PROJECT SOURCE|- [--format txt|docx]".into()),
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let read = |source: &mut dyn Read| -> Result<Vec<u8>> {
        let limit = if docx {
            DOCX_IMPORT_MAX_BYTES
        } else {
            TXT_IMPORT_MAX_BYTES
        };
        let mut data = Vec::new();
        source
            .take((limit + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > limit {
            let format = if docx { "DOCX" } else { "TXT" };
            return Err(format!("{format} input exceeds {limit} bytes"));
        }
        Ok(data)
    };
    let bytes = if source == "-" {
        read(&mut io::stdin().lock())?
    } else {
        let mut file =
            File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(&mut file)?
    };
    if docx {
        Document::from_docx(&bytes)
    } else {
        Document::from_txt(&bytes)
    }
}

pub(super) fn paragraph_fields(id: &str, flags: &[String], adding: bool) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each paragraph option".into());
    }
    let mut fields = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let key = match pair[0].as_str() {
            "--text" => "text",
            "--style" => "style",
            "--runs" => "runs",
            "--after" if adding => "after",
            flag => return Err(format!("Unknown paragraph option {flag}")),
        };
        if fields.get(key).is_some() {
            return Err(format!("Repeated paragraph option {}", pair[0]));
        }
        fields[key] = if key == "runs" {
            let runs: Value = serde_json::from_str(&pair[1])
                .map_err(|error| format!("Invalid --runs JSON: {error}"))?;
            if !runs.is_array() {
                return Err("--runs requires a JSON array".into());
            }
            runs
        } else {
            json!(pair[1])
        };
    }
    if adding && fields.get("text").is_none() {
        return Err("Adding a paragraph requires --text".into());
    }
    Ok(fields)
}

pub(super) fn format_fields(id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each format-text option".into());
    }
    let mut fields = json!({"id":id});
    for pair in flags.chunks_exact(2) {
        let key = pair[0].strip_prefix("--").unwrap_or_default();
        if fields.get(key).is_some() {
            return Err(format!("Repeated format-text option {}", pair[0]));
        }
        fields[key] = match key {
            "start" | "end" => json!(decimal_offset(&pair[1]).ok_or_else(|| format!(
                "Expected a zero-based Unicode scalar offset for {}",
                pair[0]
            ))?),
            "clear" | "bold" | "italic" | "underline" | "strike" => json!(
                pair[1]
                    .parse::<bool>()
                    .map_err(|_| format!("Expected true or false for {}", pair[0]))?
            ),
            _ => return Err(format!("Unknown format-text option {}", pair[0])),
        };
    }
    let start = fields["start"]
        .as_u64()
        .ok_or("format-text requires --start N")?;
    let end = fields["end"]
        .as_u64()
        .ok_or("format-text requires --end N")?;
    if start >= end {
        return Err("format-text requires start < end".into());
    }
    let has_marks = INLINE_MARKS.iter().any(|mark| fields.get(mark).is_some());
    match fields["clear"].as_bool() {
        Some(true) if !has_marks => {}
        Some(_) => return Err("--clear requires true and excludes all mark options".into()),
        None if !has_marks => {
            return Err("format-text requires a mark option or --clear true".into());
        }
        None => {}
    }
    Ok(fields)
}

fn decimal_offset(value: &str) -> Option<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
}

pub(super) fn paragraph_index(value: &str) -> Result<u32> {
    decimal_offset(value).ok_or_else(|| "Expected a zero-based paragraph index".into())
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let syntax = "Expected liris docs export PROJECT OUTPUT|- --format txt|md|docx";
    let [target, flag, format] = args else {
        return Err(syntax.into());
    };
    if flag != "--format" || !matches!(format.as_str(), "txt" | "md" | "docx") {
        return Err(syntax.into());
    }

    if target == "-" {
        let bytes = match format.as_str() {
            "docx" => snapshot.document.export_docx()?,
            "md" => snapshot.document.export_md()?.into_bytes(),
            _ => snapshot.document.export_txt()?.into_bytes(),
        };
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(&bytes)
            .and_then(|()| stdout.flush())
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }

    let path = Path::new(target);
    let bytes = match format.as_str() {
        "docx" => snapshot.write_docx(path),
        "md" => snapshot.write_md(path),
        _ => snapshot.write_txt(path),
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"format":format,"bytes":bytes}),
    ))
}
