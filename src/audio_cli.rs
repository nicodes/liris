use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

use liris::{Document, ProjectEdit, ProjectFile, Snapshot, WAV_IMPORT_MAX_BYTES};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "import",
    "place",
    "inspect",
    "move-clip",
    "trim-clip",
    "split-clip",
    "fade-clip",
    "set-clip",
    "remove-clip",
    "bounce",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const FADE_SIDES: &[&str] = &["in", "out"];
pub(super) const FADE_SHAPES: &[&str] = &[
    "linear",
    "equal-power",
    "s-curve",
    "exponential",
    "logarithmic",
];
pub(super) const DEFAULT_ID: &str = "clip-1";
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"move_clip","id":"clip-1","start":2400},{"op":"trim_clip","id":"clip-1","start":3600,"end":12000},{"op":"set_clip","id":"clip-1","gain_db":-6,"muted":false}]"#;

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let (source, id) = match args {
        [source] => (source, DEFAULT_ID),
        [source, flag, id] if flag == "--id" => (source, id.as_str()),
        _ => return Err("Expected liris audio import PROJECT SOURCE.wav|- [--id ID]".into()),
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    Document::from_wav(&read_wav(source)?, id)
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flag, start] = args else {
        return Err("Expected liris audio place PROJECT ID SOURCE.wav|- --start N".into());
    };
    if flag != "--start" {
        return Err("WAV placement requires --start N".into());
    }
    let start = sample_frame(start)?;
    ProjectEdit::place_wav(&read_wav(source)?, id, start).map_err(|error| error.to_string())
}

pub(super) fn fade(id: &str, flags: &[String]) -> Result<Value> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each fade option".into());
    }
    let mut side = None;
    let mut length = None;
    let mut shape = None;
    for pair in flags.chunks_exact(2) {
        let value = pair[1].as_str();
        match pair[0].as_str() {
            "--side" if side.is_none() => {
                if !FADE_SIDES.contains(&value) {
                    return Err("Fade side must be in or out".into());
                }
                side = Some(value);
            }
            "--length" if length.is_none() => length = Some(sample_frame(value)?),
            "--shape" if shape.is_none() => {
                if !FADE_SHAPES.contains(&value) {
                    return Err(format!(
                        "Fade shape must be one of {}",
                        FADE_SHAPES.join(", ")
                    ));
                }
                shape = Some(value);
            }
            flag @ ("--side" | "--length" | "--shape") => {
                return Err(format!("Repeated fade option {flag}"));
            }
            flag => return Err(format!("Unknown fade option {flag}")),
        }
    }
    let (Some(side), Some(length)) = (side, length) else {
        return Err("Provide --side and --length for the fade".into());
    };
    Ok(json!({"id":id,"side":side,"length":length,"shape":shape.unwrap_or("linear")}))
}

pub(super) fn bounce(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(
            "Expected liris audio bounce PROJECT OUTPUT.wav|- [--start N] [--end N]".into(),
        );
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each bounce option".into());
    }
    let mut start = None;
    let mut end = None;
    for pair in flags.chunks_exact(2) {
        let field = match pair[0].as_str() {
            "--start" => &mut start,
            "--end" => &mut end,
            flag => return Err(format!("Unknown bounce option {flag}")),
        };
        if field.is_some() {
            return Err(format!("Repeated bounce option {}", pair[0]));
        }
        *field = Some(sample_frame(&pair[1])?);
    }

    bounce_output(snapshot, target, start, end)
}

pub(super) fn bounce_output(
    snapshot: &Snapshot,
    target: &str,
    start: Option<u32>,
    end: Option<u32>,
) -> Result<Option<Value>> {
    if target == "-" {
        let data = snapshot.document.bounce_wav(start, end)?;
        let mut stdout = io::stdout().lock();
        stdout
            .write_all(&data)
            .and_then(|()| stdout.flush())
            .map_err(|e| e.to_string())?;
        return Ok(None);
    }

    let bytes = snapshot
        .write_wav_bounce(Path::new(target), start, end)
        .map_err(|error| error.to_string())?;
    let mut output = json!({"revision":snapshot.revision,"output":target,"bytes":bytes});
    if let Some(start) = start {
        output["start"] = json!(start);
    }
    if let Some(end) = end {
        output["end"] = json!(end);
    }
    Ok(Some(output))
}

pub(super) fn sample_frame(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| "Expected an integer sample frame".into())
}

fn read_wav(source: &str) -> Result<Vec<u8>> {
    fn read(source: impl Read) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        source
            .take((WAV_IMPORT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > WAV_IMPORT_MAX_BYTES {
            return Err(format!(
                "WAV input exceeds {} MiB",
                WAV_IMPORT_MAX_BYTES / (1024 * 1024)
            ));
        }
        Ok(data)
    }
    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)
    }
}
