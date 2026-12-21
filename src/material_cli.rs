use std::path::Path;

use liris::{
    Document, EditBatch, MaterialApply, MaterialOutput, MaterialPreview, ProjectEdit, ProjectError,
    ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(super) const VERBS: &[&str] = &[
    "new-material",
    "init-material",
    "read-material",
    "set-material",
    "edit-material-controls",
    "arrange-material",
    "preview-material-layout",
    "preview-material-duplicate",
    "duplicate-material-nodes",
    "layout-material-nodes",
    "add-material-node",
    "set-material-node",
    "set-material-node-bypass",
    "remove-material-node",
    "connect-material",
    "assign-material-output",
    "material-node-png",
    "export-material-map",
    "render-material",
    "apply-material",
];

struct Command {
    positions: &'static [&'static str],
    options: &'static [(&'static str, &'static str)],
    action: Option<&'static str>,
    summary: &'static str,
}

const GRAPH_OPTIONS: &[(&str, &str)] = &[("name", "text"), ("seed", "integer")];
const NEW_OPTIONS: &[(&str, &str)] = &[
    ("name", "text"),
    ("seed", "integer"),
    ("preset", "empty|slate|sbs"),
];
const NODE_OPTIONS: &[(&str, &str)] = &[
    ("label", "text"),
    ("x", "signed-integer"),
    ("y", "signed-integer"),
    ("spec", "json"),
];
const PNG_OPTIONS: &[(&str, &str)] = &[
    ("width", "integer"),
    ("height", "integer"),
    ("depth", "8|16"),
    ("control-preset", "material-control-preset-name"),
];

fn command(verb: &str) -> Option<Command> {
    let (positions, options, action, summary): (&[_], &[_], _, _) = match verb {
        "new-material" => (
            &[],
            NEW_OPTIONS,
            None,
            "Create a fresh project with an empty procedural graph, Slate preset or SBS preset.",
        ),
        "init-material" => (
            &[],
            NEW_OPTIONS,
            Some("new"),
            "Attach one undoable procedural graph to an existing project.",
        ),
        "read-material" => (
            &[],
            &[],
            None,
            "Read the saved graph, typed ports and assigned outputs.",
        ),
        "edit-material-controls" => (
            &["edit"],
            &[],
            Some("controls"),
            "Edit typed exposed controls, or save, apply or remove a named control preset in one guarded edit.",
        ),
        "preview-material-duplicate" | "duplicate-material-nodes" => (
            &["edit"],
            &[],
            (verb == "duplicate-material-nodes").then_some("duplicate"),
            "Review or duplicate graph nodes by stable ID. JSON keys: nodes, optional incoming (keep or omit), offset (integer pair), ids (source to new ID). Internal links are remapped. Original outputs, downstream wires and exposed controls stay intact. Copies start from effective values and remain independently editable.",
        ),
        "preview-material-layout" | "layout-material-nodes" => (
            &["mode"],
            &[("nodes", "comma-separated-node-ids")],
            (verb == "layout-material-nodes").then_some("layout"),
            "Align or distribute only the selected material node anchors. Preview returns before and after positions without changing the project.",
        ),
        "arrange-material" => (
            &[],
            &[],
            Some("arrange"),
            "Arrange graph nodes from sources to outputs without changing the rendered maps.",
        ),
        "set-material" => (
            &[],
            GRAPH_OPTIONS,
            Some("set_graph"),
            "Edit the graph name or its deterministic global seed.",
        ),
        "add-material-node" => (
            &["node"],
            NODE_OPTIONS,
            Some("add_node"),
            "Add a typed node from a JSON spec. Provide --x and --y or let the graph find a free position.",
        ),
        "set-material-node" => (
            &["node"],
            NODE_OPTIONS,
            Some("set_node"),
            "Edit a node's parameters, label or card position.",
        ),
        "set-material-node-bypass" => (
            &["node"],
            &[("bypassed", "boolean")],
            Some("set_node_bypass"),
            "Pass the input of a connected Levels or Invert processor through unchanged. Links and authored settings stay editable.",
        ),
        "remove-material-node" => (
            &["node"],
            &[],
            Some("remove_node"),
            "Remove a node and all of its incident links and output assignments.",
        ),
        "connect-material" => (
            &["node", "port", "source"],
            &[],
            Some("connect"),
            "Connect a source node to a typed input port. Use - to disconnect.",
        ),
        "assign-material-output" => (
            &["channel", "source"],
            &[],
            Some("assign"),
            "Assign a node to a typed material channel. Use - to clear its assignment.",
        ),
        "material-node-png" => (
            &["node", "output"],
            PNG_OPTIONS,
            None,
            "Bake a selected node as an 8- or 16-bit PNG. Use - for PNG bytes.",
        ),
        "export-material-map" => (
            &["channel", "output"],
            PNG_OPTIONS,
            None,
            "Bake one assigned map as an 8- or 16-bit PNG. Use - for PNG bytes.",
        ),
        "render-material" => (
            &["output"],
            &[
                ("width", "integer"),
                ("height", "integer"),
                ("size", "integer"),
                ("yaw", "number"),
                ("pitch", "number"),
                ("mesh", "sphere|plane"),
                ("control-preset", "material-control-preset-name"),
            ],
            None,
            "Render on a UV sphere or plane. Set PNG dimensions with --width and --height (64 to 1024). Use --size for the square input maps (32 to 512).",
        ),
        "apply-material" => (
            &["material", "tile"],
            &[("size", "integer"), ("replace", "boolean")],
            None,
            "Bake the graph into a UV slot in one revision-guarded edit. With --replace true, replace all texture layers, masks and the normal map in that slot.",
        ),
        _ => return None,
    };
    Some(Command {
        positions,
        options,
        action,
        summary,
    })
}

