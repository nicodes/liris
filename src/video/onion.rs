use std::{collections::HashSet, path::Path};

use liris::{
    ANIMATION_MAX_FRAMES, Artboard, ONION_MAX_NEIGHBORS, OnionOptions, OnionRange, PNG_MAX_SCALE,
    Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, write_binary_stdout};

pub(crate) const SYNTAX: &str = "OUTPUT.png|- --frame N [--board ID] [--scale N] [--from N --to N | --all true | [--before N] [--after N]] [--opacity A] [--tint BOOL] [--fade BOOL] [--outlines BOOL] [--keys-only BOOL] [--before-color #RRGGBB] [--after-color #RRGGBB] [--overlay-only BOOL]";

pub(crate) fn options_help() -> Vec<Value> {
    let defaults = OnionOptions::default();
    vec![
        json!({"name":"--frame","type":"zero-based-frame","required":true}),
        json!({"name":"--board","type":"board-id","required":false}),
        json!({"name":"--scale","required":false,"type":"integer","minimum":1,"maximum":PNG_MAX_SCALE,"default":defaults.scale}),
        json!({"name":"--before","required":false,"type":"integer","minimum":0,"maximum":ONION_MAX_NEIGHBORS,"default":defaults.before}),
        json!({"name":"--after","required":false,"type":"integer","minimum":0,"maximum":ONION_MAX_NEIGHBORS,"default":defaults.after}),
        json!({"name":"--from","required":false,"type":"zero-based-frame","required_with":"--to"}),
        json!({"name":"--to","required":false,"type":"zero-based-frame","required_with":"--from"}),
        json!({"name":"--all","type":"boolean","values":[true],"required":false}),
        json!({"name":"--opacity","required":false,"type":"number","minimum":0,"maximum":1,"default":defaults.opacity}),
        json!({"name":"--tint","required":false,"type":"boolean","default":defaults.tint}),
        json!({"name":"--fade","required":false,"type":"boolean","default":defaults.fade}),
        json!({"name":"--outlines","required":false,"type":"boolean","default":defaults.outlines}),
        json!({"name":"--keys-only","required":false,"type":"boolean","default":defaults.keys_only}),
        json!({"name":"--before-color","required":false,"type":"hex-rgb","default":defaults.before_color}),
        json!({"name":"--after-color","required":false,"type":"hex-rgb","default":defaults.after_color}),
        json!({"name":"--overlay-only","required":false,"type":"boolean","default":defaults.overlay_only}),
    ]
}

pub(crate) fn help() -> Value {
    json!({
        "behavior":"Renders ghost artwork over the current frame, or returns transparent ghosts with overlay-only. Hidden and locked layers are excluded from ghosts. A relative range requires at least one of before and after to be greater than zero.",
        "range":"Choose an inclusive fixed range with from and to, the entire timeline with all:true, or relative before/after neighbors. The current frame is always excluded from ghosts, even when it is the entire fixed range.",
        "maximum_range_frames":ANIMATION_MAX_FRAMES,
        "tint":"Tints earlier frames blue and later frames green by default. With fade enabled, opacity decreases inversely with frame distance.",
        "keys_only":"Limits ghosts to frames with eligible keys or span starts.",
        "selection_alias":"@selection",
        "options":options_help(),
        "set_example":{"op":"set_onion","id":"@selection","enabled":false},
        "solo_example":{"op":"set_onion","id":"@selection","solo":true},
        "file_response":["revision","output","bytes","frame","scale","board","overlay_only"],
        "range_file_response":{"fixed":["from","to"],"all":["all"]}
    })
}

pub(crate) fn edit(id: &str, flags: &[String]) -> Result<Value> {
    match flags {
        [] => Ok(json!({"id":id})),
        [flag] if flag == "--solo" => Ok(json!({"id":id,"solo":true})),
        [flag, value] if flag == "--enabled" => {
            Ok(json!({"id":id,"enabled":boolean(value,"enabled")?}))
        }
        _ => Err("Expected set-onion ID [--enabled true|false | --solo]".into()),
    }
}

fn boolean(value: &str, field: &str) -> Result<bool> {
    value
        .parse()
        .map_err(|_| format!("Onion {field} must be true or false"))
}

fn color<'a>(value: &'a str, field: &str) -> Result<&'a str> {
    if value
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        Ok(value)
    } else {
        Err(format!("Onion {field} must use #RRGGBB"))
    }
}

