use liris::Snapshot;
use serde_json::{Value, json};

use crate::{Result, audio};

pub(super) const VERBS: &[&str] = &[
    "new",
    "import",
    "create",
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
    "set-timeline",
    "set-key",
    "remove-key",
    "sample",
    "apply",
    "undo",
    "redo",
    "export",
    "render",
    "bounce",
    "describe",
    "help",
];

pub(super) const MAX_FPS: u32 = 240;
pub(super) const MAX_FRAMES: u32 = 1_000_000;
pub(super) const KEY_PROPERTIES: &[&str] = &[
    "x", "y", "opacity", "rotation", "scale-x", "scale-y", "anchor-x", "anchor-y",
];
pub(super) const KEY_PROPERTY_ALIASES: &[(&str, &str)] = &[
    ("scale-x", "scale_x"),
    ("scale-y", "scale_y"),
    ("anchor-x", "anchor_x"),
    ("anchor-y", "anchor_y"),
];

pub(super) fn key_field(property: &str) -> &str {
    KEY_PROPERTY_ALIASES
        .iter()
        .find_map(|&(flag, field)| (property == flag).then_some(field))
        .unwrap_or(property)
}

pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"set_timeline","fps":12,"frames":24},{"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1},{"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25,"rotation":90,"scale_x":1.25}]"#;

pub(super) fn bounce(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected liris video bounce PROJECT OUTPUT.wav|- [--from N] [--to N]".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each Video bounce option".into());
    }
    let mut from = None;
    let mut to = None;
    for pair in flags.chunks_exact(2) {
        let field = match pair[0].as_str() {
            "--from" => &mut from,
            "--to" => &mut to,
            flag => return Err(format!("Unknown Video bounce option {flag}")),
        };
        if field.is_some() {
            return Err(format!("Repeated Video bounce option {}", pair[0]));
        }
        *field = Some(frame_number(&pair[1])?);
    }

    let range = snapshot.document.video_audio_range(from, to)?;
    let mut output = audio::bounce_output(snapshot, target, Some(range.start), Some(range.end))?;
    if let Some(output) = &mut output {
        output["from"] = json!(range.from);
        output["to"] = json!(range.to);
        output["sample_rate"] = json!(range.sample_rate);
    }
    Ok(output)
}

pub(super) fn frame_number(value: &str) -> Result<u32> {
    unsigned_number(value).ok_or_else(|| "Expected a zero-based integer frame".into())
}

pub(super) fn loop_count(value: &str) -> Result<u32> {
    unsigned_number(value)
        .ok_or_else(|| format!("Expected an integer APNG loop count from 0 to {}", u32::MAX))
}

fn unsigned_number(value: &str) -> Option<u32> {
    value
        .parse()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
}
