use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    CaptionFormat, FONT_IMPORT_MAX_BYTES, MAX_CAPTION_BYTES, MAX_CAPTION_CUES, MAX_CAPTION_TEXT,
    MAX_CAPTION_TRACKS, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source, write_binary_stdout};

const EDITS: &[&str] = &[
    "add-caption-track",
    "set-caption-track",
    "remove-caption-track",
    "add-caption",
    "set-caption",
    "split-caption",
    "merge-caption-with-next",
    "duplicate-caption",
    "remove-caption",
    "import-captions",
    "add-title",
];

pub(crate) fn is_edit(verb: &str) -> bool {
    EDITS.contains(&verb)
}

pub(crate) fn requires_revision(verb: &str) -> bool {
    matches!(verb, "merge-caption-with-next" | "duplicate-caption")
}

pub(crate) fn positions(verb: &str) -> Option<usize> {
    match verb {
        "read-captions" => Some(0),
        "add-caption-track" | "set-caption-track" | "remove-caption-track" => Some(1),
        "add-caption"
        | "set-caption"
        | "remove-caption"
        | "import-captions"
        | "merge-caption-with-next"
        | "export-captions"
        | "add-title" => Some(2),
        "split-caption" | "duplicate-caption" => Some(3),
        _ => None,
    }
}

fn format_for(path: &str, explicit: Option<&str>) -> Result<CaptionFormat> {
    if let Some(explicit) = explicit {
        return CaptionFormat::parse(explicit);
    }
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .ok_or("Provide --format srt or vtt for stdin/stdout or unrecognized extensions")?;
    CaptionFormat::parse(extension)
}

pub(crate) fn edit(verb: &str, args: &[String]) -> Result<Value> {
    let positions = positions(verb).expect("caption edit has defined arguments");
    if args.len() < positions {
        return Err(format!(
            "Missing arguments. Run liris video describe {verb}"
        ));
    }
    let (args, flags) = args.split_at(positions);
    let mut change = match verb {
        "add-caption-track" | "set-caption-track" | "remove-caption-track" => json!({"id":args[0]}),
        "add-caption" | "set-caption" | "remove-caption" | "merge-caption-with-next" => {
            json!({"track":args[0], "id":args[1]})
        }
        "split-caption" | "duplicate-caption" => {
            json!({"track":args[0], "id":args[1], "new_id":args[2]})
        }
        "import-captions" => json!({"track":args[0], "name":args[0]}),
        "add-title" => json!({"id":args[0], "text":args[1]}),
        _ => unreachable!("read verbs are dispatched separately"),
    };
    let mut seen = std::collections::HashSet::new();
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for every caption or title option".into());
    }
    let mut input_format = None;
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        if !seen.insert(flag) {
            return Err(format!("Repeated option {flag}"));
        }
        match (verb, flag) {
            ("import-captions", "--format") => input_format = Some(value),
            (
                "add-caption-track" | "set-caption-track" | "import-captions",
                "--name" | "--language",
            )
            | ("add-caption" | "set-caption", "--text")
            | ("add-title", "--align" | "--fill" | "--font") => change[&flag[2..]] = json!(value),
            ("set-caption-track", "--enabled" | "--locked") => {
                change[&flag[2..]] = json!(
                    value
                        .parse::<bool>()
                        .map_err(|_| format!("{flag} requires true or false"))?
                )
            }
            ("set-caption-track", "--style") => {
                change["style"] = serde_json::from_str(value)
                    .map_err(|error| format!("Invalid caption style JSON: {error}"))?
            }
            ("add-caption" | "set-caption" | "add-title", "--start" | "--end")
            | ("split-caption", "--frame")
            | ("duplicate-caption", "--start") => {
                change[&flag[2..]] = json!(super::frame_number(value)?)
            }
            ("add-title", "--x" | "--y" | "--size") => {
                change[&flag[2..]] = json!(crate::finite_number(value, flag)?)
            }
            ("add-title", "--font-file") => {
                change["font_data"] =
                    json!(STANDARD.encode(read_source(value, FONT_IMPORT_MAX_BYTES, "title font")?))
            }
            _ => return Err(format!("Unknown option {flag} for {verb}")),
        }
    }
    if verb == "import-captions" {
        change["format"] = json!(format_for(&args[1], input_format)?);
        let source = read_source(&args[1], MAX_CAPTION_BYTES, "caption sidecar")?;
        change["source"] =
            json!(String::from_utf8(source).map_err(|_| "Caption sidecar must be UTF-8")?);
    }
    Ok(change)
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    if !args.is_empty() {
        return Err("Expected liris video read-captions PROJECT [--if-revision N]".into());
    }
    let mut result = snapshot.document.read_captions()?;
    result["revision"] = json!(snapshot.revision);
    Ok(Some(result))
}