pub(crate) fn parse<'a>(
    fields: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<OnionOptions<'a>> {
    let mut options = OnionOptions::default();
    let mut seen = HashSet::new();
    let mut from = None;
    let mut to = None;
    let mut all = false;
    for (key, value) in fields {
        if !seen.insert(key) {
            return Err(format!("Repeated onion option {key:?}"));
        }
        match key {
            "frame" => options.frame = super::frame_number(value)?,
            "from" => from = Some(super::frame_number(value)?),
            "to" => to = Some(super::frame_number(value)?),
            "all" => {
                if !boolean(value, key)? {
                    return Err("Onion all requires true".into());
                }
                all = true;
            }

            "board" if Artboard::is_valid_id(value) => options.board = Some(value),
            "board" => return Err("Invalid artboard ID".into()),
            "scale" => {
                options.scale = super::frame_number(value)
                    .ok()
                    .filter(|scale| (1..=PNG_MAX_SCALE).contains(scale))
                    .ok_or_else(|| {
                        format!("Onion scale must be an integer from 1 to {PNG_MAX_SCALE}")
                    })?;
            }
            "before" | "after" => {
                let count = super::frame_number(value)
                    .ok()
                    .filter(|count| *count <= ONION_MAX_NEIGHBORS)
                    .ok_or_else(|| {
                        format!("Onion {key} must be an integer from 0 to {ONION_MAX_NEIGHBORS}")
                    })?;
                if key == "before" {
                    options.before = count;
                } else {
                    options.after = count;
                }
            }
            "opacity" => {
                options.opacity = value
                    .parse::<f64>()
                    .ok()
                    .filter(|opacity| (0.0..=1.0).contains(opacity))
                    .ok_or("Onion opacity must be between 0 and 1")?;
            }
            "tint" => options.tint = boolean(value, key)?,
            "fade" => options.fade = boolean(value, key)?,
            "outlines" => options.outlines = boolean(value, key)?,
            "keys_only" => options.keys_only = boolean(value, key)?,
            "overlay_only" => options.overlay_only = boolean(value, key)?,
            "before_color" => options.before_color = color(value, key)?,
            "after_color" => options.after_color = color(value, key)?,
            _ => return Err(format!("Unknown onion option {key:?}")),
        }
    }
    if !seen.contains("frame") {
        return Err("Onion rendering requires a zero-based frame".into());
    }
    if (from.is_some() || to.is_some() || all)
        && (seen.contains("before") || seen.contains("after"))
    {
        return Err("Fixed or all onion ranges cannot be combined with before or after".into());
    }
    options.range = match (from, to, all) {
        (Some(from), Some(to), false) => {
            let length = to
                .checked_sub(from)
                .ok_or("Onion range requires from <= to")?;
            if length >= ANIMATION_MAX_FRAMES {
                return Err(format!(
                    "Onion range supports at most {ANIMATION_MAX_FRAMES} frames"
                ));
            }
            OnionRange::Fixed { from, to }
        }
        (None, None, true) => OnionRange::All,
        (None, None, false) if options.before != 0 || options.after != 0 => OnionRange::Relative,
        (None, None, false) => {
            return Err("Onion rendering requires at least one neighboring frame".into());
        }
        _ => return Err("Choose paired from and to, or all:true".into()),
    };
    Ok(options)
}

pub(crate) fn render(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!("Expected onion PROJECT {SYNTAX}"));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each onion option".into());
    }
    let fields = flags
        .chunks_exact(2)
        .map(|pair| {
            let key = pair[0]
                .strip_prefix("--")
                .filter(|key| !key.contains('_'))
                .ok_or_else(|| format!("Unknown onion option {:?}", pair[0]))?;
            Ok((key.replace('-', "_"), pair[1].as_str()))
        })
        .collect::<Result<Vec<_>>>()?;
    let options = parse(fields.iter().map(|(key, value)| (key.as_str(), *value)))?;
    if target == "-" {
        return write_binary_stdout(&snapshot.document.render_onion(options)?);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return Err("Onion output requires a .png filename or -".into());
    }
    let mut report = json!({
        "revision":snapshot.revision,"output":target,"frame":options.frame,"scale":options.scale,"overlay_only":options.overlay_only,
    });
    if let Some(board) = options.board {
        report["board"] = json!(board);
    }
    match options.range {
        OnionRange::Fixed { from, to } => {
            report["from"] = json!(from);
            report["to"] = json!(to);
        }
        OnionRange::All => report["all"] = json!(true),
        OnionRange::Relative => {}
    }
    let bytes = snapshot
        .write_onion(path, options)
        .map_err(|error| error.to_string())?;
    report["bytes"] = json!(bytes);
    Ok(Some(report))
}
