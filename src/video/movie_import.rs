use std::{
    fs::File,
    io::{self, Read},
};

use liris::{Document, MOV_IMPORT_MAX_BYTES, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, import_svg};

pub(crate) const DEFAULT_ID: &str = "video";
pub(crate) const MEDIA_TYPE: &str = "video/quicktime";
pub(crate) const SYNTAX: &str = "SOURCE.mov|SOURCE.svg|- [--format mov|svg] [--id ID]";

pub(crate) fn help() -> Value {
    json!({
        "behavior":"Open a new project without overwriting an existing file. A .mov suffix selects QuickTime case-insensitively. All other inputs, including stdin, default to editable SVG. Use --format mov to read QuickTime from stdin.",
        "default_mov_layer":DEFAULT_ID,
        "maximum_mov_bytes":MOV_IMPORT_MAX_BYTES,
        "mov_scope":"Imports supported QuickTime Motion JPEG as a timed raster layer of up to 128 embedded frames, with optional stereo PCM16 soundtrack. Matching multi-frame footage and soundtrack are linked."
    })
}

pub(crate) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let Some((source, flags)) = args.split_first() else {
        return Err(format!("Expected liris video import PROJECT {SYNTAX}"));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each import option".into());
    }
    let mut format = None;
    let mut id = None;
    for pair in flags.chunks_exact(2) {
        let value = pair[1].as_str();
        match pair[0].as_str() {
            "--format" if format.is_none() => {
                format = Some(match value {
                    "mov" => true,
                    "svg" => false,
                    _ => return Err("Video import format must be mov or svg".into()),
                });
            }
            "--id" if id.is_none() => id = Some(value),
            option @ ("--format" | "--id") => {
                return Err(format!("Repeated import option {option}"));
            }
            option => return Err(format!("Unknown import option {option}")),
        }
    }

    let mov = format.unwrap_or_else(|| super::quicktime::has_extension(source));
    if !mov {
        if id.is_some() {
            return Err("--id is only available for QuickTime import".into());
        }
        return import_svg(project, source);
    }

    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let bytes = if source == "-" {
        read_mov(io::stdin().lock())?
    } else {
        read_mov(File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?)?
    };
    Document::from_mov(&bytes, id.unwrap_or(DEFAULT_ID))
}

fn read_mov(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(MOV_IMPORT_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read QuickTime input: {error}"))?;
    if bytes.len() > MOV_IMPORT_MAX_BYTES {
        return Err("QuickTime input exceeds 32 MiB".into());
    }
    Ok(bytes)
}
