use liris::{
    EditBatch, MOTION_MAX_KEYS, MOTION_MAX_LAYERS, MOTION_MAX_PIXELS, ProjectEdit, ProjectError,
    ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

pub(crate) const VERBS: &[&str] = &[
    "read-motion",
    "set-mask-key",
    "set-depth-key",
    "set-camera-key",
    "set-light-key",
    "set-matte",
    "remove-motion-key",
    "clear-layer-motion",
    "clear-motion",
];

type Field = (&'static str, &'static str, bool);
const LAYER_FRAME: &[Field] = &[("layer", "layer-id", true), ("frame", "frame", true)];
const FRAME: &[Field] = &[("frame", "frame", true)];
const LAYER: &[Field] = &[("layer", "layer-id", true)];
const EASE: Field = ("interpolation", "linear|hold", false);

struct Command {
    edit: &'static str,
    positions: &'static [Field],
    options: &'static [Field],
    example: &'static str,
    behavior: &'static str,
}

fn command(verb: &str) -> Command {
    let (edit, positions, options, example, behavior) = match verb {
        "read-motion" => (
            "read",
            &[][..],
            &[("frame", "frame", false)][..],
            "--frame 6",
            "Inspect saved keys, matte source references, and evaluated controls at an optional frame.",
        ),
        "set-mask-key" => (
            "set_mask_key",
            LAYER_FRAME,
            &[
                ("x", "number", true),
                ("y", "number", true),
                ("width", "number", true),
                ("height", "number", true),
                ("opacity", "number", false),
                EASE,
            ][..],
            "card 6 --x 12 --y 4 --width 46 --height 42 --opacity 0.7",
            "Set a rectangular mask in local pixel coordinates: from the top left of a layer, or from the origin of a group or composition. Its opacity is 0 to 1. The mask follows the animated transform of the picture.",
        ),
        "set-depth-key" => (
            "set_depth_key",
            LAYER_FRAME,
            &[("z", "number", true), EASE][..],
            "card 0 --z 0",
            "Opt a picture into the camera and ambient rig. Positive scene depth lies farther from the front-facing camera.",
        ),
        "set-camera-key" => (
            "set_camera_key",
            FRAME,
            &[
                ("x", "number", true),
                ("y", "number", true),
                ("zoom", "number", true),
                ("distance", "number", true),
                EASE,
            ][..],
            "12 --x 72 --y 40 --zoom 120 --distance 80",
            "Set where the front-facing camera centers the single artboard. Projection scale is zoom divided by distance plus layer depth.",
        ),
        "set-light-key" => (
            "set_light_key",
            FRAME,
            &[
                ("intensity", "percent", true),
                ("color", "hex-rgb", false),
                EASE,
            ][..],
            "12 --intensity 40 --color '#ffffff'",
            "Key ambient light on layers with depth keys. Intensity is 0 to 400 percent. White at 100 percent is neutral.",
        ),
        "set-matte" => (
            "set_matte",
            &[
                ("layer", "layer-id", true),
                ("source", "layer-id|none", true),
            ][..],
            &[("mode", "alpha|alpha-inverted|luma|luma-inverted", false)][..],
            "card shutter --mode alpha",
            "Use a separate picture as a track matte. Neither may contain the other. While used as a matte, the source renders only into the matte. Use none to remove the link.",
        ),
        "remove-motion-key" => (
            "remove_key",
            &[
                ("channel", "mask|depth|camera|light", true),
                ("frame", "frame", true),
            ][..],
            &[("layer", "layer-id", false)][..],
            "mask 6 --layer card",
            "Remove an exact key. Mask and depth require a layer ID. Removing the final depth key returns the layer to screen space.",
        ),
        "clear-layer-motion" => (
            "clear_layer",
            LAYER,
            &[][..],
            "card",
            "Clear keyed mask, shape mask stack, matte and depth controls from one picture. Ordinary transform keys remain editable.",
        ),
        "clear-motion" => (
            "clear",
            &[][..],
            &[][..],
            "",
            "Remove the made-for-Video mask, matte, camera and light controls in one undoable edit.",
        ),
        _ => unreachable!("motion verb"),
    };
    Command {
        edit,
        positions,
        options,
        example,
        behavior,
    }
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let command = command(verb);
    let mut syntax = format!("liris video {verb} PROJECT");
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option("if-revision", "nonnegative-integer", false)];
    for &(name, kind, required) in command.positions {
        syntax.push(' ');
        syntax.push_str(&name.to_ascii_uppercase());
        arguments.push(argument(name, kind, required));
    }
    for &(name, kind, required) in command.options {
        let part = format!("--{name} {}", name.to_ascii_uppercase());
        syntax.push(' ');
        syntax.push_str(&if required { part } else { format!("[{part}]") });
        options.push(option(name, kind, required));
    }
    syntax.push_str(" [--if-revision N]");
    let mut description = json!({
        "verb":verb,"syntax":syntax,"arguments":arguments,"options":options,
        "examples":[format!("liris video {verb} shot.json {}",command.example).trim_end()],
        "behavior":command.behavior,
        "limits":{"layers":MOTION_MAX_LAYERS,"keys_per_channel":MOTION_MAX_KEYS,"artboard_pixels":MOTION_MAX_PIXELS},
        "time":"Frames start at zero. Each effect holds its first and last keys. Interpolation is linear by default and Hold acts on the outgoing segment.",
        "scope":"Use one artboard. LAYER is the ID of any picture at any depth: a layer, a group, a symbol or a composition. The effect works on the whole picture. The clip mask of a group and multicam layers have no effects of their own. Mask geometry is rectangular. Camera projection uses front-facing 2.5D planes. Lighting is ambient SDR. Picture transforms use the existing set-key workflow.",
        "exchange":"PNG, rendered video, animated raster formats, and frames-mode Lottie include motion effects. Editable OTIO, FCPXML and vector Lottie report the unsupported effects.",
    });
    if command.edit != "read" {
        // The batch form of the example above, made by the same code that runs it.
        let example: Vec<_> = command
            .example
            .split_whitespace()
            .map(|word| word.trim_matches('\'').to_owned())
            .collect();
        let (values, _) = parse(verb, &command, &example).expect("motion example parses");
        let edit = change(command.edit, values).expect("motion example is an edit");
        description["batch"] = json!({"op":"edit_motion","edit":edit});
    }
    Some(description)
}

