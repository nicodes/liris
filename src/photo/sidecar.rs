use std::path::Path;

use liris::{PHOTO_XMP_MAX_BYTES, PHOTO_XMP_MAX_TARGETS, PhotoXmpEdit, Snapshot};
use serde_json::{Value, json};

use crate::{Result, read_source, write_binary_stdout};

pub(crate) fn help() -> Value {
    json!({
        "scopes":["all","metadata","development"],
        "default_scope":"all",
        "max_packet_bytes":PHOTO_XMP_MAX_BYTES,
        "max_targets":PHOTO_XMP_MAX_TARGETS,
        "scope":"Exchanges star rating, pick/reject flag, color label, and global exposure, temperature and tint. Imports preserve native section enabled states and update the authored numbers. Exports use the effective numeric controls, so bypassed values and section flags stay in the native project. Local masks, placed artwork and unrelated metadata remain as saved.",
        "input":"UTF-8 RDF/XMP. Supply another --also ID pair per additional photo. Preview is read-only. Import applies the supplied fields to every target in one undoable edit.",
        "output":"Fresh UTF-8 XMP with the supported settings. The file excludes image bytes, identifying metadata, the master curve, local masks, catalog optics and crop. File destinations require .xmp and must be new.",
        "batch_example":{"op":"import_xmp","ids":["frame","detail"],"scope":"metadata","xmp":"<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"4\"/></rdf:RDF>"}
    })
}

fn edit(args: &[String]) -> Result<PhotoXmpEdit> {
    let [id, source, flags @ ..] = args else {
        return Err("Expected ID FILE|- [--also ID] [--scope all|metadata|development]".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Supply a value for each XMP option".into());
    }
    let mut ids = vec![id];
    let mut scope = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--also" if ids.len() < PHOTO_XMP_MAX_TARGETS => ids.push(&pair[1]),
            "--also" => {
                return Err(format!(
                    "An XMP edit supports at most {PHOTO_XMP_MAX_TARGETS} targets"
                ));
            }
            "--scope" if scope.is_none() => scope = Some(pair[1].as_str()),
            option => return Err(format!("Unknown or repeated XMP option {option}")),
        }
    }
    let scope = scope.unwrap_or("all");
    if !matches!(scope, "all" | "metadata" | "development") {
        return Err("XMP scope must be all, metadata or development".into());
    }
    let bytes = read_source(source, PHOTO_XMP_MAX_BYTES, "XMP")?;
    let xmp = std::str::from_utf8(&bytes).map_err(|_| "XMP must be valid UTF-8")?;
    serde_json::from_value(json!({"ids":ids,"xmp":xmp,"scope":scope}))
        .map_err(|error| error.to_string())
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    let mut change = json!(edit(args)?);
    change["op"] = json!("import_xmp");
    Ok(change)
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let mut preview = snapshot.document.preview_xmp(edit(args)?)?;
    preview["revision"] = json!(snapshot.revision);
    Ok(Some(preview))
}

pub(crate) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [id, output] = args else {
        return Err("Expected liris photo export-xmp PROJECT ID OUTPUT.xmp|-".into());
    };
    if output == "-" {
        return write_binary_stdout(&snapshot.document.export_xmp(id)?);
    }
    let path = Path::new(output);
    if !path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("xmp"))
    {
        return Err("XMP output requires a .xmp extension".into());
    }
    let bytes = snapshot
        .write_xmp(path, id)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"id":id,"revision":snapshot.revision,"output":output,"format":"xmp","bytes":bytes}),
    ))
}