pub(super) fn help() -> Value {
    json!({
        "scope":"One editable procedural graph per project. Map evaluation follows only upstream nodes of the chosen output. Unconnected cards are allowed while drafting.",
        "outputs":{"base-color":"color","height":"scalar","normal":"normal","roughness":"scalar","metallic":"scalar"},
        "layout":{
            "modes":["left","right","top","bottom","hcenter","vcenter","hdistribute","vdistribute"],
            "coordinate_policy":"Align two or more selected anchors to an axis extremum or midpoint. Distribute three or more between the existing endpoints. Equal coordinates sort by stable ID, values round to the nearest integer (half away from zero), and the other coordinate is preserved.",
            "minimum_spacing":"Distribute needs one integer unit between successive anchors. The operation does not space cards by their drawn dimensions.",
            "invariant":"Layout changes only selected coordinates. Ports, links, output assignments and pixels stay unchanged.",
            "batch":{"op":"edit_material","edit":{"action":"layout","layout":{"mode":"left","nodes":["gradient","color"]}}}
        },
        "graph_edit":{"op":"edit_material","edit":{"action":"connect","node":"bump","port":"source","source":"grain"}},
        "exposed_controls":{
            "types":["float","integer","color"],
            "actions":["expose","set","reset","bind","unbind","remove","save_preset","apply_preset","remove_preset"],
            "expose":{"action":"expose","id":"finish","label":"Finish","node":"rough","parameter":"value","range":[0,1]},
            "set":{"action":"set","id":"finish","value":0.65},
            "bind":{"action":"bind","id":"finish","node":"metal","parameter":"value"},
            "unbind":{"action":"unbind","node":"metal","parameter":"value"},
            "fallback":"Unbinding and removing a control restore the authored node value. Bindings affect compatible numeric or color fields and preserve existing graph connections.",
            "batch":{"op":"edit_material","edit":{"action":"controls","edit":{"action":"set","id":"finish","value":0.65}}}
        },
        "control_presets":{
            "limit":32,
            "save":{"action":"save_preset","name":"Blue glaze"},
            "apply":{"action":"apply_preset","name":"Blue glaze"},
            "remove":{"action":"remove_preset","name":"Blue glaze"},
            "scope":"Save unique names for the current exposed control values. Applying a preset changes its saved controls in one revision-guarded edit. Controls exposed later keep their current values. Removing a control prunes it from presets.",
            "read":"Use --control-preset NAME with render-material, export-material-map or material-node-png to render from a preset without editing the project."
        },
        "node_specs":[
            {"kind":"value","value":0.5},
            {"kind":"color","color":"#336b73"},
            {"kind":"gradient","axis":"horizontal"},
            {"kind":"random","limit":1.0},
            {"kind":"noise","scale":8,"octaves":3,"persistence":0.5,"salt":0},
            {"kind":"checker","cells":6,"low":0.1,"high":0.9},
            {"kind":"levels","input_low":0.1,"input_high":0.9,"output_low":0.0,"output_high":1.0,"gamma":1.0},
            {"kind":"invert"},{"kind":"multiply"},
            {"kind":"mix","space":"scalar","amount":0.5},
            {"kind":"ramp","low":"#21343f","high":"#8bacb1","method":"linear"},
            {"kind":"normal","strength":0.1,"method":"central"}
        ],
        "ports":{
            "levels":["source"],"invert":["source"],"multiply":["a","b"],"mix":["a","b","mask (optional)"],"ramp":["source"],"normal":["source"]
        },
        "limits":{"nodes":64,"links":128,"dependency_depth":32,"maximum_map_side":1024,"minimum_preview_size":32,"maximum_preview_size":512},
        "random":"The graph seed controls independent random pixels between zero and the chosen limit. Random sequences can differ between applications.",
        "map_encoding":"Base color is sRGB RGB. Surface normals are RGB in tangent-space OpenGL orientation (+Y up). Height, roughness and metallic are linear grayscale. Map export supports 8 or 16 bits per channel. The SBS normal method encodes exactly neutral X/Y at the lower midpoint code. The Central method retains its existing nearest-value encoding.",
        "preview":"Use read-only PNG requests. An assigned height map can shade the built-in preview if no normal is assigned. The preview uses surface normals and does not displace the mesh.",
        "application":"Bake base color and linear roughness/metallic into editable texture layers. The normal output uses the Sculpt normal-map slot. For an occupied slot use --replace true to replace all texture layers, masks and the normal map on this tile in one undoable edit. Height is exported separately."
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let command = command(verb)?;
    let mut args = vec![argument("project", "project-file", true)];
    for &name in command.positions {
        let kind = match name {
            "output" => "png-file-or-stdout",
            "channel" => "material-output",
            "edit"
                if matches!(
                    verb,
                    "preview-material-duplicate" | "duplicate-material-nodes"
                ) =>
            {
                "material-duplicate-json-or-stdin"
            }
            "edit" => "material-control-edit-json-or-stdin",
            "tile" => "integer-udim",
            "source" => "node-id-or-disconnect",
            "mode" => "left|right|top|bottom|hcenter|vcenter|hdistribute|vdistribute",
            _ => "text",
        };
        args.push(argument(name, kind, true));
    }
    let mut options = command
        .options
        .iter()
        .map(|&(name, kind)| {
            option(
                name,
                kind,
                matches!(
                    (verb, name),
                    (_, "nodes")
                        | ("add-material-node", "spec")
                        | ("set-material-node-bypass", "bypassed")
                ),
            )
        })
        .collect::<Vec<_>>();
    if verb != "new-material" {
        options.push(option(
            "if-revision",
            "nonnegative-integer",
            matches!(
                verb,
                "apply-material"
                    | "edit-material-controls"
                    | "preview-material-layout"
                    | "preview-material-duplicate"
                    | "duplicate-material-nodes"
                    | "layout-material-nodes"
                    | "set-material-node-bypass"
            ),
        ));
    }
    let mut syntax = String::from("PROJECT");
    for name in command.positions {
        syntax.push(' ');
        syntax.push_str(&name.to_uppercase());
    }
    for flag in &options {
        let name = flag["name"].as_str().expect("named material option");
        let kind = flag["type"].as_str().expect("typed material option");
        if flag["required"] == true {
            syntax.push_str(&format!(" {name} {kind}"));
        } else {
            syntax.push_str(&format!(" [{name} {kind}]"));
        }
    }
    let arguments = match verb {
        "new-material" => "basalt.json --preset slate --seed 27",
        "init-material" => "mesh.json --preset slate --seed 27 --if-revision 0",
        "read-material" => "basalt.json",
        "set-material" => "basalt.json --seed 71",
        "edit-material-controls" => {
            r#"basalt.json '{"action":"set","id":"finish","value":0.65}' --if-revision 3"#
        }
        "arrange-material" => "basalt.json --if-revision 3",
        "preview-material-duplicate" | "duplicate-material-nodes" => {
            r#"basalt.json '{"nodes":["roughness","normal"],"incoming":"keep","offset":[40,40],"ids":{"normal":"test-normal"}}' --if-revision 3"#
        }
        "preview-material-layout" | "layout-material-nodes" => {
            "basalt.json hdistribute --nodes gradient,color,roughness --if-revision 3"
        }
        "add-material-node" => {
            "basalt.json tint --spec '{\"kind\":\"color\",\"color\":\"#286981\"}'"
        }
        "set-material-node" => "basalt.json grain --label 'River stone'",
        "set-material-node-bypass" => "basalt.json rough --bypassed true --if-revision 3",
        "remove-material-node" => "basalt.json rough",
        "connect-material" => "basalt.json normal source grain",
        "assign-material-output" => "basalt.json roughness grain",
        "material-node-png" => "basalt.json grain grain.png --width 256 --height 128",
        "export-material-map" => {
            "basalt.json roughness basalt-roughness.png --width 512 --height 512 --depth 16"
        }
        "render-material" => "basalt.json slate.png --mesh sphere --size 256",
        "apply-material" => "mesh.json plate 1001 --size 128 --if-revision 1",
        _ => return None,
    };
    let mut examples = vec![format!("liris sculpt {verb} {arguments}")];
    if verb == "edit-material-controls" {
        examples.extend([
            r#"liris sculpt edit-material-controls basalt.json '{"action":"save_preset","name":"Blue glaze"}' --if-revision 4"#.into(),
            r#"liris sculpt edit-material-controls basalt.json '{"action":"apply_preset","name":"Blue glaze"}' --if-revision 5"#.into(),
        ]);
    }
    if verb == "export-material-map" {
        examples.push("liris sculpt export-material-map basalt.json base-color glaze.png --control-preset 'Blue glaze' --if-revision 6".into());
    }
    Some(
        json!({"verb":verb,"syntax":syntax,"behavior":command.summary,"arguments":args,"options":options,"examples":examples,"material":help()}),
    )
}

pub(super) fn run(verb: &str, project: &ProjectFile, args: &[String]) -> Result<Option<Value>> {
    let command = command(verb).ok_or("unknown material command")?;
    if args.len() < command.positions.len() {
        return Err(format!(
            "Missing arguments. Run liris sculpt describe {verb}"
        ));
    }
    let (positionals, flags) = args.split_at(command.positions.len());
    if !flags.len().is_multiple_of(2) {
        return Err("Expected one value for each material option".into());
    }
    let mut values = json!({});
    let mut revision = None;
    for pair in flags.chunks_exact(2) {
        let name = pair[0]
            .strip_prefix("--")
            .ok_or("expected a named material option")?;
        let input = &pair[1];
        if verb != "new-material" && name == "if-revision" && revision.is_none() {
            revision = Some(input.parse::<u64>().map_err(|_| "invalid revision")?);
            continue;
        }
        if values.get(name).is_some() {
            return Err(format!("repeated option --{name}"));
        }
        let kind = command
            .options
            .iter()
            .find(|&&(option, _)| option == name)
            .map(|&(_, kind)| kind)
            .ok_or_else(|| format!("unknown option --{name}"))?;
        values[name] = match kind {
            "integer" => json!(
                input
                    .parse::<u32>()
                    .map_err(|_| format!("--{name} expects a nonnegative integer"))?
            ),
            "signed-integer" => json!(
                input
                    .parse::<i32>()
                    .map_err(|_| format!("--{name} expects an integer"))?
            ),
            "number" => json!(crate::finite_number(input, name)?),
            "boolean" => json!(
                input
                    .parse::<bool>()
                    .map_err(|_| format!("--{name} expects true or false"))?
            ),
            "json" => serde_json::from_str(input)
                .map_err(|error| format!("invalid node spec: {error}"))?,
            _ => json!(input),
        };
    }

    if verb == "new-material" {
        let mut doc = Document::new(960, 540)?;
        doc.edit(&[mutation("new", positionals, values)?])?;
        let saved = project.create(doc).map_err(|error| error.to_string())?;
        return Ok(Some(json!({"revision":saved.revision,"action":verb})));
    }
    if matches!(verb, "preview-material-layout" | "layout-material-nodes") && revision.is_none() {
        return Err("Material layout preview and apply require --if-revision N".into());
    }
    if matches!(
        verb,
        "preview-material-duplicate" | "duplicate-material-nodes"
    ) && revision.is_none()
    {
        return Err("Material duplication preview and apply require --if-revision N".into());
    }
    if let Some(action) = command.action {
        if matches!(verb, "edit-material-controls" | "set-material-node-bypass")
            && revision.is_none()
        {
            return Err(format!("{verb} requires --if-revision N"));
        }
        let batch = EditBatch::try_from(vec![mutation(action, positionals, values)?])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(revision, ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"revision":saved.revision,"action":verb})));
    }
    if verb == "apply-material" {
        let revision = revision.ok_or("apply-material requires --if-revision N")?;
        values["material"] = json!(positionals[0]);
        values["tile"] = json!(
            positionals[1]
                .parse::<u32>()
                .map_err(|_| "expected a numeric UDIM tile")?
        );
        if values.get("size").is_none() {
            values["size"] = json!(256);
        }
        let options: MaterialApply =
            serde_json::from_value(values).map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::ApplyMaterial(options))
            .map_err(|error| error.to_string())?;
        return Ok(Some(json!({"revision":saved.revision,"action":verb})));
    }

    let snapshot = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|required| required != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "read-material" {
        let mut state = snapshot.document.material_graph_state()?;
        state["revision"] = json!(snapshot.revision);
        return Ok(Some(state));
    }
    if verb == "preview-material-duplicate" {
        let mut plan =
            snapshot
                .document
                .preview_edit(mutation("duplicate", positionals, values)?)?;
        plan["revision"] = json!(snapshot.revision);
        return Ok(Some(plan));
    }
    if verb == "preview-material-layout" {
        let mut plan = snapshot
            .document
            .preview_edit(mutation("layout", positionals, values)?)?;
        plan["revision"] = json!(snapshot.revision);
        return Ok(Some(plan));
    }
    let target = positionals.last().expect("image command has a target");
    if target != "-"
        && !Path::new(target)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("material image output requires a .png destination or - for stdout".into());
    }
    let selected = values
        .as_object_mut()
        .expect("material options object")
        .remove("control-preset");
    let projected = selected
        .as_ref()
        .and_then(Value::as_str)
        .map(|name| snapshot.document.with_material_control_preset(name))
        .transpose()?;
    let document = projected.as_ref().unwrap_or(&snapshot.document);
    let dimension = |key: &str| values[key].as_u64().unwrap_or(256) as u32;
    let depth = || {
        let value = values["depth"].as_str().unwrap_or("8");
        if value == "8" {
            Ok(8)
        } else if value == "16" {
            Ok(16)
        } else {
            Err("material PNG depth must be 8 or 16 bits")
        }
    };
    let bytes = match verb {
        "render-material" => document.material_preview_png(
            &serde_json::from_value::<MaterialPreview>(values)
                .map_err(|error| error.to_string())?,
        )?,
        "export-material-map" => document.material_map_png(
            MaterialOutput::parse(&positionals[0])?,
            dimension("width"),
            dimension("height"),
            depth()?,
        )?,
        "material-node-png" => document.material_node_png(
            &positionals[0],
            dimension("width"),
            dimension("height"),
            depth()?,
        )?,
        _ => unreachable!("registered image command"),
    };
    if target == "-" {
        return write_binary_stdout(&bytes);
    }
    snapshot
        .write_material_png(Path::new(target), &bytes)
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"bytes":bytes.len()}),
    ))
}

