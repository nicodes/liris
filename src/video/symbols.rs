use std::path::Path;

use liris::{MAX_SYMBOL_DEPTH, MAX_SYMBOL_FRAMES, MAX_SYMBOL_NODES, MAX_SYMBOLS, Snapshot};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) fn positions(verb: &str) -> Option<usize> {
    match verb {
        "read-symbols" => Some(0),
        "read-symbol" | "add-symbol" | "set-symbol" | "remove-symbol" | "set-symbol-instance" => {
            Some(1)
        }
        "place-symbol" | "edit-symbol" | "render-symbol" => Some(2),
        _ => None,
    }
}

pub(crate) fn is_edit(verb: &str) -> bool {
    positions(verb).is_some() && !matches!(verb, "read-symbols" | "read-symbol" | "render-symbol")
}

pub(crate) fn edit(verb: &str, args: &[String]) -> Result<Value> {
    let count = positions(verb).expect("symbol edit has arguments");
    if args.len() < count {
        return Err(format!("Missing symbol arguments. Run describe {verb}"));
    }
    let (args, flags) = args.split_at(count);
    let id = &args[0];
    let mut change = json!({"id":id});
    if verb == "place-symbol" {
        change["symbol"] = json!(args[1]);
    }
    if verb == "edit-symbol" {
        let source = if args[1] == "-" {
            crate::read_source("-", 512 * 1024, "symbol changes")?
        } else {
            args[1].as_bytes().to_vec()
        };
        change["changes"] = serde_json::from_slice(&source)
            .map_err(|error| format!("Invalid symbol changes: {error}"))?;
    }
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for each symbol option".into());
    }
    let mut seen = std::collections::HashSet::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        if !seen.insert(flag) {
            return Err(format!("Repeated symbol option {flag}"));
        }
        let property = match (verb, flag) {
            ("add-symbol" | "set-symbol", "--name")
            | ("add-symbol", "--source")
            | ("set-symbol-instance", "--symbol")
            | ("place-symbol" | "set-symbol-instance", "--playback") => json!(value),
            ("add-symbol" | "set-symbol", "--frames")
            | ("place-symbol", "--start" | "--end")
            | ("place-symbol" | "set-symbol-instance", "--offset") => {
                json!(super::frame_number(value)?)
            }
            ("add-symbol", "--width" | "--height") | ("place-symbol", "--x" | "--y") => {
                json!(crate::finite_number(value, flag)?)
            }
            _ => return Err(format!("Unknown symbol option {flag} for {verb}")),
        };
        change[&flag[2..]] = property;
    }
    Ok(change)
}

