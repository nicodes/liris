mod studio;

use liris::{Document, EditBatch, MAX_FILE_BYTES, ProjectEdit, ProjectFile};
use serde_json::{Value, json};
use std::{env, fs::File, io::Read, path::Path, process::ExitCode};

type Result<T> = std::result::Result<T, String>;

const WORKSPACES: &[(&str, &str, &str)] = &[
    (
        "canvas",
        "planned",
        "Graphic design, UI design, layout, and typography",
    ),
    ("draw", "partial", "Illustration and 2D animation"),
    (
        "photo",
        "planned",
        "Photo editing, RAW development, and retouching",
    ),
    ("video", "planned", "Video editing, compositing, and VFX"),
    (
        "audio",
        "planned",
        "Audio editing, music production, and mixing",
    ),
    (
        "sculpt",
        "planned",
        "3D modeling and materials, CAD, and fabrication",
    ),
    (
        "docs",
        "planned",
        "Documents, spreadsheets, presentations, and PDF",
    ),
];

const VERBS: &[&str] = &[
    "new",
    "import",
    "create",
    "select",
    "selection",
    "inspect",
    "bounds",
    "move",
    "points",
    "move-point",
    "set",
    "duplicate",
    "delete",
    "reorder",
    "group",
    "ungroup",
    "transform",
    "clip",
    "unclip",
    "apply",
    "undo",
    "redo",
    "export",
    "describe",
    "help",
];
const BATCH_EXAMPLE: &str = r##"[{"op":"create","kind":"path","id":"mark","x":4,"y":6,"width":12,"height":10,"d":"M 0 0 L 12 0 Q 10 8 0 10 Z","fill":"none","stroke":"#aa2244","stroke_width":2},{"op":"set","id":"mark","stroke":"#003344","stroke_width":3},{"op":"move_point","id":"mark","segment":1,"point":0,"x":5,"y":6}]"##;

fn argument(name: &str, kind: &str, required: bool) -> Value {
    json!({"name": name, "type": kind, "required": required})
}

fn option(name: &str, kind: &str, required: bool) -> Value {
    argument(&format!("--{name}"), kind, required)
}