pub(crate) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let (track, output, explicit) = match args {
        [track, output] => (track, output, None),
        [track, output, flag, format] if flag == "--format" => {
            (track, output, Some(format.as_str()))
        }
        _ => {
            return Err(
                "Expected liris video export-captions PROJECT TRACK FILE|- [--format srt|vtt]"
                    .into(),
            );
        }
    };
    let format = format_for(output, explicit)?;
    if output == "-" {
        return write_binary_stdout(snapshot.document.export_captions(track, format)?.as_bytes());
    }
    let bytes = snapshot
        .write_captions(Path::new(output), track, format)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"track":track,"output":output,"format":format,"bytes":bytes}),
    ))
}

pub(crate) fn describe(verb: &str) -> (Vec<Value>, Vec<Value>, &'static str, String) {
    let track = || argument("track", "caption-track-id", true);
    let id = || argument("id", "caption-cue-id", true);
    let range = || {
        [
            option("start", "start-frame-inclusive", true),
            option("end", "end-frame-exclusive", true),
        ]
    };
    let name = || option("name", "string", false);
    let language = || option("language", "language-tag", false);
    let format = || option("format", "srt|vtt", false);
    let example = |input: &str| format!("cut.json {input}");
    match verb {
        "read-captions" => (vec![], vec![], "", "cut.json".into()),
        "add-caption-track" => (
            vec![track()],
            vec![option("name", "string", true), language()],
            "TRACK --name NAME [--language TAG]",
            example("english --name English --language en"),
        ),
        "set-caption-track" => (
            vec![track()],
            vec![
                name(),
                language(),
                option("enabled", "boolean", false),
                option("locked", "boolean", false),
                option("style", "caption-style-object", false),
            ],
            "TRACK [--name NAME] [--language TAG] [--enabled BOOL] [--locked BOOL] [--style JSON]",
            example("english --style '{\"margin\":0.1,\"size\":0.06}'"),
        ),
        "remove-caption-track" => (vec![track()], vec![], "TRACK", example("english")),
        "add-caption" => (
            vec![track(), id()],
            range()
                .into_iter()
                .chain([option("text", "multiline-utf8", true)])
                .collect(),
            "TRACK ID --start FRAME --end FRAME --text TEXT",
            example("english opening --start 12 --end 62 --text 'Morning in the Alps'"),
        ),
        "set-caption" => (
            vec![track(), id()],
            vec![
                option("start", "start-frame-inclusive", false),
                option("end", "end-frame-exclusive", false),
                option("text", "multiline-utf8", false),
            ],
            "TRACK ID [--start FRAME] [--end FRAME] [--text TEXT]",
            example("english opening --end 66"),
        ),
        "remove-caption" => (
            vec![track(), id()],
            vec![],
            "TRACK ID",
            example("english opening"),
        ),
        "split-caption" => (
            vec![
                track(),
                id(),
                argument("new_id", "new-caption-cue-id", true),
            ],
            vec![option("frame", "frame-inside-cue", true)],
            "TRACK ID NEW_ID --frame FRAME",
            example("english opening opening-2 --frame 42"),
        ),
        "merge-caption-with-next" => (
            vec![track(), id()],
            vec![],
            "TRACK ID --if-revision N",
            example("english opening --if-revision 3"),
        ),
        "duplicate-caption" => (
            vec![
                track(),
                id(),
                argument("new_id", "new-caption-cue-id", true),
            ],
            vec![option("start", "free-start-frame-inclusive", true)],
            "TRACK ID NEW_ID --start FRAME --if-revision N",
            example("english opening opening-copy --start 84 --if-revision 4"),
        ),
        "import-captions" => (
            vec![
                track(),
                argument("source", "srt-or-vtt-file-or-stdin", true),
            ],
            vec![format(), name(), language()],
            "TRACK FILE|- [--format srt|vtt] [--name NAME] [--language TAG]",
            example("english subtitles.srt --name English --language en"),
        ),
        "export-captions" => (
            vec![
                track(),
                argument("output", "new-srt-or-vtt-file-or-stdout", true),
            ],
            vec![format()],
            "TRACK FILE|- [--format srt|vtt]",
            example("english subtitles.vtt"),
        ),
        "add-title" => (
            vec![
                argument("id", "new-layer-id", true),
                argument("text", "multiline-utf8", true),
            ],
            range()
                .into_iter()
                .chain([
                    option("x", "board-x-pixels", true),
                    option("y", "board-y-pixels", true),
                    option("size", "font-pixels", false),
                    option("align", "left|center|right", false),
                    option("fill", "hex-color", false),
                    option("font", "embedded-font-id", false),
                    option("font-file", "local-ttf-file", false),
                ])
                .collect(),
            "ID TEXT --start FRAME --end FRAME --x X --y Y [--size PX] [--align left|center|right] [--fill HEX] [--font ID|--font-file PATH]",
            example("opening 'Above the treeline' --start 0 --end 80 --x 40 --y 42 --size 52"),
        ),
        _ => unreachable!("caption verb has defined discovery"),
    }
}