fn parse(verb: &str, command: &Command, args: &[String]) -> Result<(Value, Option<u64>)> {
    let count = command.positions.len();
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Invalid arguments. Run liris video describe {verb}"
        ));
    }
    let mut values = json!({});
    let mut revision = None;
    for (&(name, kind, _), value) in command.positions.iter().zip(args) {
        values[name] = field(kind, value)?;
    }
    for pair in args[count..].chunks_exact(2) {
        let name = pair[0]
            .strip_prefix("--")
            .ok_or("Expected named motion option")?;
        if name == "if-revision" {
            let expected = pair[1].parse::<u64>().map_err(|_| "Invalid revision")?;
            if revision.replace(expected).is_some() {
                return Err("Repeated --if-revision".into());
            }
            continue;
        }
        let &(_, kind, _) = command
            .options
            .iter()
            .find(|&&(flag, _, _)| name == flag)
            .ok_or_else(|| format!("Unknown {verb} option --{name}"))?;
        if values.get(name).is_some() {
            return Err(format!("Repeated --{name}"));
        }
        values[name] = field(kind, &pair[1])?;
    }
    for &(name, _, required) in command.options {
        if required && values.get(name).is_none() {
            return Err(format!("Missing --{name}"));
        }
    }
    Ok((values, revision))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let command = command(verb);
    let (values, revision) = parse(verb, &command, args)?;
    let frame = values["frame"].as_u64().map(|frame| frame as u32);
    let saved = if command.edit == "read" {
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|expected| expected != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        snapshot
    } else {
        let edit = change(command.edit, values)?;
        let batch = EditBatch::try_from(vec![json!({"op":"edit_motion","edit":edit})])
            .map_err(|error| error.to_string())?;
        project
            .update(revision, ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
    };
    Ok(Some(json!({
        "action":verb,"revision":saved.revision,"motion":saved.document.inspect_motion(frame)?,
    })))
}

fn change(edit: &str, mut fields: Value) -> Result<Value> {
    let key = |value| {
        json!({
            "frame":fields["frame"], "interpolation":fields["interpolation"].as_str().unwrap_or("linear"),"value":value,
        })
    };
    Ok(match edit {
        "set_mask_key" => json!({"kind":edit,"layer":fields["layer"],"key":key(json!({
            "x":fields["x"],"y":fields["y"],"width":fields["width"],"height":fields["height"],
            "opacity":fields["opacity"].as_f64().unwrap_or(1.0),
        }))}),
        "set_depth_key" => {
            json!({"kind":edit,"layer":fields["layer"],"key":key(fields["z"].clone())})
        }
        "set_camera_key" => json!({"kind":edit,"key":key(json!({
            "x":fields["x"],"y":fields["y"],"zoom":fields["zoom"],"distance":fields["distance"],
        }))}),
        "set_light_key" => json!({"kind":edit,"key":key(json!({
            "intensity":fields["intensity"],"color":fields.get("color").cloned().unwrap_or(json!([1.0,1.0,1.0])),
        }))}),
        "set_matte" => {
            let source = fields["source"].as_str().expect("source ID");
            if source == "none" && fields.get("mode").is_some() {
                return Err("Choose a matte source when setting a mode".into());
            }
            let matte = (source != "none").then(
                || json!({ "source":source,"mode":fields["mode"].as_str().unwrap_or("alpha") }),
            );
            json!({"kind":edit,"layer":fields["layer"],"matte":matte})
        }
        _ => {
            fields["kind"] = json!(edit);
            fields
        }
    })
}

fn field(kind: &str, value: &str) -> Result<Value> {
    Ok(match kind {
        "frame" => json!(
            value
                .parse::<u32>()
                .map_err(|_| "Expected an integer frame")?
        ),
        "number" => json!(finite_number(value, "motion value")?),
        "percent" => json!(finite_number(value, "light intensity")? / 100.0),
        "alpha|alpha-inverted|luma|luma-inverted" => json!(value.replace('-', "_")),
        "hex-rgb" => {
            let hex = value
                .strip_prefix('#')
                .filter(|value| value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("Expected #RRGGBB light color")?;
            let rgb = [0, 2, 4].map(|start| {
                f64::from(
                    u8::from_str_radix(&hex[start..start + 2], 16).expect("validated hex channel"),
                ) / 255.0
            });
            json!(rgb)
        }
        _ => json!(value),
    })
}
