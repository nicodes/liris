use crate::{Result, argument, option};
use serde_json::{Value, json};

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !matches!(verb, "add-adjustment-layer" | "set-adjustment-layer") {
        return None;
    }
    let adding = verb == "add-adjustment-layer";
    let example = if adding {
        "film.json grade --start 12 --end 48 --if-revision 3"
    } else {
        "film.json grade --black '#163a57' --white '#f7dc9d' --amount 0.6 --if-revision 4"
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT ID [--start FRAME --end FRAME] [--black HEX --white HEX --amount N] --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("id","video-adjustment-layer-id",true)],
        "options":[option("start","frame",adding),option("end","exclusive-frame",adding),
            option("black","hex-rgb",false),option("white","hex-rgb",false),
            option("amount","number-from-0-to-1",false),option("if-revision","nonnegative-integer",true)],
        "adjustment":{"kind":"tint","black":[0,0,0],"white":[255,255,255],"amount":1.0},
        "behavior":"Tint the composite of all lower layers in an inclusive-start, exclusive-end range. Keep alpha and leave upper layers untouched. Add creates a grayscale adjustment above existing layers. Set updates the effect and optionally replaces its span. The adjustment remains an editable top-level layer.",
        "examples":[format!("liris video {verb} {example}")],
        "maximum_layers":liris::MAX_VIDEO_ADJUSTMENTS
    }))
}

fn color(text: &str) -> Result<[u8; 3]> {
    let value = text
        .strip_prefix('#')
        .filter(|value| value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("Tint colors must use #RRGGBB")?;
    Ok([0, 2, 4]
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).expect("checked hex")))
}

pub(crate) fn edits(verb: &str, args: &[String]) -> Result<Vec<Value>> {
    let [id, flags @ ..] = args else {
        return Err("Provide an adjustment layer ID".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for every adjustment option".into());
    }
    let adding = verb == "add-adjustment-layer";
    let (mut start, mut end, mut black, mut white, mut amount) = (None, None, None, None, None);
    for [flag, value] in flags.as_chunks::<2>().0 {
        match flag.as_str() {
            "--start" if start.is_none() => start = Some(super::frame_number(value)?),
            "--end" if end.is_none() => end = Some(super::frame_number(value)?),
            "--black" if black.is_none() => black = Some(color(value)?),
            "--white" if white.is_none() => white = Some(color(value)?),
            "--amount" if amount.is_none() => amount = Some(crate::finite_number(value, flag)?),
            _ => return Err(format!("Unknown or repeated adjustment option {flag}")),
        }
    }
    let adjustment = json!({"kind":"tint","black":black.unwrap_or([0;3]),
        "white":white.unwrap_or([255;3]),"amount":amount.unwrap_or(1.0)});
    let mut edits = if adding {
        vec![
            json!({"op":"create","kind":"rectangle","id":id,"x":0,"y":0,"width":1,"height":1,"fill":"none","adjustment":adjustment}),
        ]
    } else {
        let mut patch = json!({});
        if let Some(black) = black {
            patch["black"] = json!(black);
        }
        if let Some(white) = white {
            patch["white"] = json!(white);
        }
        if let Some(amount) = amount {
            patch["amount"] = json!(amount);
        }
        vec![json!({"op":"set_adjustment","id":id,"patch":patch})]
    };
    match (start, end) {
        (Some(start), Some(end)) => {
            edits.push(json!({"op":"set_span","id":id,"start":start,"end":end}))
        }
        (None, None) if !adding => {}
        _ => return Err("Specify both --start FRAME and --end FRAME".into()),
    }
    Ok(edits)
}
