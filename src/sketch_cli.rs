use std::path::Path;

use liris::{Document, EditBatch, ProjectEdit, ProjectError, ProjectFile, SketchUnit};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, write_binary_stdout};

const UNIT: &str = "mm|cm|in";
const GEOMETRY: &str = "geometry-json";
const OPTIONS_UNIT: &[(&str, &str, bool)] = &[("unit", UNIT, true)];
const OPTIONAL_UNIT: &[(&str, &str, bool)] = &[("unit", UNIT, false)];

struct Command {
    positions: &'static [&'static str],
    options: &'static [(&'static str, &'static str, bool)],
    action: Option<&'static str>,
    behavior: &'static str,
    example: &'static str,
}

fn command(verb: &str) -> Option<Command> {
    let (positions, options, action, behavior, example): (_, _, _, _, _) = match verb {
        "new-sketch" => (
            &[][..],
            OPTIONAL_UNIT,
            None,
            "Create a shared project with an empty sketch.",
            "--unit mm",
        ),
        "init-sketch" => (
            &[][..],
            OPTIONAL_UNIT,
            Some("init"),
            "Add a sketch to an existing project as an undoable edit.",
            "--unit mm",
        ),
        "read-sketch" => (
            &[][..],
            &[][..],
            None,
            "Inspect editable geometry, solved coordinates in millimetres and persistent snap references.",
            "",
        ),
        "set-sketch-unit" => (
            &[][..],
            OPTIONS_UNIT,
            Some("set_unit"),
            "Change the input and display unit while keeping the physical drawing size.",
            "--unit in",
        ),
        "add-sketch-layer" => (
            &["id"][..],
            &[("name", "string", true), ("color", "hex-rgb", false)][..],
            Some("add_layer"),
            "Create a visible, unlocked drafting layer.",
            "holes --name 'Mounting holes' --color '#087d78'",
        ),
        "set-sketch-layer" => (
            &["id"][..],
            &[
                ("name", "string", false),
                ("color", "hex-rgb", false),
                ("visible", "boolean", false),
                ("locked", "boolean", false),
                ("index", "integer", false),
            ][..],
            Some("set_layer"),
            "Edit drafting layer appearance, lock or order. Index 0 paints first.",
            "holes --visible false",
        ),
        "add-dimension" => (
            &["id"][..],
            &[
                ("name", "string", false),
                ("value", "positive-number", true),
            ][..],
            Some("add_dimension"),
            "Create a driving length in the current sketch unit.",
            "width --name 'Bracket width' --value 80",
        ),
        "set-dimension" => (
            &["id"][..],
            &[
                ("name", "string", false),
                ("value", "positive-number", false),
            ][..],
            Some("set_dimension"),
            "Change a driving length and recompute all geometry that uses it.",
            "width --value 96",
        ),
        "add-sketch-entity" => (
            &["id"][..],
            &[("layer", "layer-id", true), ("geometry", GEOMETRY, true)][..],
            Some("add_entity"),
            "Add a line, rectangle or circle, optionally driven by dimensions or associated with object snaps.",
            r#"body --layer drawing --geometry '{"kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45}'"#,
        ),
        "set-sketch-entity" => (
            &["id"][..],
            &[("layer", "layer-id", false), ("geometry", GEOMETRY, false)][..],
            Some("set_entity"),
            "Replace editable geometry or move an entity to another sketch layer.",
            r#"hole --geometry '{"kind":"circle","center":{"entity":"body","feature":"top-right","offset":[-8,-8]},"radius":3}'"#,
        ),
        "remove-sketch-item" => (
            &["kind", "id"][..],
            &[][..],
            Some("remove"),
            "Remove an entity, an unused dimension or an empty layer. A batch may remove dependencies together.",
            "entity hole",
        ),
        "snap-sketch" => (
            &[][..],
            &[
                ("x", "number", true),
                ("y", "number", true),
                ("tolerance", "number", true),
            ][..],
            None,
            "Find the nearest snap on visible sketch layers. Coordinates, tolerance and distance use the current display unit.",
            "--x 79.8 --y 45.2 --tolerance 1",
        ),
        "export-sketch" => (
            &["output"][..],
            &[][..],
            None,
            "Write an editable SVG at physical millimetre scale. Hidden layers are retained as hidden groups.",
            "bracket.svg",
        ),
        _ => return None,
    };
    Some(Command {
        positions,
        options,
        action,
        behavior,
        example,
    })
}

