use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    Document, INTERCHANGE_MAX_BYTES, MOV_IMPORT_MAX_BYTES, OTIO_MAX_BYTES, ProjectEdit, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, import_svg};

pub(crate) const DEFAULT_ID: &str = "video";
pub(crate) const MEDIA_TYPE: &str = "video/quicktime";
pub(crate) const PLACE_SYNTAX: &str =
    "ID SOURCE.mov|- [--start FRAME] [--from FRAME] [--to FRAME] [--silent]";
pub(crate) const SYNTAX: &str =
    "SOURCE.mov|SOURCE.zip|SOURCE.svg|- [--format mov|otio|fcpxml|svg] [--id ID] [--allow-loss]";

enum ImportFormat {
    Mov,
    Otio,
    Fcpxml,
    TimelineZip,
    Svg,
}

impl ImportFormat {
    fn infer(source: &str) -> Self {
        if super::quicktime::has_extension(source) {
            Self::Mov
        } else if Path::new(source)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            Self::TimelineZip
        } else {
            Self::Svg
        }
    }
}

pub(crate) fn otio_import_help() -> Value {
    json!({
        "format":"otio",
        "maximum_input_bytes":OTIO_MAX_BYTES,
        "media_type":super::INTERCHANGE_MEDIA_TYPE,
        "behavior":"Open a new project from an OpenTimelineIO ZIP package. A .zip suffix selects a timeline package by its contents. Use --format otio for stdin. Existing files are protected.",
        "scope":"OpenTimelineIO straight cuts and bounded nested Stack projections, with or without application metadata. Put timeline.otio at the archive root and relative Motion JPEG and WAV media under media/. To import stereo PCM16 from a movie, reference that MOV explicitly in an audio track. Picture and sound are linked only when declared. Decoded content must fit native project limits."
    })
}

pub(crate) fn timeline_import_help() -> Value {
    json!({
        "formats":["otio","fcpxml"],
        "maximum_input_bytes":INTERCHANGE_MAX_BYTES,
        "media_type":super::INTERCHANGE_MEDIA_TYPE,
        "behavior":"Open a new project without overwriting existing files. A .zip filename selects the format from exactly one root timeline.otio or timeline.fcpxml. Use --format otio or --format fcpxml for ZIP bytes from stdin.",
        "fcpxml_scope":"FCPXML 1.10 with a library, event, project and zero-timecode sequence. Supports gaps, primary and connected asset clips, paired movie sound and independent WAV. Uses relative media/ references and matching native picture dimensions and timing. Nested media references become individual cuts with approval. Effects and non-default transforms are unsupported."
    })
}

pub(crate) fn help() -> Value {
    json!({
        "behavior":"Open a new project without overwriting an existing file. A .mov suffix selects QuickTime case-insensitively. A .zip suffix selects a timeline package by its contents. Other inputs, including stdin, default to editable SVG. Use --format mov to read QuickTime from stdin.",
        "default_mov_layer":DEFAULT_ID,
        "maximum_mov_bytes":MOV_IMPORT_MAX_BYTES,
        "mov_scope":"Imports supported QuickTime Motion JPEG as a timed raster layer of up to 128 embedded frames, with optional stereo PCM16 soundtrack. Matching multi-frame footage and soundtrack are linked."
    })
}

pub(crate) fn timeline_read_help() -> Value {
    json!({
        "verb":"read-timeline","syntax":"liris video read-timeline SOURCE.zip|-",
        "arguments":[crate::argument("source","timeline-zip-or-stdin",true)],
        "options":[],"examples":["liris video read-timeline footage.otio.zip"],
        "scope":"Validates the selected portable OTIO or FCPXML package and reports picture cuts, audio cuts, size, timing and flattening losses without creating a project.",
    })
}

pub(crate) fn read_timeline(args: &[String]) -> Result<Value> {
    let [source] = args else {
        return Err("Expected liris video read-timeline SOURCE.zip|-".into());
    };
    let bytes = read_source(source, INTERCHANGE_MAX_BYTES, "Timeline ZIP")?;
    Ok(Document::prepare_timeline_zip(&bytes, None)?
        .report()
        .clone())
}

pub(crate) fn import(project: &ProjectFile, args: &[String]) -> Result<(Document, Option<Value>)> {
    let Some((source, mut flags)) = args.split_first() else {
        return Err(format!("Expected liris video import PROJECT {SYNTAX}"));
    };
    let mut format = None;
    let mut id = None;
    let mut allow_loss = false;
    while let Some((flag, rest)) = flags.split_first() {
        match (flag.as_str(), rest) {
            ("--format", [value, tail @ ..]) if format.is_none() => {
                format = Some(match value.as_str() {
                    "mov" => ImportFormat::Mov,
                    "otio" => ImportFormat::Otio,
                    "fcpxml" => ImportFormat::Fcpxml,
                    "svg" => ImportFormat::Svg,
                    _ => return Err("Video import format must be mov, otio, fcpxml, or svg".into()),
                });
                flags = tail;
            }
            ("--id", [value, tail @ ..]) if id.is_none() => {
                id = Some(value.as_str());
                flags = tail;
            }
            ("--allow-loss", tail) if !allow_loss => {
                allow_loss = true;
                flags = tail;
            }
            _ => {
                return Err(format!(
                    "Unknown, repeated or incomplete video import option {flag}"
                ));
            }
        }
    }
    let format = format.unwrap_or_else(|| ImportFormat::infer(source));
    if !matches!(format, ImportFormat::Mov) && id.is_some() {
        return Err("--id is only available for QuickTime import".into());
    }
    if allow_loss && matches!(format, ImportFormat::Mov | ImportFormat::Svg) {
        return Err("--allow-loss is only available for timeline ZIP import".into());
    }
    if matches!(format, ImportFormat::Svg) {
        return import_svg(project, source).map(|doc| (doc, None));
    }
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    if matches!(format, ImportFormat::Mov) {
        let document = Document::from_mov(
            &read_source(source, MOV_IMPORT_MAX_BYTES, "QuickTime")?,
            id.unwrap_or(DEFAULT_ID),
        )?;
        return Ok((document, None));
    }
    let expected = match format {
        ImportFormat::Otio => Some("otio"),
        ImportFormat::Fcpxml => Some("fcpxml"),
        ImportFormat::TimelineZip => None,
        _ => unreachable!(),
    };
    let bytes = read_source(source, INTERCHANGE_MAX_BYTES, "Timeline ZIP")?;
    let prepared = Document::prepare_timeline_zip(&bytes, expected)?;
    let report =
        (prepared.report()["flattened_nest_placements"] != 0).then(|| prepared.report().clone());
    Ok((prepared.into_document(allow_loss)?, report))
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
        &read_source(source, MOV_IMPORT_MAX_BYTES, "QuickTime")?,
        id,
        start.unwrap_or(0),
        from.unwrap_or(0),
        to,
        silent,
    )
    .map_err(|error| error.to_string())
}

fn read_source(source: &str, maximum: usize, format: &str) -> Result<Vec<u8>> {
    if source == "-" {
        read_input(io::stdin().lock(), maximum, format)
    } else {
        read_input(
            File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?,
            maximum,
            format,
        )
    }
}

fn read_input(reader: impl Read, maximum: usize, format: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read {format} input: {error}"))?;
    if bytes.len() > maximum {
        return Err(format!(
            "{format} input exceeds {} MiB",
            maximum / (1024 * 1024)
        ));
    }
    Ok(bytes)
}
