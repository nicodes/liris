use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

use liris::{Document, ProjectFile, Snapshot, TXT_IMPORT_MAX_BYTES};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "inspect",
    "add-paragraph",
    "set-paragraph",
    "move-paragraph",
    "remove-paragraph",
    "export",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const STYLES: &[&str] = &["normal", "heading-1", "heading-2", "heading-3", "quote"];
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"add_paragraph","id":"title","text":"Morning light","style":"heading-1"},{"op":"add_paragraph","id":"opening","text":"The ridge glows.","after":"title"}]"#;

pub(super) fn new(args: &[String]) -> Result<Document> {
    if !args.is_empty() {
        return Err("Expected liris docs new PROJECT".into());
    }
    Document::new_docs()
}

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let [source] = args else {
        return Err("Expected liris docs import PROJECT SOURCE.txt|-".into());
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    fn read(source: impl Read) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        source
            .take((TXT_IMPORT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > TXT_IMPORT_MAX_BYTES {
            return Err("TXT input exceeds 1 MiB".into());
        }
        Ok(data)
    }
    let bytes = if source == "-" {
        read(io::stdin().lock())?
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)?
    };
    Document::from_txt(&bytes)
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
            "--after" if adding => "after",
            flag => return Err(format!("Unknown paragraph option {flag}")),
        };
        if fields.get(key).is_some() {
            return Err(format!("Repeated paragraph option {}", pair[0]));
        }
        fields[key] = json!(pair[1]);
    }
    if adding && fields.get("text").is_none() {
        return Err("Adding a paragraph requires --text".into());
    }
    Ok(fields)
}

pub(super) fn paragraph_index(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| "Expected a zero-based paragraph index".into())
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flag, format] = args else {
        return Err("Expected liris docs export PROJECT OUTPUT|- --format txt|md".into());
    };
    if flag != "--format" || !matches!(format.as_str(), "txt" | "md") {
        return Err("Docs export requires --format txt or --format md".into());
    }

    let markdown = format == "md";
    if target == "-" {
        let text = if markdown {
            snapshot.document.export_md()?
        } else {
            snapshot.document.export_txt()?
        };
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(text.as_bytes())
            .and_then(|()| stdout.flush())
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }

    let path = Path::new(target);
    let bytes = if markdown {
        snapshot.write_md(path)
    } else {
        snapshot.write_txt(path)
    }
    .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"format":format,"bytes":bytes}),
    ))
}