pub(super) fn help() -> Value {
    json!({
        "workflow":["new-sketch","add-sketch-layer","add-dimension","add-sketch-entity","snap-sketch","set-dimension","read-sketch","export-sketch"],
        "units":["mm","cm","in"],
        "geometry_coordinates":"Positive x runs right and positive y runs up. Enter numeric literals in the current sketch unit. Stored dimensions, resolved geometry and the SVG viewBox use millimetres.",
        "constraints":"Dimensions and object snaps direct changes from a named value or source entity to its dependents. This solver supports explicit dependencies. Freeform, simultaneous and nonlinear constraints are outside its scope.",
        "measure":{"literal":8,"driven":{"dimension":"inset","scale":-1}},
        "position":{"coordinates":[8,8],"snap":{"entity":"body","feature":"top-right","offset":[-8,-8]}},
        "geometry_examples":[
            {"kind":"line","from":[0,0],"to":[12,3]},
            {"kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45},
            {"kind":"circle","center":{"entity":"body","feature":"top-right","offset":[-8,-8]},"radius":3}
        ],
        "features":{"line":["start","end","midpoint"],"rectangle":["bottom-left","bottom-right","top-left","top-right","center","north","south","east","west"],"circle":["center","north","south","east","west"]},
        "limits":{"layers":64,"driving_dimensions":256,"entities":512,"maximum_absolute_coordinate_mm":100000000,"minimum_length_mm":0.000001},
        "batch_example":{"op":"edit_sketch","edit":{"action":"set_dimension","id":"width","value":96}}
    })
}

fn syntax(command: &Command, revisioned: bool) -> String {
    let mut parts: Vec<_> = command
        .positions
        .iter()
        .map(|name| match *name {
            "kind" => "entity|layer|dimension".into(),
            "output" => "OUTPUT.svg|-".into(),
            _ => name.to_ascii_uppercase(),
        })
        .collect();
    for &(name, kind, required) in command.options {
        let value = match kind {
            UNIT => UNIT,
            GEOMETRY => "JSON",
            "layer-id" => "ID",
            "integer" | "number" | "positive-number" => "N",
            "boolean" => "true|false",
            "hex-rgb" => "COLOR",
            _ => "TEXT",
        };
        let flag = format!("--{name} {value}");
        parts.push(if required { flag } else { format!("[{flag}]") });
    }
    if revisioned {
        parts.push("[--if-revision N]".into());
    }
    parts.join(" ")
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let command = command(verb)?;
    let mut arguments = vec![argument("file", "project-file", true)];
    arguments.extend(command.positions.iter().map(|&name| {
        argument(
            name,
            match name {
                "output" => "svg-file-or-stdout",
                "kind" => "entity|layer|dimension",
                _ => "sketch-id",
            },
            true,
        )
    }));
    let mut options = command
        .options
        .iter()
        .map(|&(name, kind, required)| {
            if kind == UNIT {
                json!({"name":"--unit","type":"enum","values":["mm","cm","in"],"required":required})
            } else {
                option(name, kind, required)
            }
        })
        .collect::<Vec<_>>();
    if verb != "new-sketch" {
        options.push(option("if-revision", "nonnegative-integer", false));
    }
    Some(json!({
        "verb":verb,"syntax":syntax(&command, verb != "new-sketch"),
        "arguments":arguments,"options":options,"behavior":command.behavior,
        "examples":[format!("liris sculpt {verb} bracket.json {}", command.example).trim_end()],
        "sketch":help()
    }))
}

pub(super) fn handles(verb: &str) -> bool {
    command(verb).is_some()
}

pub(super) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let command = command(verb).ok_or("unknown sketch command")?;
    if args.len() < command.positions.len() {
        return Err(format!(
            "Missing positional arguments. Run liris sculpt describe {verb}"
        ));
    }
    let (positions, flags) = args.split_at(command.positions.len());
    if !flags.len().is_multiple_of(2) {
        return Err("Expected one value for each sketch option".into());
    }
    let mut values = json!({});
    for (name, value) in command.positions.iter().zip(positions) {
        values[name] = json!(value);
    }
    let mut revision = None;
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let input = pair[1].as_str();
        if verb != "new-sketch" && flag == "--if-revision" {
            if revision
                .replace(input.parse::<u64>().map_err(|_| "Invalid revision")?)
                .is_some()
            {
                return Err("Repeated --if-revision".into());
            }
            continue;
        }
        let name = flag
            .strip_prefix("--")
            .ok_or("Expected a named sketch option")?;
        let &(_, kind, _) = command
            .options
            .iter()
            .find(|&&(option, _, _)| option == name)
            .ok_or_else(|| format!("Unknown option {flag}"))?;
        if values.get(name).is_some() {
            return Err(format!("Repeated {flag}"));
        }
        values[name] = match kind {
            "boolean" => json!(
                input
                    .parse::<bool>()
                    .map_err(|_| format!("{flag} expects true or false"))?
            ),
            "integer" => json!(
                input
                    .parse::<usize>()
                    .map_err(|_| format!("{flag} expects a nonnegative integer"))?
            ),
            "number" | "positive-number" => json!(finite_number(input, flag)?),
            GEOMETRY => serde_json::from_str(input)
                .map_err(|error| format!("Invalid geometry JSON: {error}"))?,
            _ => json!(input),
        };
    }
    for &(option, _, required) in command.options {
        if required && values.get(option).is_none() {
            return Err(format!("Missing --{option}"));
        }
    }
    if verb == "new-sketch" {
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
        let unit = values
            .get("unit")
            .map_or(Ok(SketchUnit::default()), |unit| {
                serde_json::from_value(unit.clone()).map_err(|_| "Expected --unit mm, cm, or in")
            })?;
        let saved = project
            .create(Document::new_sketch(unit)?)
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    if let Some(action) = command.action {
        values["action"] = json!(action);
        let batch = EditBatch::try_from(vec![json!({"op":"edit_sketch","edit":values})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(revision, ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    match verb {
        "read-sketch" => {
            let mut state = snapshot.document.sketch_state()?;
            state["revision"] = json!(snapshot.revision);
            Ok(Some(state))
        }
        "snap-sketch" => {
            let number = |key| values[key].as_f64().expect("validated numeric option");
            let mut snap =
                snapshot
                    .document
                    .sketch_snap(number("x"), number("y"), number("tolerance"))?;
            snap["revision"] = json!(snapshot.revision);
            Ok(Some(snap))
        }
        "export-sketch" => {
            let target = &positions[0];
            if target == "-" {
                return write_binary_stdout(snapshot.document.export_sketch_svg()?.as_bytes());
            }
            let bytes = snapshot
                .write_sketch_svg(Path::new(target))
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":target,"format":"svg","bytes":bytes}),
            ))
        }
        _ => unreachable!("dispatches only registered sketch reads"),
    }
}