fn mutation(action: &str, args: &[String], mut options: Value) -> Result<Value> {
    if matches!(action, "set_graph" | "set_node")
        && options.as_object().is_some_and(|fields| fields.is_empty())
    {
        return Err("give at least one field to edit".into());
    }
    options["action"] = json!(action);
    match action {
        "new" => {
            if options.get("name").is_none() {
                options["name"] = json!(match options["preset"].as_str() {
                    Some("slate") => "Weathered slate",
                    Some("sbs") => "Mineral glaze",
                    _ => "Untitled material",
                });
            }
        }
        "add_node" | "set_node" => {
            options["id"] = json!(args[0]);
            let [x, y] = ["x", "y"].map(|name| options.as_object_mut().unwrap().remove(name));
            match (x, y) {
                (Some(x), Some(y)) => options["at"] = json!([x, y]),
                (None, None) => {}
                _ => return Err("give both --x and --y to position a material node".into()),
            }
            if action == "add_node" {
                if options.get("spec").is_none() {
                    return Err("add-material-node requires --spec JSON".into());
                }
                if options.get("label").is_none() {
                    options["label"] = json!(args[0]);
                }
            }
        }
        "controls" | "duplicate" => {
            let bytes = if args[0] == "-" {
                crate::read_source("-", 16 * 1024, "material graph edit")?
            } else if args[0].len() <= 16 * 1024 {
                args[0].as_bytes().to_vec()
            } else {
                return Err("Material graph edit exceeds 16 KiB".into());
            };
            options["edit"] = serde_json::from_slice(&bytes)
                .map_err(|error| format!("invalid material graph edit: {error}"))?;
        }
        "layout" => {
            let nodes = options
                .as_object_mut()
                .unwrap()
                .remove("nodes")
                .ok_or("Specify --nodes ID,ID for the material layout selection.")?;
            let nodes = nodes
                .as_str()
                .ok_or("Material node selection requires a comma-separated ID list.")?;
            if nodes.len() > 8 * 1024 {
                return Err("Material node selection is too large.".into());
            }
            options["layout"] =
                json!({"mode":args[0],"nodes":nodes.split(',').map(str::trim).collect::<Vec<_>>()});
        }
        "set_node_bypass" => {
            options["id"] = json!(args[0]);
            if options.get("bypassed").is_none() {
                return Err("set-material-node-bypass requires --bypassed true or false".into());
            }
        }
        "remove_node" => options["id"] = json!(args[0]),
        "connect" => {
            options["node"] = json!(args[0]);
            options["port"] = json!(args[1]);
            options["source"] = json!((args[2] != "-").then_some(&args[2]));
        }
        "assign" => {
            options["output"] = json!(MaterialOutput::parse(&args[0])?);
            options["source"] = json!((args[1] != "-").then_some(&args[1]));
        }
        _ => {}
    }
    Ok(json!({"op":"edit_material","edit":options}))
}