pub(crate) fn help() -> Value {
    json!({
        "timing":"Cue and title ranges are zero-based, start-inclusive and end-exclusive. Imports round milliseconds to the nearest project frame, with a minimum of one frame. Exports round frame boundaries to milliseconds. Cues may touch, but overlapping or out-of-timeline cues fail. Caption frames stay fixed when other clips move or ripple.",
        "merge_with_next":"Join the selected cue to its next chronological neighbor on the same track. Keep the first ID and every line, inserting one newline between the texts. Any gap takes on the merged caption. Over-limit text fails.",
        "duplicate":"Duplicate text and duration into a free interval on the same track. Use a new cue ID and an explicit start frame. Existing cues keep their ranges.",
        "tracks":"Tracks have independent names, language, enabled and locked settings. Disabled tracks can export sidecars. Locked tracks reject cue and settings changes until unlocked.",
        "sidecars":"UTF-8 SRT and WebVTT with Unicode, multiline plain text and common text entities. WebVTT NOTE blocks are ignored. Styling tags, STYLE/REGION blocks, positions and other timing settings are rejected with an error. Cues receive native IDs on import and Track style stays in the project. Sidecar exports use the whole selected track.",
        "style":{"font":"embedded font ID or empty for the bundled face","size":"0.015 to 0.15 of board height", "margin":"0 to 0.4 of board height", "fill":"#rrggbb or #rrggbbaa", "background":"#rrggbb or #rrggbbaa", "align":"left|center|right", "anchor":"top|middle|bottom"},
        "burn":"Choose one enabled track with --burn-captions TRACK for a PNG or JPEG with --frame, or a QuickTime MOV. Burn-in is placed in the chosen board and defaults off. Caption burn-in uses bundled DejaVu Sans or the track’s chosen embedded font. A missing glyph reports the cue, and sidecars preserve the original Unicode.",
        "titles":"Add a timed editable text layer using the bundled font, a project font ID or a local TrueType file. Standard layer and text edits style it and timeline keys animate it.",
        "limits":{"tracks":MAX_CAPTION_TRACKS,"cues_total":MAX_CAPTION_CUES,"characters_per_cue":MAX_CAPTION_TEXT,"lines_per_cue":4,"sidecar_bytes":MAX_CAPTION_BYTES},
        "batch_example":[{"op":"add_caption_track","id":"english","name":"English","language":"en"},{"op":"add_caption","track":"english","id":"opening","start":12,"end":62,"text":"Morning in the Alps"}]
    })
}