fn describe(verb: &str) -> Result<Value> {
    let layer = || argument("id", "layer-id", true);
    let group = || argument("group_id", "group-id", true);
    let x = || option("x", "number", true);
    let y = || option("y", "number", true);
    let appearance = || {
        vec![
            option("fill", "paint", false),
            json!({"name":"--fill-rule","type":"enum","values":["nonzero","evenodd"],"required":false}),
            option("stroke", "paint", false),
            option("stroke-width", "positive-number", false),
            option("opacity", "unit-interval", false),
            option("visible", "boolean", false),
            option("locked", "boolean", false),
        ]
    };
    let path_data = || json!({"name":"--d", "type":"svg-path-data", "required":false, "allowed_for":{"kind":"path"}});
    let (arguments, mut options, syntax, example) = match verb {
        "new" => (
            vec![],
            vec![
                option("width", "positive-integer", true),
                option("height", "positive-integer", true),
            ],
            "--width N --height N",
            "drawing.json --width 192 --height 96".into(),
        ),
        "import" => (
            vec![argument("source", "svg-file-or-stdin", true)],
            vec![],
            "SOURCE.svg or - for stdin",
            "drawing.json drawing.svg".into(),
        ),
        "create" => {
            let mut options = vec![
                x(),
                y(),
                option("width", "positive-number", true),
                option("height", "positive-number", true),
            ];
            options.extend(appearance());
            let mut path = path_data();
            path["required_when"] = json!({"kind":"path"});
            options.push(path);
            (
                vec![
                    json!({"name":"kind","type":"enum","values":["rectangle","ellipse","path"],"required":true}),
                    argument("id", "new-layer-id", true),
                ],
                options,
                "rectangle|ellipse|path ID --x X --y Y --width W --height H [--d SVG_PATH] [paint options]",
                "drawing.json path mark --x 4 --y 6 --width 12 --height 10 --d 'M 0 0 L 12 0 Q 10 8 0 10 Z' --fill none --stroke '#aa2244' --stroke-width 2".into(),
            )
        }
        "select" => (vec![layer()], vec![], "ID", "drawing.json mark".into()),
        "selection" => (vec![], vec![], "", "drawing.json".into()),
        "inspect" => (
            vec![argument("id", "layer-or-group-id", false)],
            vec![],
            "[ID]",
            "drawing.json".into(),
        ),
        "bounds" => (
            vec![argument("id", "layer-or-group-id", true)],
            vec![],
            "ID",
            "drawing.json mark".into(),
        ),
        "move" => (
            vec![layer()],
            vec![x(), y()],
            "ID --x X --y Y",
            "drawing.json mark --x 20 --y 12".into(),
        ),
        "points" => (vec![layer()], vec![], "ID", "drawing.json mark".into()),
        "move-point" => (
            vec![layer()],
            vec![
                option("segment", "nonnegative-integer", true),
                option("point", "nonnegative-integer", true),
                x(),
                y(),
            ],
            "ID --segment N --point N --x X --y Y",
            "drawing.json mark --segment 1 --point 0 --x 5 --y 6".into(),
        ),
        "set" => {
            let mut options = vec![
                option("width", "positive-number", false),
                option("height", "positive-number", false),
            ];
            options.extend(appearance());
            options.push(path_data());
            (
                vec![layer()],
                options,
                "ID [--width W] [--height H] [--d SVG_PATH] [paint options]",
                "drawing.json mark --stroke '#003344' --stroke-width 3".into(),
            )
        }
        "duplicate" => (
            vec![layer(), argument("new_id", "new-layer-id", true)],
            vec![],
            "ID NEW_ID",
            "drawing.json mark copy".into(),
        ),
        "delete" => (vec![layer()], vec![], "ID", "drawing.json mark".into()),
        "reorder" => (
            vec![layer()],
            vec![option("index", "nonnegative-integer", true)],
            "ID --index N",
            "drawing.json mark --index 0".into(),
        ),
        "group" => (
            vec![
                argument("group_id", "new-group-id", true),
                json!({"name":"members","type":"layer-or-group-id","required":true,"variadic":true,"minimum":2}),
            ],
            vec![],
            "GROUP_ID MEMBER MEMBER [MEMBER ...]",
            "drawing.json logo mark label".into(),
        ),
        "ungroup" | "unclip" => (
            vec![group()],
            vec![],
            "GROUP_ID",
            "drawing.json logo".into(),
        ),
        "transform" => (
            vec![argument("id", "layer-or-group-id", true)],
            vec![
                option("matrix", "comma-separated-affine-matrix", false),
                option("translate", "comma-separated-coordinate-pair", false),
                option("rotate", "degrees", false),
                option("scale", "comma-separated-coordinate-pair", false),
                option("origin", "comma-separated-coordinate-pair", false),
            ],
            "ID (--matrix A,B,C,D,E,F | --translate X,Y | --rotate DEGREES [--origin X,Y] | --scale X,Y [--origin X,Y])",
            "drawing.json logo --rotate 30 --origin 40,20".into(),
        ),
        "clip" => (
            vec![group(), argument("mask_id", "direct-child-layer-id", true)],
            vec![],
            "GROUP_ID MASK_ID",
            "drawing.json logo mask".into(),
        ),
        "apply" => (
            vec![argument("source", "json-array-or-stdin", true)],
            vec![],
            "JSON_ARRAY or - for stdin",
            format!("drawing.json '{BATCH_EXAMPLE}'"),
        ),
        "undo" | "redo" => (vec![], vec![], "", "drawing.json".into()),
        "export" => (
            vec![argument("output", "file-or-stdout", true)],
            vec![],
            "OUTPUT.svg or - for stdout",
            "drawing.json drawing.svg".into(),
        ),
        "describe" => (
            vec![argument("verb", "draw-verb", true)],
            vec![],
            "VERB",
            "create".into(),
        ),
        "help" => (vec![], vec![], "", String::new()),
        _ => return Err(format!("Unknown Draw verb {verb}. Run liris draw help")),
    };
    let mut positionals = Vec::new();
    if !matches!(verb, "describe" | "help") {
        positionals.push(argument("file", "project-file", true));
    }
    positionals.extend(arguments);
    if !matches!(
        verb,
        "new"
            | "import"
            | "selection"
            | "inspect"
            | "bounds"
            | "points"
            | "export"
            | "describe"
            | "help"
    ) {
        options.push(option("if-revision", "nonnegative-integer", false));
    }
    let example = format!("liris draw {verb} {example}");
    let mut description = json!({
        "verb": verb,
        "syntax": syntax,
        "arguments": positionals,
        "options": options,
        "examples": [example.trim_end()],
    });
    if verb == "set" {
        description["minimum_edit_options"] = json!(1);
    }
    match verb {
        "points" | "move-point" => {
            description["coordinates"] = json!(
                "Coordinates are local to the path. Segment indices count all commands including M and Z. Point indices count coordinate pairs in each command, with the anchor last. Both indices start at zero."
            );
        }
        "bounds" => {
            description["coordinates"] = json!(
                "Axis-aligned bounds in document pixels, including hidden and locked geometry and excluding strokes. A clipped group uses its mask geometry. Query a child directly to measure its geometry before clipping."
            );
            description["response"] = json!(["revision", "id", "x", "y", "width", "height"]);
        }
        "create" | "set" => {
            description["paint"] = json!(
                "Use #RGB, #RRGGBB, or none. SVG path data uses absolute M, L, Q, C, and Z commands."
            );
            description["batch_example"] = serde_json::from_str::<Value>(BATCH_EXAMPLE).unwrap();
        }
        "group" => {
            description["members"] = json!(
                "Use at least two sibling layers or groups. The group retains their paint order and occupies the frontmost member's position."
            );
            description["batch_example"] =
                json!([{"op":"group","id":"logo","members":["mark","label"]}]);
        }
        "ungroup" => {
            description["behavior"] = json!(
                "Unclip the group first if needed. Ungrouping composes the group transform into its direct members."
            );
            description["batch_example"] = json!([{"op":"ungroup","id":"logo"}]);
        }
        "unclip" => {
            description["behavior"] =
                json!("Releases the mask and preserves the group and member order.");
            description["batch_example"] = json!([{"op":"unclip","id":"logo"}]);
        }
        "transform" => {
            description["exactly_one_of"] =
                json!(["--matrix", "--translate", "--rotate", "--scale"]);
            description["origin_requires_one_of"] = json!(["--rotate", "--scale"]);
            description["coordinates"] = json!(
                "Transforms pre-multiply the current matrix in parent space. Matrix order is SVG a,b,c,d,e,f. Positive rotation is clockwise, and the default origin is 0,0."
            );
            description["batch_example"] =
                json!([{"op":"transform","id":"logo","matrix":[1,0,0,1,20,12]}]);
        }
        "clip" => {
            description["behavior"] = json!(
                "Uses the geometry of a direct child layer as the mask. Clears its fill and stroke and moves it to the back. Fill added afterward paints below the clipped content. Stroke paints above it."
            );
            description["batch_example"] = json!([{"op":"clip","id":"logo","mask":"mask"}]);
        }
        "apply" => {
            description["operations"] = json!([
                "create",
                "select",
                "move",
                "move_point",
                "set",
                "duplicate",
                "delete",
                "reorder",
                "group",
                "ungroup",
                "transform",
                "clip",
                "unclip"
            ]);
            description["batch_example"] = serde_json::from_str::<Value>(BATCH_EXAMPLE).unwrap();
        }
        _ => {}
    }
    Ok(description)
}

