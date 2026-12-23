use std::path::Path;

use liris::{
    MAX_COMPOSITION_PIXELS, MAX_SYMBOL_DEPTH, MAX_SYMBOL_FRAMES, MAX_SYMBOL_NODES, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) fn positions(verb: &str) -> Option<usize> {
    match verb {
        "read-compositions" => Some(0),
        "read-composition"
        | "add-composition"
        | "set-composition"
        | "remove-composition"
        | "set-composition-instance"
        | "read-composition-unpack"
        | "unpack-composition" => Some(1),
        "precompose"
        | "place-composition"
        | "edit-composition"
        | "render-composition"
        | "preview-unpack-composition" => Some(2),
        _ => None,
    }
}

pub(crate) fn is_edit(verb: &str) -> bool {
    positions(verb).is_some()
        && !matches!(
            verb,
            "read-compositions"
                | "read-composition"
                | "render-composition"
                | "read-composition-unpack"
                | "preview-unpack-composition"
        )
}

pub(crate) fn edit(verb: &str, args: &[String]) -> Result<Value> {
    match verb {
        "add-composition" => return super::symbols::edit("add-symbol", args),
        "set-composition" => return super::symbols::edit("set-symbol", args),
        "remove-composition" => return super::symbols::edit("remove-symbol", args),
        "edit-composition" => return super::symbols::edit("edit-symbol", args),
        _ => {}
    }
    let count = positions(verb).expect("composition edit has defined parameters");
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Missing argument or option value. Run liris video describe {verb}"
        ));
    }
    let (args, flags) = args.split_at(count);
    let mut change = json!({"id":args[0]});
    let mut layers = Vec::new();
    if verb == "precompose" {
        change["instance"] = json!(args[1]);
    } else if verb == "place-composition" {
        change["composition"] = json!(args[1]);
    }
    let mut seen = std::collections::HashSet::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        if verb == "precompose" && flag == "--layer" {
            layers.push(value);
            continue;
        }
        if !seen.insert(flag) {
            return Err(format!("Repeated composition option {flag}"));
        }
        match (verb, flag) {
            ("precompose", "--name") => change["name"] = json!(value),
            (
                "place-composition" | "set-composition-instance",
                "--start" | "--end" | "--source-in",
            ) => change[flag[2..].replace('-', "_")] = json!(super::frame_number(value)?),
            ("place-composition", "--x" | "--y") => {
                change[&flag[2..]] = json!(crate::finite_number(value, flag)?)
            }
            _ => return Err(format!("Unknown option {flag} for {verb}")),
        }
    }
    if verb == "precompose" {
        change["layers"] = json!(layers);
    }
    Ok(change)
}