pub(crate) fn read(verb: &str, snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let mut result = match (verb, args) {
        ("read-symbols", []) => snapshot.document.read_symbols(),
        ("read-symbol", [id]) => snapshot.document.read_symbol(id)?,
        ("render-symbol", [id, output, rest @ ..]) => {
            let frame = match rest {
                [] => 0,
                [flag, value] if flag == "--frame" => super::frame_number(value)?,
                _ => return Err("Expected ID OUTPUT.svg|- [--frame N]".into()),
            };
            if output == "-" {
                return write_binary_stdout(snapshot.document.symbol_svg(id, frame)?.as_bytes());
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
            {
                return Err("Symbol output requires an .svg extension or -".into());
            }
            let bytes = snapshot
                .write_symbol_svg(path, id, frame)
                .map_err(|error| error.to_string())?;
            json!({"id":id,"output":output,"bytes":bytes,"frame":frame})
        }
        _ => return Err(format!("Invalid arguments for {verb}")),
    };
    result["revision"] = json!(snapshot.revision);
    Ok(Some(result))
}

pub(crate) fn describe(verb: &str) -> (Vec<Value>, Vec<Value>, &'static str, String) {
    let symbol = || argument("id", "symbol-id", true);
    let instance = || argument("id", "instance-layer-id", true);
    let frames = || option("frames", "symbol-frame-count", false);
    let name = |required| option("name", "string", required);
    let playback = || {
        [
            option("offset", "zero-based-symbol-frame", false),
            option("playback", "loop|once|hold", false),
        ]
    };
    let example = |args: &str| format!("stage.json {args}");
    match verb {
        "read-symbols" => (vec![], vec![], "", "stage.json".into()),
        "read-symbol" => (vec![symbol()], vec![], "ID", example("flag")),
        "render-symbol" => (
            vec![symbol(), argument("output", "new-svg-file-or-stdout", true)],
            vec![option("frame", "zero-based-symbol-frame", false)],
            "ID OUTPUT.svg|- [--frame N]",
            example("flag pose.svg --frame 2"),
        ),
        "add-symbol" => (
            vec![symbol()],
            vec![
                name(true),
                option("width", "pixels", true),
                option("height", "pixels", true),
                frames(),
                option("source", "root-layer-id-or-@selection", false),
            ],
            "ID --name NAME --width PX --height PX [--frames N] [--source LAYER]",
            example("flag --name Flag --width 120 --height 80 --frames 8"),
        ),
        "set-symbol" => (
            vec![symbol()],
            vec![name(false), frames()],
            "ID [--name NAME] [--frames N]",
            example("flag --frames 12"),
        ),
        "remove-symbol" => (vec![symbol()], vec![], "ID", example("flag")),
        "edit-symbol" => (
            vec![
                symbol(),
                argument("changes", "scoped-edit-array-or-stdin", true),
            ],
            vec![],
            "ID JSON|-",
            example(
                "flag '[{\"op\":\"create\",\"id\":\"cloth\",\"kind\":\"rectangle\",\"x\":0,\"y\":0,\"width\":80,\"height\":30,\"fill\":\"#d23c49\"}]'",
            ),
        ),
        "place-symbol" => (
            vec![instance(), argument("symbol", "symbol-id", true)],
            playback()
                .into_iter()
                .chain([
                    option("x", "pixels", true),
                    option("y", "pixels", true),
                    option("start", "stage-start-frame-inclusive", false),
                    option("end", "stage-end-frame-exclusive", false),
                ])
                .collect(),
            "ID SYMBOL --x X --y Y [--offset N] [--playback loop|once|hold] [--start N --end N]",
            example("left-flag flag --x 20 --y 38 --offset 2 --playback loop"),
        ),
        "set-symbol-instance" => (
            vec![instance()],
            playback()
                .into_iter()
                .chain([option("symbol", "symbol-id", false)])
                .collect(),
            "ID [--symbol ID] [--offset N] [--playback loop|once|hold]",
            example("left-flag --playback once"),
        ),
        _ => unreachable!("symbol verb has description"),
    }
}

pub(crate) fn help() -> Value {
    json!({
        "timing":"Frame indices are zero-based. Instance start is inclusive and end is exclusive. The symbol frame is the parent frame minus instance start, plus the offset. Loop wraps through all symbol frames, once clamps at the last frame and hold always evaluates the offset. Each nested instance uses its immediate parent symbol frame.",
        "instances":"Place with independent position, transform, opacity, span and standard motion keys. The registration point is the symbol origin. An untimed stage render evaluates frame zero. Timing and visibility sampled for a frame are exposed by sample.",
        "source":"Definitions have their own vector layers, groups and keyframes. --source copies an existing root vector layer and aligns its top-left bounds with the definition origin. Definitions can reference other definitions. Raster sources, live type, color tokens and audio are outside the symbol scope.",
        "edits":"Use edit-symbol to apply one atomic batch of ordinary vector, grouping, visibility, span, or keyframe edits to a definition. Add nested references with place_symbol inside a scoped edit. A used symbol cannot be removed.",
        "render":"The native still and animated renderers resolve symbol instances. Use Lottie frames mode. render-symbol renders an isolated definition as SVG.",
        "limits":{"definitions":MAX_SYMBOLS,"nested_levels":MAX_SYMBOL_DEPTH,"frames_per_symbol":MAX_SYMBOL_FRAMES,"symbol_nodes":MAX_SYMBOL_NODES},
        "batch_example":[{"op":"add_symbol","id":"flag","name":"Flag","width":120,"height":80,"frames":8},
         {"op":"edit_symbol","id":"flag","changes":[{"op":"create","kind":"rectangle","id":"cloth","x":0,"y":0,"width":90,"height":40,"fill":"#fa4351"}]},
         {"op":"place_symbol","id":"flag-left","symbol":"flag","x":18,"y":20,"offset":1,"playback":"loop"}]
    })
}