fn help() -> Value {
    let commands: serde_json::Map<String, Value> = VERBS
        .iter()
        .map(|verb| ((*verb).into(), describe(verb).unwrap()["syntax"].clone()))
        .collect();
    let workspaces: Vec<Value> = WORKSPACES
        .iter()
        .map(|(name, status, scope)| json!({"name": name, "status": status, "scope": scope}))
        .collect();
    json!({
        "workspaces": workspaces,
        "studio": studio::help(),
        "usage":"liris draw VERB FILE [arguments] or liris draw describe VERB",
        "draw_aliases": ["vector"],
        "commands": commands,
        "coordinates":"Pixels from the top left. Reorder index 0 is the back layer.",
        "paint_options":"--fill PAINT --fill-rule nonzero|evenodd --stroke PAINT --stroke-width N --opacity 0..1 --visible BOOL --locked BOOL. Paint is #RGB, #RRGGBB, or none.",
        "path_options":"Path creation requires --d with absolute SVG M, L, Q, C, and Z commands. Use liris draw points to inspect path points, liris draw move-point to edit a local coordinate pair, and liris draw set --d to replace path geometry.",
        "group_options":"Use liris draw inspect for layer or group data and liris draw bounds for document-space geometry. A clip mask is a direct child layer of the group. Selection remains on layers.",
        "edit_options":"--if-revision N rejects stale writes. Use @selection for the active layer ID.",
        "example_batch":serde_json::from_str::<Value>(BATCH_EXAMPLE).unwrap()
    })
}

