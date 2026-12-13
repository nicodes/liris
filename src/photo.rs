use std::{
    fs::File,
    io::{self, Read},
};

use liris::{Document, PNG_IMPORT_MAX_BYTES, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, finite_number, props};

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "place",
    "adjust",
    "inspect",
    "bounds",
    "select",
    "selection",
    "move",
    "set",
    "transform",
    "duplicate",
    "delete",
    "reorder",
    "group",
    "ungroup",
    "apply",
    "undo",
    "redo",
    "render",
    "export",
    "describe",
    "help",
];

pub(super) const ADJUST_FLAGS: &[&str] = &[
    "--exposure",
    "--posterize",
    "--threshold",
    "--desaturate",
    "--invert",
    "--reset",
];
pub(super) const MAX_EXPOSURE_STOPS: f64 = 20.0;
pub(super) const MIN_POSTERIZE_LEVELS: u32 = 2;
pub(super) const MAX_POSTERIZE_LEVELS: u32 = 255;
pub(super) const MIN_THRESHOLD_LEVEL: u32 = 1;
pub(super) const MAX_THRESHOLD_LEVEL: u32 = 255;

pub(super) const DEFAULT_ID: &str = "image-1";
pub(super) const BATCH_EXAMPLE: &str =
    r#"[{"op":"move","id":"image-1","x":4,"y":6},{"op":"set","id":"image-1","opacity":0.8}]"#;

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let (source, id) = match args {
        [source] => (source, DEFAULT_ID),
        [source, flag, id] if flag == "--id" => (source, id.as_str()),
        _ => return Err("Expected liris photo import PROJECT IMAGE.png|- [--id ID]".into()),
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    let data = read_png(source)?;
    Document::from_png(&data, id)
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [id, source, flags @ ..] = args else {
        return Err("Expected liris photo place PROJECT ID IMAGE.png|- --x X --y Y".into());
    };
    let fields = props(flags)?;
    if flags.len() != 4 {
        return Err("Provide --x and --y for PNG placement".into());
    }
    let x = fields["x"].as_f64().ok_or("Expected a number for --x")?;
    let y = fields["y"].as_f64().ok_or("Expected a number for --y")?;
    let data = read_png(source)?;
    ProjectEdit::place_png(&data, id, x, y).map_err(|error| error.to_string())
}

pub(super) fn adjustment(flags: &[String]) -> Result<Value> {
    match flags {
        [flag] if matches!(flag.as_str(), "--desaturate" | "--invert" | "--reset") => {
            Ok(json!({"kind": &flag[2..]}))
        }
        [flag, value] if flag == "--exposure" => {
            let stops = finite_number(value, flag)?;
            if !(-MAX_EXPOSURE_STOPS..=MAX_EXPOSURE_STOPS).contains(&stops) {
                return Err(format!(
                    "Exposure stops must be from -{MAX_EXPOSURE_STOPS} to {MAX_EXPOSURE_STOPS}"
                ));
            }
            Ok(json!({"kind":"exposure","stops":stops}))
        }
        [flag, value] if flag == "--posterize" => {
            let levels =
                adjustment_integer(value, MIN_POSTERIZE_LEVELS, MAX_POSTERIZE_LEVELS, flag)?;
            Ok(json!({"kind":"posterize","levels":levels}))
        }
        [flag, value] if flag == "--threshold" => {
            let level = adjustment_integer(value, MIN_THRESHOLD_LEVEL, MAX_THRESHOLD_LEVEL, flag)?;
            Ok(json!({"kind":"threshold","level":level}))
        }
        _ => Err(format!(
            "Provide exactly one of {}",
            ADJUST_FLAGS.join(", ")
        )),
    }
}

fn adjustment_integer(value: &str, min: u32, max: u32, flag: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|number| {
            value.bytes().all(|byte| byte.is_ascii_digit()) && (min..=max).contains(number)
        })
        .ok_or_else(|| format!("{flag} requires an integer from {min} to {max}"))
}

pub(super) fn read_png(source: &str) -> Result<Vec<u8>> {
    fn read(source: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        source
            .take((PNG_IMPORT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > PNG_IMPORT_MAX_BYTES {
            return Err(format!(
                "PNG input exceeds {} MiB",
                PNG_IMPORT_MAX_BYTES / (1024 * 1024)
            ));
        }
        Ok(bytes)
    }

    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)
    }
}
