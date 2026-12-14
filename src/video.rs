pub(crate) mod sequence;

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
    "place-sequence",
    "set-span",
    "clear-span",
    "move-span",
    "split-layer",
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

pub(super) const EASING_PRESETS: &[&str] =
    &["linear", "hold", "ease-in", "ease-out", "ease-in-out"];

pub(super) fn easing_help() -> Value {
    json!({
        "presets": EASING_PRESETS,
        "cubic_bezier": {"coordinates":["x1","y1","x2","y2"],"minimum":0,"maximum":1,"example":[0.7,0,0.85,1]},
        "channels": KEY_PROPERTIES.iter().map(|name| key_field(name)).collect::<Vec<_>>(),
        "segment":"From the edited key to the next key of the same channel.",
        "shorthand":"--ease applies to channels whose values are supplied in the same command.",
        "per_channel":"--easing accepts an object with curves for supplied or already keyed channels.",
        "update":"Omitting a channel curve preserves it. Linear clears it. Deleting a channel removes its curve."
    })
}

pub(super) fn apply_ease_shorthand(properties: &mut Value) -> Result<()> {
    let fields = properties
        .as_object_mut()
        .expect("parsed key fields are an object");
    let Some(ease) = fields.remove("ease") else {
        return Ok(());
    };
    if fields.contains_key("easing") {
        return Err("--ease and --easing are mutually exclusive".into());
    }
    let channels: Vec<_> = KEY_PROPERTIES
        .iter()
        .map(|name| key_field(name))
        .filter(|&name| fields.contains_key(name))
        .collect();
    if channels.is_empty() {
        return Err("--ease requires at least one keyframe channel value".into());
    }

    let value = ease.as_str().expect("parsed --ease is a string");
    let easing = if EASING_PRESETS.contains(&value) {
        ease
    } else {
        let curve: [f64; 4] = serde_json::from_str(value).map_err(|_| {
            format!(
                "Expected --ease {} or a JSON array [x1,y1,x2,y2]",
                EASING_PRESETS.join("|")
            )
        })?;
        json!(curve)
    };
    let per_channel = channels
        .into_iter()
        .map(|name| (name.to_owned(), easing.clone()))
        .collect();
    fields.insert("easing".into(), Value::Object(per_channel));
    Ok(())
}

pub(super) fn span_help() -> Value {
    json!({
        "frames":"Frames are zero-based. A span includes start and excludes end, which may equal the timeline frame count. Requires a timeline.",
        "visibility":"Ordinary layers without a span are active throughout the timeline. A sequence without a trim is active where its source frames fall within the timeline. Timed samples and frame exports hide inactive artwork. Untimed exports use the base artwork.",
        "set_example":{"op":"set_span","id":"badge","start":2,"end":9},
        "clear_example":{"op":"clear_span","id":"badge"},
        "move_example":{"op":"move_span","id":"badge","start":4},
        "split_example":{"op":"split_layer","id":"badge","new_id":"badge-tail","frame":7}
    })
}

pub(super) fn span_edit(verb: &str, args: &[String]) -> Result<Value> {
    match (verb, args) {
        ("set-span", [id, first, a, second, b]) => {
            let (start, end) = match (first.as_str(), second.as_str()) {
                ("--start", "--end") => (a, b),
                ("--end", "--start") => (b, a),
                _ => return Err("Expected ID --start N --end N".into()),
            };
            Ok(json!({"id":id,"start":frame_number(start)?,"end":frame_number(end)?}))
        }
        ("clear-span", [id]) => Ok(json!({"id":id})),
        ("move-span", [id, flag, start]) if flag == "--start" => {
            Ok(json!({"id":id,"start":frame_number(start)?}))
        }
        ("split-layer", [id, new_id, flag, frame]) if flag == "--frame" => {
            Ok(json!({"id":id,"new_id":new_id,"frame":frame_number(frame)?}))
        }
        _ => Err(format!("Invalid timing arguments. See {verb} --help")),
    }
}

pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"set_timeline","fps":12,"frames":24},{"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1},{"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25,"rotation":90,"scale_x":1.25,"easing":{"rotation":"ease-out"}}]"#;

pub(super) fn bounce(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err("Expected liris video bounce PROJECT OUTPUT.wav|- [--from N] [--to N] [--bit-depth 16|24|32f]".into());
    };
    let options = audio::bounce_options(flags, "--from", "--to", frame_number)?;
    let range = snapshot
        .document
        .video_audio_range(options.start, options.end)?;
    let mut output = audio::bounce_output(
        snapshot,
        target,
        Some(range.start),
        Some(range.end),
        options.depth,
    )?;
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

pub(super) fn gif_loop_count(loops: u32) -> Result<u32> {
    if loops > liris::GIF_MAX_LOOPS {
        return Err(format!(
            "GIF loop count must be from 0 to {}",
            liris::GIF_MAX_LOOPS
        ));
    }
    Ok(loops)
}

fn unsigned_number(value: &str) -> Option<u32> {
    value
        .parse()
        .ok()
        .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
}
