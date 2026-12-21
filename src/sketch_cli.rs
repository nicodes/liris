use std::path::Path;

use liris::{
    Document, EditBatch, ProjectEdit, ProjectError, ProjectFile, SketchBoundaryRequest,
    SketchCornerRequest, SketchOffsetRequest, SketchUnit, SketchWindowMoveRequest,
    SketchWindowRequest,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, write_binary_stdout};

const UNIT: &str = "mm|cm|in";
const GEOMETRY: &str = "geometry-json";
const PARALLEL_ANCHOR: &str = "start|end";
const PARALLEL_DIRECTION: &str = "same|opposite";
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
        "preview-sketch-corner" | "apply-sketch-corner" => (
            &[][..],
            &[("spec", GEOMETRY, true)][..],
            None,
            if verb == "preview-sketch-corner" {
                "Preview a fillet or chamfer between two literal lines with a shared endpoint. Reports exact geometry in millimetres."
            } else {
                "Trim two literal lines and insert an editable arc or chamfer line in one guarded edit."
            },
            r#"--spec '{"first":"lower","second":"side","id":"corner","treatment":{"kind":"fillet","radius":8}}' --if-revision 3"#,
        ),
        "preview-sketch-offset" | "apply-sketch-offset" => (
            &[][..],
            &[("spec", GEOMETRY, true)][..],
            None,
            if verb == "preview-sketch-offset" {
                "Preview an independent offset line, circle, arc or rectangle without writing. Reports geometry in millimetres."
            } else {
                "Create an editable offset copy in one revision-guarded edit."
            },
            r#"--spec '{"source":"edge","id":"offset-edge","distance":4,"side":[10,12]}' --if-revision 3"#,
        ),
        "preview-sketch-boundary" | "apply-sketch-boundary" => (
            &[][..],
            &[("spec", GEOMETRY, true)][..],
            None,
            if verb == "preview-sketch-boundary" {
                "Review a picked Trim or Extend against finite literal lines, without writing. Reports source, affected segment and retained pieces in millimetres."
            } else {
                "Recompute and apply a picked Trim or Extend within one guarded Undo step."
            },
            r#"--spec '{"kind":"trim","source":"strip","boundaries":["left","right"],"pick":[10,0],"new_id":"tail"}' --if-revision 3"#,
        ),
        "read-sketch-window" => (
            &[][..],
            &[("spec", GEOMETRY, true)][..],
            None,
            "Read visible sketch entities inside or crossing a rectangular window. Includes stable IDs and lock state.",
            r#"--spec '{"mode":"crossing","corners":[[0,-1],[20,2]]}' --if-revision 4"#,
        ),
        "preview-sketch-window-move" | "apply-sketch-window-move" => (
            &[][..],
            &[("spec", GEOMETRY, true)][..],
            None,
            if verb == "preview-sketch-window-move" {
                "Review the exact before and after geometry of a proposed window move, without writing."
            } else {
                "Translate the entire window selection in one revision-guarded edit and one Undo step."
            },
            r#"--spec '{"selection":{"mode":"enclosed","corners":[[0,-1],[20,2]]},"delta":[0,10]}' --if-revision 4"#,
        ),
        "set-measurement" => (
            &["id"][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_measurement"),
            "Create or replace an associative measured annotation.",
            r#"span --spec '{"layer":"drawing","kind":"horizontal","from":{"entity":"body","feature":"top-left"},"to":{"entity":"body","feature":"top-right"},"offset":10}'"#,
        ),
        "set-radial-measurement" => (
            &["id"][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_radial_measurement"),
            "Create or replace a revision-guarded radius or diameter measurement linked to a sketch circle.",
            r#"bore-size --spec '{"layer":"drawing","circle":"bore","kind":"diameter","angle":40,"leader":6,"precision":2}' --if-revision 3"#,
        ),
        "set-block" => (
            &["id"][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_block"),
            "Create or replace a named block referencing editable source primitives.",
            r#"bore --spec '{"name":"Mounting bore","base":[0,0],"members":["template-hole"]}'"#,
        ),
        "set-block-instance" => (
            &["id"][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_block_instance"),
            "Place a live block instance with a uniform scale and counterclockwise angle in degrees.",
            r#"right --spec '{"block":"bore","layer":"drawing","at":[72,8],"rotation":0,"scale":1}'"#,
        ),
        "set-sketch-array" => (
            &["id"][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_array"),
            "Create or replace a rectangular or polar array referencing editable block geometry.",
            r#"holes --spec '{"block":"bore","layer":"drawing","at":[20,10],"pattern":{"kind":"rectangular","rows":2,"columns":3,"row_spacing":15,"column_spacing":12}}' --if-revision 4"#,
        ),
        "set-hatch" => (
            &["id"][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_hatch"),
            "Create or replace a section hatch clipped to a rectangle or circle with optional circular cutouts.",
            r#"section --spec '{"layer":"drawing","boundary":"body","cutouts":[{"instance":"right","member":"template-hole"}],"spacing":3,"angle":45}'"#,
        ),
        "set-sketch-plot" => (
            &[][..],
            &[("spec", GEOMETRY, true)][..],
            Some("set_plot"),
            "Save the paper, margin, title and exact drawing scale denominator.",
            r#"--spec '{"paper":"a4","landscape":true,"scale":2,"margin_mm":10,"title":"Mounting bracket"}'"#,
        ),
        "remove-sketch-detail" => (
            &["kind", "id"][..],
            &[][..],
            Some("remove_detail"),
            "Remove a measurement, block definition, instance, array or hatch.",
            "measurement span",
        ),
        "read-sketch-plot" => (
            &[][..],
            &[][..],
            None,
            "Inspect saved sheet size and exact model placement, or report a fit error.",
            "",
        ),
        "plot-sketch" => (
            &["output"][..],
            &[("format", "svg|pdf|png", false)][..],
            None,
            "Write a single physical-size SVG, vector PDF or 300 DPI PNG from the saved sheet.",
            "bracket.pdf --if-revision 7",
        ),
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
        "read-sketch-layer-states" => (
            &[][..],
            &[][..],
            None,
            "Read the draft's named layer states, saved appearances and removed layer identities.",
            "--if-revision 4",
        ),
        "save-sketch-layer-state" => (
            &["id"][..],
            &[("name", "string", true), ("replace", "boolean", false)][..],
            Some("save_layer_state"),
            "Capture every current sketch layer's visibility, RGB color and geometry lock under a stable state ID.",
            "issue --name 'Issue drawing' --if-revision 4",
        ),
        "rename-sketch-layer-state" => (
            &["id"][..],
            &[("name", "string", true)][..],
            Some("rename_layer_state"),
            "Rename a saved layer state while preserving its stable ID and saved values.",
            "issue --name 'Issue two' --if-revision 5",
        ),
        "delete-sketch-layer-state" => (
            &["id"][..],
            &[][..],
            Some("delete_layer_state"),
            "Delete a saved layer state without changing the current layers.",
            "issue --if-revision 6",
        ),
        "preview-restore-sketch-layer-state" => (
            &["id"][..],
            &[][..],
            None,
            "Review exact changed, missing and new layers without modifying the sketch.",
            "issue --if-revision 5",
        ),
        "restore-sketch-layer-state" => (
            &["id"][..],
            &[][..],
            Some("restore_layer_state"),
            "Restore saved appearance and lock on matching original layer IDs. New or recreated layers stay as they are.",
            "issue --if-revision 5",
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
            "Add a line, rectangle, circle or arc, optionally driven by dimensions or associated with object snaps.",
            r#"body --layer drawing --geometry '{"kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45}'"#,
        ),
        "set-sketch-entity" => (
            &["id"][..],
            &[("layer", "layer-id", false), ("geometry", GEOMETRY, false)][..],
            Some("set_entity"),
            "Replace editable geometry or move an entity to another sketch layer.",
            r#"hole --geometry '{"kind":"circle","center":{"entity":"body","feature":"top-right","offset":[-8,-8]},"radius":3}'"#,
        ),
        "set-sketch-parallel" => (
            &["follower"][..],
            &[
                ("driver", "line-id", true),
                ("anchor", PARALLEL_ANCHOR, true),
                ("direction", PARALLEL_DIRECTION, false),
            ][..],
            Some("set_parallel"),
            "Keep the follower parallel to the driver. The selected anchor and authored follower length are preserved. Omit direction to choose the closer orientation from current geometry.",
            "edge --driver guide --anchor start --if-revision 2",
        ),
        "clear-sketch-parallel" => (
            &["follower"][..],
            &[][..],
            Some("clear_parallel"),
            "Remove the relation while keeping the current solved coordinates and the anchor's existing dependencies.",
            "edge --if-revision 3",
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
    let mut help = json!({
        "boundary_edits":{"kinds":["trim","extend"],"boundaries":16,
            "scope":"Explicit visible, unlocked finite literal lines. The pick in the current unit chooses the portion to remove for Trim, or the end for Extend. Trim keeps the first surviving piece under the original ID. A split accepts a new_id or allocates one. Extend uses the nearest forward edge.",
            "tolerance":"Optional perpendicular pick tolerance in the current unit. Default 0.001 mm, maximum 10 mm. Intersections and midpoints have separate ambiguity guards.",
            "safety":"Refuses dependent source geometry and measures, parallel followers, collinear or unstable cuts and endpoint ambiguity. Change the selection or remove dependencies before retrying.",
            "studio":{"preview":"POST [PROJECT_PREFIX]/preview-sketch-boundary","apply":"POST [PROJECT_PREFIX]/apply-sketch-boundary"}},
        "workflow":["new-sketch","add-sketch-layer","add-dimension","add-sketch-entity","snap-sketch","set-dimension","read-sketch","set-sketch-parallel","clear-sketch-parallel","preview-sketch-corner","apply-sketch-corner","preview-sketch-offset","apply-sketch-offset","preview-sketch-boundary","apply-sketch-boundary","read-sketch-window","preview-sketch-window-move","apply-sketch-window-move","export-sketch","set-measurement","set-radial-measurement","set-sketch-plot","read-sketch-plot","plot-sketch"],
        "units":["mm","cm","in"],
        "geometry_coordinates":"Positive x runs right and positive y runs up. Enter numeric literals in the current sketch unit. Stored dimensions, resolved geometry and the SVG viewBox use millimetres.",
        "constraints":"Dimensions and object snaps direct changes from a named value or source entity to its dependents. This solver supports explicit dependencies. Freeform, simultaneous and nonlinear constraints are outside its scope.",
        "parallel":{"state":"parallel_constraints","anchor":["start","end"],"direction":["same","opposite"],"scope":"One driver per follower. Directed chains are supported. The free endpoint requires literal coordinates. The anchor may use a dimension or snap. Both lines must have distinct endpoints. DXF and DWG carry the solved geometry.","batch_example":{"op":"edit_sketch","edit":{"action":"set_parallel","follower":"edge","driver":"guide","anchor":"start"}}},
        "measure":{"literal":8,"driven":{"dimension":"inset","scale":-1}},
        "position":{"coordinates":[8,8],"snap":{"entity":"body","feature":"top-right","offset":[-8,-8]}},
        "geometry_examples":[
            {"kind":"line","from":[0,0],"to":[12,3]},
            {"kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45},
            {"kind":"circle","center":{"entity":"body","feature":"top-right","offset":[-8,-8]},"radius":3},
            {"kind":"arc","center":[8,8],"radius":8,"start_angle":180,"sweep_angle":90}
        ],
        "window_selection":{"modes":["enclosed","crossing"],"scope":"Closed rectangular window in the current sketch unit. Reversed corners are normalized. Enclosed includes whole outlines. Crossing includes any outline inside or touching the window, including actual arc sweeps. Construction layers that are hidden are excluded; visible locked hits are listed.",
            "move":"Translate all selected geometry atomically. Preserves driven sizes and snaps within the selected group. Refuses locked hits, selected parallel constraints, positions anchored to outside geometry, and dependent objects or details outside the move.",
            "studio":{"read":"POST [PROJECT_PREFIX]/read-sketch-window","preview":"POST [PROJECT_PREFIX]/preview-sketch-window-move","apply":"POST [PROJECT_PREFIX]/apply-sketch-window-move"}},
        "radial_measurements":{"kinds":["radius","diameter"],"limit":128,
            "target":"Saved circle entity ID. The label follows the circle center and radius. Remove or retarget the label before deleting or replacing the circle with a different shape.",
            "placement":"Angle in degrees counterclockwise from positive X. Leader is the positive distance beyond the rim in the current sketch unit. Precision is 0–6. Read exact physical values as radial_values_mm.",
            "remove":"remove-sketch-detail PROJECT radial ID --if-revision N",
            "exchange":"SVG and plotted SVG/PDF/PNG include visible labels. DXF and DWG omit radial labels and require explicit loss approval."},
        "features":{"line":["start","end","midpoint"],"rectangle":["bottom-left","bottom-right","top-left","top-right","center","north","south","east","west"],"circle":["center","north","south","east","west"],"arc":["center","start","midpoint","end"]},
        "offset":{"inputs":"Choose a source line, circle, arc or axis-aligned rectangle, new ID, positive distance and side point in the current sketch unit. Both the source and target layers must be visible and unlocked. Omit layer to copy to the source layer.","direction":"A line moves toward the chosen point, using its infinite extension to determine the side. Outside points grow circles, arcs and rectangles. Inside points shrink them. Arcs use their supporting circle even outside the sweep.","result":"An independent literal copy of solved geometry. The original geometry and its associations are preserved. Boundary picks and collapsed geometry are refused."},
        "corners":{"inputs":"Two literal lines sharing one endpoint on visible unlocked layers. Radius and distances use the current sketch unit.","chamfer":{"kind":"chamfer","first_distance":6,"second_distance":4},"arc":"Counterclockwise angles in degrees."},
        "limits":{"layers":64,"driving_dimensions":256,"entities":512,"maximum_absolute_coordinate_mm":100000000,"minimum_length_mm":0.000001},
        "details":{
            "measurement":["horizontal","vertical","aligned"],
            "blocks":"Definitions reference existing lines, rectangles, circles or arcs. Use a hidden layer for source templates to keep drawings clean. Instances follow source geometry and apply translation, uniform scaling and rotation.",
            "arrays":"Rectangular arrays use positive row and column counts, signed spacing and up to 64 items. Polar arrays use 1–64 items and a signed nonzero sweep of at most 360 degrees. A single item stays at the first placement. Partial sweeps include the endpoint. Full sweeps omit the duplicate endpoint. Arrays follow their block definition.",
            "hatches":"Parallel lines clip to a rectangle or circle, with optional circular cutouts. Outline references are entity IDs or {instance,member}. Spacing uses the current sketch unit.",
            "plot":"A4, A3 and Letter. SVG uses physical millimetres and PDF uses physical points. PNG stores 300 DPI print density. Scale is a saved denominator (2 for 1:2). If the drawing exceeds the sheet margins, fitting fails rather than changing scale.",
            "limits":{"measurements":128,"blocks":64,"instances":128,"arrays":16,"items_per_array":64,"block_members":64,"expanded_block_primitives":1024,"hatches":32,"cutouts_per_hatch":64,"minimum_scale":1,"maximum_scale":1000},
            "edit_example":{"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_plot","spec":{"paper":"a4","landscape":true,"scale":2}}}}
        },
        "batch_example":{"op":"edit_sketch","edit":{"action":"set_dimension","id":"width","value":96}}
    });
    help["layer_states"] = json!({
        "verbs":["read-sketch-layer-states","save-sketch-layer-state","rename-sketch-layer-state","delete-sketch-layer-state","preview-restore-sketch-layer-state","restore-sketch-layer-state"],
        "scope":"Native sketch metadata. Captures visibility, RGB and geometry lock by stable layer ID. Layer names, order and geometry stay as they are. Removed and later recreated layers are reported separately.",
        "batch_example":{"op":"edit_sketch","edit":{"action":"layer_state","edit":{"action":"restore","id":"issue"}}}
    });
    help
}

fn layer_state_verb(verb: &str) -> bool {
    verb.ends_with("-sketch-layer-state") || verb == "read-sketch-layer-states"
}

fn syntax(command: &Command, verb: &str) -> String {
    let mut parts: Vec<_> = command
        .positions
        .iter()
        .map(|name| match *name {
            "kind" if verb == "remove-sketch-detail" => {
                "measurement|radial|block|instance|array|hatch".into()
            }
            "output" if verb == "plot-sketch" => "OUTPUT.pdf|OUTPUT.svg|OUTPUT.png|-".into(),
            "kind" => "entity|layer|dimension".into(),
            "output" => "OUTPUT.svg|-".into(),
            _ => name.to_ascii_uppercase(),
        })
        .collect();
    for &(name, kind, required) in command.options {
        let value = match kind {
            UNIT => UNIT,
            GEOMETRY => "JSON",
            "layer-id" | "line-id" => "ID",
            PARALLEL_ANCHOR => PARALLEL_ANCHOR,
            PARALLEL_DIRECTION => PARALLEL_DIRECTION,
            "integer" | "number" | "positive-number" => "N",
            "boolean" => "true|false",
            "svg|pdf|png" => "svg|pdf|png",
            "hex-rgb" => "COLOR",
            _ => "TEXT",
        };
        let flag = format!("--{name} {value}");
        parts.push(if required { flag } else { format!("[{flag}]") });
    }
    if layer_state_verb(verb)
        || matches!(
            verb,
            "set-sketch-array"
                | "set-sketch-parallel"
                | "clear-sketch-parallel"
                | "preview-sketch-corner"
                | "apply-sketch-corner"
                | "preview-sketch-offset"
                | "apply-sketch-offset"
                | "preview-sketch-boundary"
                | "apply-sketch-boundary"
                | "set-radial-measurement"
                | "read-sketch-window"
                | "preview-sketch-window-move"
                | "apply-sketch-window-move"
        )
    {
        parts.push("--if-revision N".into());
    } else if verb != "new-sketch" {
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
                "output" if verb == "plot-sketch" => "svg-pdf-png-file-or-stdout",
                "output" => "svg-file-or-stdout",
                "kind" if verb == "remove-sketch-detail" => {
                    "measurement|radial|block|instance|array|hatch"
                }
                "kind" => "entity|layer|dimension",
                "follower" => "line-id",
                _ => "sketch-id",
            },
            true,
        )
    }));
    let mut options = command
        .options
        .iter()
        .map(|&(name, kind, required)| {
            if kind == "svg|pdf|png" {
                json!({"name":"--format","type":"enum","values":["svg","pdf","png"],"required":required})
            } else if kind == UNIT {
                json!({"name":"--unit","type":"enum","values":["mm","cm","in"],"required":required})
            } else if matches!(kind, PARALLEL_ANCHOR | PARALLEL_DIRECTION) {
                json!({"name":format!("--{name}"),"type":"enum","values":kind.split('|').collect::<Vec<_>>(),"required":required})
            } else {
                option(name, kind, required)
            }
        })
        .collect::<Vec<_>>();
    if verb != "new-sketch" {
        options.push(option(
            "if-revision",
            "nonnegative-integer",
            layer_state_verb(verb)
                || matches!(
                    verb,
                    "set-sketch-array"
                        | "set-sketch-parallel"
                        | "clear-sketch-parallel"
                        | "preview-sketch-corner"
                        | "apply-sketch-corner"
                        | "preview-sketch-offset"
                        | "apply-sketch-offset"
                        | "preview-sketch-boundary"
                        | "apply-sketch-boundary"
                        | "set-radial-measurement"
                        | "read-sketch-window"
                        | "preview-sketch-window-move"
                        | "apply-sketch-window-move"
                ),
        ));
    }
    Some(json!({
        "verb":verb,"syntax":syntax(&command, verb),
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
    if layer_state_verb(verb) && revision.is_none() {
        return Err("Sketch layer states require --if-revision".into());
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
    if matches!(verb, "preview-sketch-corner" | "apply-sketch-corner") {
        let revision = revision.ok_or("Sketch corner treatments require --if-revision")?;
        let request: SketchCornerRequest = serde_json::from_value(values["spec"].clone())
            .map_err(|error| format!("Invalid sketch corner specification: {error}"))?;
        if verb == "preview-sketch-corner" {
            return project
                .preview_sketch_corner(revision, &request)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        let saved = project
            .update(Some(revision), ProjectEdit::SketchCorner(request))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    if matches!(verb, "preview-sketch-offset" | "apply-sketch-offset") {
        let revision = revision.ok_or("Sketch offsets require --if-revision")?;
        let request: SketchOffsetRequest = serde_json::from_value(values["spec"].clone())
            .map_err(|error| format!("Invalid sketch offset specification: {error}"))?;
        if verb == "preview-sketch-offset" {
            return project
                .preview_sketch_offset(revision, &request)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        let saved = project
            .update(Some(revision), ProjectEdit::SketchOffset(request))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    if matches!(verb, "preview-sketch-boundary" | "apply-sketch-boundary") {
        let revision = revision.ok_or("Sketch boundary edits require --if-revision")?;
        let request: SketchBoundaryRequest = serde_json::from_value(values["spec"].clone())
            .map_err(|error| format!("Invalid sketch boundary specification: {error}"))?;
        if verb == "preview-sketch-boundary" {
            return project
                .preview_sketch_boundary(revision, &request)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        let saved = project
            .update(Some(revision), ProjectEdit::SketchBoundary(request))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    if matches!(
        verb,
        "read-sketch-window" | "preview-sketch-window-move" | "apply-sketch-window-move"
    ) {
        let revision = revision.ok_or("Sketch window selection and moves require --if-revision")?;
        if verb == "read-sketch-window" {
            let request: SketchWindowRequest = serde_json::from_value(values["spec"].clone())
                .map_err(|error| format!("Invalid sketch window specification: {error}"))?;
            return project
                .read_sketch_window(revision, &request)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        let request: SketchWindowMoveRequest = serde_json::from_value(values["spec"].clone())
            .map_err(|error| format!("Invalid sketch window move specification: {error}"))?;
        if verb == "preview-sketch-window-move" {
            return project
                .preview_sketch_window_move(revision, &request)
                .map(Some)
                .map_err(|error| error.to_string());
        }
        let saved = project
            .update(Some(revision), ProjectEdit::SketchWindowMove(request))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"action":verb,"revision":saved.revision})));
    }
    if let Some(action) = command.action {
        if matches!(action, "set_parallel" | "clear_parallel") && revision.is_none() {
            return Err("Sketch parallel edits require --if-revision".into());
        }
        if (action == "set_array" || action == "remove_detail" && values["kind"] == "array")
            && revision.is_none()
        {
            return Err("Sketch array edits require --if-revision".into());
        }
        if (action == "set_radial_measurement"
            || action == "remove_detail" && values["kind"] == "radial")
            && revision.is_none()
        {
            return Err("Radial measurement edits require --if-revision".into());
        }
        values["action"] = json!(action);
        let edit = if let Some(action) = action.strip_suffix("_layer_state") {
            values["action"] = json!(action);
            json!({"action":"layer_state","edit":values})
        } else if matches!(
            action,
            "set_measurement"
                | "set_radial_measurement"
                | "set_block"
                | "set_block_instance"
                | "set_array"
                | "set_hatch"
                | "set_plot"
                | "remove_detail"
        ) {
            json!({"action":"detail","edit":values})
        } else {
            values
        };
        let batch = EditBatch::try_from(vec![json!({"op":"edit_sketch","edit":edit})])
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
        "read-sketch-layer-states" | "preview-restore-sketch-layer-state" => {
            let mut report = if verb == "read-sketch-layer-states" {
                snapshot.document.read_sketch_layer_states()?
            } else {
                snapshot
                    .document
                    .preview_sketch_layer_state(&positions[0])?
            };
            report["revision"] = json!(snapshot.revision);
            Ok(Some(report))
        }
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
        "read-sketch-plot" => {
            let mut state = snapshot.document.sketch_plot_info()?;
            state["revision"] = json!(snapshot.revision);
            Ok(Some(state))
        }
        "plot-sketch" => {
            let target = &positions[0];
            let ext = Path::new(target)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase);
            let format = values
                .get("format")
                .and_then(Value::as_str)
                .or(ext.as_deref())
                .unwrap_or("svg");
            if !matches!(format, "svg" | "pdf" | "png")
                || ext.as_deref().is_some_and(|ext| ext != format)
            {
                return Err(
                    "plot-sketch requires SVG, PDF or PNG output with matching --format".into(),
                );
            }
            if format == "png" {
                if target == "-" {
                    return write_binary_stdout(&snapshot.document.export_sketch_plot_png()?);
                }
                let bytes = snapshot
                    .write_sketch_plot_png(Path::new(target))
                    .map_err(|error| error.to_string())?;
                return Ok(Some(
                    json!({"revision":snapshot.revision,"output":target,"format":format,"bytes":bytes,"dpi":300}),
                ));
            }
            let pdf = format == "pdf";
            if target == "-" {
                return if pdf {
                    write_binary_stdout(&snapshot.document.export_sketch_plot_pdf()?)
                } else {
                    write_binary_stdout(snapshot.document.export_sketch_plot_svg()?.as_bytes())
                };
            }
            let bytes = snapshot
                .write_sketch_plot(Path::new(target), pdf)
                .map_err(|error| error.to_string())?;
            Ok(Some(
                json!({"revision":snapshot.revision,"output":target,"format":format,"bytes":bytes}),
            ))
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