pub(crate) fn read(verb: &str, snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let mut result = match (verb, args) {
        ("read-compositions", []) => snapshot.document.read_compositions(),
        ("read-composition", [id]) => snapshot.document.read_composition(id)?,
        ("read-composition-unpack", [id]) => snapshot.document.inspect_unpack_composition(id)?,
        ("preview-unpack-composition", [id, output, flag, value]) if flag == "--frame" => {
            let frame = super::frame_number(value)?;
            let (png, plan) = snapshot
                .document
                .preview_unpack_composition_frame(id, frame)?;
            if output == "-" {
                return write_binary_stdout(&png);
            }
            crate::jpeg_cli::check_extension(output, false)?;
            snapshot
                .write_composition_unpack_preview(Path::new(output), &png)
                .map_err(|error| error.to_string())?;
            json!({"id":id,"output":output,"frame":frame,"bytes":png.len(),"plan":plan})
        }
        ("render-composition", [id, output, flags @ ..]) => {
            let frame = match flags {
                [] => 0,
                [flag, value] if flag == "--frame" => super::frame_number(value)?,
                _ => return Err("Expected ID OUTPUT.svg|- [--frame N]".into()),
            };
            if output == "-" {
                return write_binary_stdout(
                    snapshot.document.composition_svg(id, frame)?.as_bytes(),
                );
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
            {
                return Err("Composition output requires an .svg destination or -".into());
            }
            let bytes = snapshot
                .write_composition_svg(path, id, frame)
                .map_err(|error| error.to_string())?;
            json!({"id":id,"output":output,"frame":frame,"bytes":bytes})
        }
        _ => return Err(format!("Invalid arguments for {verb}")),
    };
    result["revision"] = json!(snapshot.revision);
    Ok(Some(result))
}

pub(crate) fn describe(verb: &str) -> (Vec<Value>, Vec<Value>, &'static str, String) {
    let id = || argument("id", "composition-id", true);
    let instance = || argument("id", "composition-instance-id", true);
    let start = |required| option("start", "parent-start-frame-inclusive", required);
    let end = || option("end", "parent-end-frame-exclusive", false);
    let source = || option("source-in", "zero-based-composition-frame", false);
    let example = |args: &str| format!("cut.json {args}");
    match verb {
        "add-composition" => {
            let (args, options, syntax, _) = super::symbols::describe("add-symbol");
            (
                args,
                options,
                syntax,
                example("opening --name Opening --width 1920 --height 1080 --frames 120"),
            )
        }
        "set-composition" | "remove-composition" | "edit-composition" => {
            let graphic = verb.replace("composition", "symbol");
            super::symbols::describe(&graphic)
        }
        "read-compositions" => (vec![], vec![], "", "cut.json".into()),
        "read-composition" => (vec![id()], vec![], "ID", example("opening")),
        "read-composition-unpack" => (
            vec![instance()],
            vec![],
            "ID",
            example("opening-1 --if-revision 2"),
        ),
        "preview-unpack-composition" => (
            vec![
                instance(),
                argument("output", "new-png-file-or-stdout", true),
            ],
            vec![option("frame", "zero-based-stage-frame", true)],
            "ID OUTPUT.png|- --frame N --if-revision N",
            example("opening-1 reviewed.png --frame 12 --if-revision 2"),
        ),
        "unpack-composition" => (
            vec![instance()],
            vec![],
            "ID --if-revision N",
            example("opening-1 --if-revision 2"),
        ),
        "render-composition" => (
            vec![id(), argument("output", "new-svg-file-or-stdout", true)],
            vec![option("frame", "zero-based-composition-frame", false)],
            "ID OUTPUT.svg|- [--frame N]",
            example("opening pose.svg --frame 3"),
        ),
        "precompose" => (
            vec![id(), argument("instance", "new-stage-layer-id", true)],
            vec![
                option("name", "string", true),
                json!({"name":"--layer","type":"root-picture-layer-id","required":true,"repeatable":true}),
            ],
            "ID INSTANCE --name NAME --layer ID [--layer ID …]",
            example("opening opening-1 --name Opening --layer shot --layer title-mark"),
        ),
        "place-composition" => (
            vec![instance(), argument("composition", "composition-id", true)],
            vec![
                start(true),
                end(),
                source(),
                option("x", "pixels", false),
                option("y", "pixels", false),
            ],
            "ID COMPOSITION --start N [--end N] [--source-in N] [--x X] [--y Y]",
            example("second opening --start 12 --end 18 --source-in 2"),
        ),
        "set-composition-instance" => (
            vec![instance()],
            vec![start(false), end(), source()],
            "ID [--start N] [--end N] [--source-in N]",
            example("second --source-in 3"),
        ),
        _ => unreachable!("composition verb has discovery"),
    }
}

pub(crate) fn help() -> Value {
    json!({
        "precompose":"Move a contiguous selection of unlocked root picture layers to a new composition and replace them with one instance. Layer arguments can arrive in any order; picture paint order is retained. The new composition starts at the earliest selected layer or key and inherits the stage viewport. Footage keeps its editable source handles.",
        "time":"All projects and nested compositions share the saved frame rate. Ranges are zero-based, start-inclusive and end-exclusive. Source-in is the composition frame at the first visible parent frame. A trim without a new source-in preserves the source clock. Move-span moves the source clock, and split keeps both halves in sync.",
        "edit":"Use edit-composition with ordinary layer, keyframe, position, span, split, slip and nested placement batch changes. Compositions keep independent picture artwork, including plain vectors, stills and embedded PNG or MOV sequences and linked footage.",
        "scope":"Nested audio, footage linked to a sound clip, live text, Smart Objects, separate frame rates and grouped root selections are outside this scope. Unlink audio or place video-only to precompose its picture. Caption tracks and existing stage audio and text stay on the stage.",
        "output":"Composition viewports clip their contents. Render the stage as a still or native MOV, APNG or frame sequence. Editable timeline interchange does not port compositions.",
        "unpack":"Expand a visible root composition into one editable group with its original viewport clip. The definition and other instances stay available. Child ranges are translated from the signed source origin and cropped to the instance's parent span. Read the proposed IDs, then preview a stage frame without saving. The preview requires that frame's PNG to remain byte-identical.",
        "unpack_scope":"Static normal instances at native size support translation and flat normal vector, still and sequence layers with no child animation, masks, or nested instances. Locked content, saved instance track ownership, referenced layers, and unsupported motion or layer composition state prevent the edit.",
        "limits":{"frames":MAX_SYMBOL_FRAMES,"nesting":MAX_SYMBOL_DEPTH,"nodes":MAX_SYMBOL_NODES,"nested_source_pixels_per_frame":MAX_COMPOSITION_PIXELS},
        "batch_example":[{"op":"precompose","id":"opening","instance":"opening-1","name":"Opening","layers":["shot","mark"]},
            {"op":"place_composition","id":"second","composition":"opening","start":20,"source_in":2}]
    })
}
