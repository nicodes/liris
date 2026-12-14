use std::{
    fs::File,
    io::{self, Read},
};

use liris::{Document, MOV_IMPORT_MAX_BYTES, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, import_svg};

pub(crate) const DEFAULT_ID: &str = "video";
pub(crate) const MEDIA_TYPE: &str = "video/quicktime";
pub(crate) const PLACE_SYNTAX: &str =
    "ID SOURCE.mov|- [--start FRAME] [--from FRAME] [--to FRAME] [--silent]";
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
    Document::from_mov(&read_source(source)?, id.unwrap_or(DEFAULT_ID))
}

pub(crate) fn placement_help() -> Value {
    json!({
        "behavior":"Places and selects one QuickTime Motion JPEG layer at native size and position (0, 0). An existing timeline must match the movie frame rate. The timeline grows if needed.",
        "range":"Project --start and source --from are zero based and default to zero. Source --to is inclusive and defaults to the last source frame. Multi-frame sources retain frames outside the chosen range for later trims.",
        "audio":"Compatible aligned PCM16 sound is placed as a linked audio clip with the same ID. Use --silent to discard sound if its sample rate or timing is incompatible or the source movie has only one frame.",
        "maximum_input_bytes":MOV_IMPORT_MAX_BYTES,
        "media_type":MEDIA_TYPE,
        "response":{"revision":"integer","action":"place-mov"}
    })
}

pub(crate) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err(format!(
            "Expected liris video place-mov PROJECT {PLACE_SYNTAX}"
        ));
    };
    if source != "-" && !super::quicktime::has_extension(source) {
        return Err("QuickTime placement requires a .mov filename or -".into());
    }
    let mut start = None;
    let mut from = None;
    let mut to = None;
    let mut silent = false;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        if flag == "--silent" && !silent {
            silent = true;
            continue;
        }
        let target = match flag.as_str() {
            "--start" if start.is_none() => &mut start,
            "--from" if from.is_none() => &mut from,
            "--to" if to.is_none() => &mut to,
            "--start" | "--from" | "--to" | "--silent" => {
                return Err(format!("Repeated MOV placement option {flag}"));
            }
            _ => return Err(format!("Unknown MOV placement option {flag}")),
        };
        let value = flags
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        *target = Some(super::frame_number(value)?);
    }
    ProjectEdit::place_mov(
        &read_source(source)?,
        id,
        start.unwrap_or(0),
        from.unwrap_or(0),
        to,
        silent,
    )
    .map_err(|error| error.to_string())
}

fn read_source(source: &str) -> Result<Vec<u8>> {
    if source == "-" {
        read_mov(io::stdin().lock())
    } else {
        read_mov(File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?)
    }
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