fn data<R: Read>(r: R) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    r.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err("Input exceeds 32 MiB".into());
    }
    Ok(buf)
}
fn props(args: &[String]) -> Result<Value> {
    if !args.len().is_multiple_of(2) {
        return Err("Expected --property value pairs".into());
    }
    let mut p = json!({});
    for pair in args.chunks_exact(2) {
        let k = pair[0]
            .strip_prefix("--")
            .ok_or("Expected a named option")?;
        let v = &pair[1];
        let key = match k {
            "fill-rule" => "fill_rule",
            "stroke-width" => "stroke_width",
            _ => k,
        };
        if p.get(key).is_some() {
            return Err(format!("Repeated --{k}"));
        }
        p[key] = match k {
            "fill" | "fill-rule" | "stroke" | "d" => json!(v),
            "visible" | "locked" => json!(
                v.parse::<bool>()
                    .map_err(|_| format!("Expected true or false for {k}"))?
            ),
            "index" | "segment" | "point" | "x" | "y" | "width" | "height" | "opacity"
            | "stroke-width" => {
                let n = v
                    .parse::<serde_json::Number>()
                    .map_err(|_| format!("Expected a number for {k}"))?;
                Value::Number(n)
            }
            _ => return Err(format!("Unknown option --{k}")),
        }
    }
    Ok(p)
}
fn find_entry<'a>(entries: &'a Value, id: &str) -> Option<&'a Value> {
    entries.as_array()?.iter().find(|entry| entry["id"] == id)
}
fn resolve<'a>(doc: &'a Value, id: &'a str) -> Result<&'a str> {
    if id == "@selection" {
        doc["selection"]
            .as_str()
            .ok_or_else(|| "No layer selected".into())
    } else {
        Ok(id)
    }
}
fn finite_number(value: &str, flag: &str) -> Result<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("Expected a finite number for {flag}"))
}

fn numbers<const N: usize>(value: &str, flag: &str) -> Result<[f64; N]> {
    let mut parts = value.split(',');
    let mut values = [0.0; N];
    let wrong_count = || format!("Expected {N} comma-separated numbers for {flag}");
    for value in &mut values {
        *value = finite_number(parts.next().ok_or_else(wrong_count)?, flag)?;
    }
    if parts.next().is_some() {
        return Err(wrong_count());
    }
    Ok(values)
}

fn transform_matrix(args: &[String]) -> Result<[f64; 6]> {
    if !args.len().is_multiple_of(2) {
        return Err("Expected a value for each transform option".into());
    }
    let mut matrix = None;
    let mut origin = None;
    let mut allows_origin = false;
    for pair in args.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        if flag == "--origin" {
            if origin.is_some() {
                return Err("Repeated --origin".into());
            }
            origin = Some(numbers::<2>(value, flag)?);
            continue;
        }
        if matrix.is_some() {
            return Err(
                "Provide exactly one of --matrix, --translate, --rotate, or --scale".into(),
            );
        }
        allows_origin = matches!(flag, "--scale" | "--rotate");
        matrix = Some(match flag {
            "--matrix" => numbers(value, flag)?,
            "--translate" => {
                let [x, y] = numbers(value, flag)?;
                [1.0, 0.0, 0.0, 1.0, x, y]
            }
            "--rotate" => {
                let degrees = finite_number(value, flag)?;
                let (sin, cos) = (degrees % 360.0).to_radians().sin_cos();
                [cos, sin, -sin, cos, 0.0, 0.0]
            }
            "--scale" => {
                let [x, y] = numbers(value, flag)?;
                [x, 0.0, 0.0, y, 0.0, 0.0]
            }
            _ => return Err(format!("Unknown transform option {flag}")),
        });
    }
    let mut matrix =
        matrix.ok_or("Provide exactly one of --matrix, --translate, --rotate, or --scale")?;
    if let Some([x, y]) = origin {
        if !allows_origin {
            return Err("--origin requires --rotate or --scale".into());
        }
        matrix[4] = x - (matrix[0] * x + matrix[2] * y);
        matrix[5] = y - (matrix[1] * x + matrix[3] * y);
    }
    if !matrix.iter().all(|entry| entry.is_finite()) {
        return Err("Transform matrix must contain finite numbers".into());
    }
    Ok(matrix)
}

fn steps(op: &str, a: &[String]) -> Result<Vec<Value>> {
    let mut v = match (op, a) {
        ("apply", [source]) => {
            let input = if source == "-" {
                data(std::io::stdin().lock())?
            } else {
                source.as_bytes().to_vec()
            };
            return serde_json::from_slice(&input).map_err(|e| e.to_string());
        }
        ("create", [kind, id, flags @ ..]) => {
            let mut p = props(flags)?;
            p["kind"] = json!(kind);
            p["id"] = json!(id);
            p
        }
        ("move" | "move-point" | "set" | "reorder", [id, flags @ ..]) if !flags.is_empty() => {
            let mut p = props(flags)?;
            p["id"] = json!(id);
            p
        }
        ("delete" | "select" | "ungroup" | "unclip", [id]) => json!({"id":id}),
        ("duplicate", [id, new_id]) => json!({"id":id,"new_id":new_id}),
        ("group", [id, members @ ..]) if members.len() >= 2 => {
            json!({"id":id,"members":members})
        }
        ("group", _) => return Err("Expected a group ID and at least two members".into()),
        ("transform", [id, flags @ ..]) => json!({"id":id,"matrix":transform_matrix(flags)?}),
        ("clip", [id, mask]) => json!({"id":id,"mask":mask}),
        _ => {
            return Err(format!(
                "Unknown command or arguments for {op}. Run liris draw help"
            ));
        }
    };
    v["op"] = json!(if op == "move-point" { "move_point" } else { op });
    Ok(vec![v])
}
fn run() -> Result<Option<Value>> {
    let mut input = env::args().skip(1).collect::<Vec<_>>();
    if input.first().is_some_and(|arg| arg == "studio") {
        return studio::run(&input[1..]);
    }
    if let Some(namespace) = input.first().map(String::as_str) {
        if matches!(namespace, "draw" | "vector") {
            input.remove(0);
        } else if WORKSPACES
            .iter()
            .any(|(name, status, _)| *name == namespace && *status == "planned")
        {
            return Err(format!(
                "The {namespace} workspace is planned. Run liris help"
            ));
        } else if !matches!(namespace, "help" | "--help" | "-h" | "--version") {
            return Err("Expected liris draw VERB. Run liris help".into());
        }
    }
    if input.is_empty() || matches!(input[0].as_str(), "help" | "--help" | "-h") {
        return Ok(Some(help()));
    }
    if input == ["--version"] {
        println!(
            "liris {}",
            option_env!("VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
        );
        return Ok(None);
    }
    match input.as_slice() {
        [verb, flag] if matches!(flag.as_str(), "--help" | "-h") => {
            return Ok(Some(describe(verb)?));
        }
        [command, verb] if command == "describe" => return Ok(Some(describe(verb)?)),
        [command, ..] if command == "describe" => {
            return Err("Expected liris draw describe VERB".into());
        }
        [verb, ..] if !VERBS.contains(&verb.as_str()) => {
            return Err(format!("Unknown Draw verb {verb}. Run liris draw help"));
        }
        _ => {}
    }
    if input.len() < 2 {
        return Err("Expected a project file. Run liris help".into());
    }
    let op = input.remove(0);
    let project = ProjectFile::new(input.remove(0));
    let mut expected = None;
    if let Some(i) = input.iter().position(|s| s == "--if-revision") {
        expected = Some(
            input
                .get(i + 1)
                .ok_or("Missing revision")?
                .parse::<u64>()
                .map_err(|_| "Invalid revision")?,
        );
        input.drain(i..i + 2);
    }
    let args = &input[..];
    let read_only = matches!(
        op.as_str(),
        "selection" | "inspect" | "bounds" | "points" | "export"
    );
    let creates_project = matches!(op.as_str(), "new" | "import");
    if expected.is_some() && (read_only || creates_project) {
        return Err("Revision checks apply to edits only".into());
    }
    if creates_project {
        let document = if op == "new" {
            let p = props(args)?;
            if args.len() != 4 {
                return Err("Provide --width and --height".into());
            }
            let size = |k: &str| {
                p[k].as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| format!("Expected integer --{k}"))
            };
            Document::new(size("width")?, size("height")?)?
        } else {
            let [source] = args else {
                return Err("Expected liris draw import PROJECT SOURCE.svg or - for stdin".into());
            };
            project.check_new_destination().map_err(|e| e.to_string())?;
            let bytes = if source == "-" {
                data(std::io::stdin().lock())?
            } else {
                let f = File::open(source).map_err(|e| format!("Cannot open {source}: {e}"))?;
                data(f)?
            };
            let svg = std::str::from_utf8(&bytes).map_err(|e| format!("Invalid SVG UTF-8: {e}"))?;
            Document::from_svg(svg)?
        };
        let saved = project.create(document).map_err(|e| e.to_string())?;
        return Ok(Some(json!({"revision":saved.revision,"action":op})));
    }
    if read_only {
        let snapshot = project.read().map_err(|e| e.to_string())?;
        let revision = snapshot.revision;
        if op == "bounds" {
            let [id] = args else {
                return Err("Expected liris draw bounds PROJECT ID".into());
            };
            let mut info = json!(snapshot.document.bounds(id)?);
            info["revision"] = json!(revision);
            return Ok(Some(info));
        }
        let document = snapshot.document.inspect();
        return match (op.as_str(), args) {
            ("inspect", []) => {
                let mut info = document;
                info["revision"] = json!(revision);
                Ok(Some(info))
            }
            ("inspect", [id]) => {
                let id = resolve(&document, id)?;
                let entry = find_entry(&document["layers"], id)
                    .or_else(|| find_entry(&document["groups"], id))
                    .ok_or_else(|| format!("Unknown layer or group {id}"))?;
                Ok(Some(entry.clone()))
            }
            ("points", [id]) => {
                let points = snapshot.document.points(resolve(&document, id)?)?;
                Ok(Some(json!({"revision": revision, "points": points})))
            }
            ("selection", []) => Ok(Some(match document["selection"].as_str() {
                Some(id) => find_entry(&document["layers"], id)
                    .cloned()
                    .ok_or_else(|| format!("Unknown layer {id}"))?,
                None => Value::Null,
            })),
            ("export", [target]) if target == "-" => {
                println!("{}", snapshot.document.svg()?);
                Ok(None)
            }
            ("export", [target]) => {
                let bytes = snapshot
                    .write_svg(Path::new(target))
                    .map_err(|e| e.to_string())?;
                Ok(Some(
                    json!({"revision":revision,"output":target,"bytes":bytes}),
                ))
            }
            _ => Err(format!("Invalid arguments for {op}")),
        };
    }
    let edit = match (op.as_str(), args) {
        ("undo", []) => ProjectEdit::Undo,
        ("redo", []) => ProjectEdit::Redo,
        _ => ProjectEdit::Batch(EditBatch::try_from(steps(&op, args)?).map_err(|e| e.to_string())?),
    };
    let saved = project.update(expected, edit).map_err(|e| e.to_string())?;
    Ok(Some(json!({"revision":saved.revision,"action":op})))
}
fn main() -> ExitCode {
    match run() {
        Ok(value) => {
            if let Some(out) = value {
                println!("{out}")
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", json!({"error":error}));
            ExitCode::FAILURE
        }
    }
}
