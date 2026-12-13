use liris::Document;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

type Result<T> = std::result::Result<T, String>;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const HISTORY: usize = 50;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    format: u32,
    revision: u64,
    document: Document,
    past: Vec<Document>,
    future: Vec<Document>,
}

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
    "move",
    "points",
    "move-point",
    "set",
    "duplicate",
    "delete",
    "reorder",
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
            vec![argument("id", "layer-id", false)],
            vec![],
            "[ID]",
            "drawing.json".into(),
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
        "new" | "import" | "selection" | "inspect" | "points" | "export" | "describe" | "help"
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
        "create" | "set" => {
            description["paint"] = json!(
                "Use #RGB, #RRGGBB, or none. SVG path data uses absolute M, L, Q, C, and Z commands."
            );
            description["batch_example"] = serde_json::from_str::<Value>(BATCH_EXAMPLE).unwrap();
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
                "reorder"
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
        "usage":"liris draw VERB FILE [arguments] or liris draw describe VERB",
        "draw_aliases": ["vector"],
        "commands": commands,
        "coordinates":"Pixels from the top left. Reorder index 0 is the back layer.",
        "paint_options":"--fill PAINT --fill-rule nonzero|evenodd --stroke PAINT --stroke-width N --opacity 0..1 --visible BOOL --locked BOOL. Paint is #RGB, #RRGGBB, or none.",
        "path_options":"Path creation requires --d with absolute SVG M, L, Q, C, and Z commands. Use liris draw points to inspect path points, liris draw move-point to edit a local coordinate pair, and liris draw set --d to replace path geometry.",
        "edit_options":"--if-revision N rejects stale writes. Use @selection for the active layer ID.",
        "example_batch":serde_json::from_str::<Value>(BATCH_EXAMPLE).unwrap()
    })
}

fn data<R: Read>(r: R) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    r.take(MAX_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_BYTES {
        return Err("Input exceeds 32 MiB".into());
    }
    Ok(buf)
}
fn sibling(path: &Path, ext: &str) -> Result<PathBuf> {
    let mut name = path
        .file_name()
        .ok_or("Expected a file path")?
        .to_os_string();
    name.push(ext);
    Ok(path.with_file_name(name))
}
fn store(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Output exceeds 32 MiB".into());
    }
    let tmp = sibling(path, &format!(".{}.tmp", std::process::id()))?;
    let mut f = File::create_new(&tmp).map_err(|e| format!("Cannot create temporary file: {e}"))?;
    let status = (|| -> std::io::Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if replace {
            fs::rename(&tmp, path)
        } else {
            fs::hard_link(&tmp, path)
        }
    })();
    if !replace || status.is_err() {
        let _ = fs::remove_file(tmp);
    }
    status.map_err(|e| format!("Cannot write {}: {e}", path.display()))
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
fn get_layer(doc: &Value, id: &str) -> Result<Value> {
    doc["layers"]
        .as_array()
        .and_then(|layers| layers.iter().find(|l| l["id"] == id))
        .cloned()
        .ok_or_else(|| format!("Unknown layer {id}"))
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
fn steps(doc: &Value, op: &str, a: &[String]) -> Result<Vec<Value>> {
    let mut v = match (op, a) {
        ("apply", [source]) => {
            let input = if source == "-" {
                data(std::io::stdin().lock())?
            } else {
                source.as_bytes().to_vec()
            };
            let mut ops: Vec<Value> = serde_json::from_slice(&input).map_err(|e| e.to_string())?;
            if ops.is_empty() {
                return Err("Empty batch".into());
            }
            // Resolve selection against the revision the caller inspected.
            for item in &mut ops {
                if item["id"] == "@selection" {
                    item["id"] = json!(resolve(doc, "@selection")?);
                }
            }
            return Ok(ops);
        }
        ("create", [kind, id, flags @ ..]) => {
            let mut p = props(flags)?;
            p["kind"] = json!(kind);
            p["id"] = json!(id);
            p
        }
        ("move" | "move-point" | "set" | "reorder", [id, flags @ ..]) if !flags.is_empty() => {
            let mut p = props(flags)?;
            p["id"] = json!(resolve(doc, id)?);
            p
        }
        ("delete" | "select", [id]) => json!({"id":resolve(doc,id)?}),
        ("duplicate", [id, new_id]) => json!({"id":resolve(doc,id)?,"new_id":new_id}),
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
    let path = PathBuf::from(input.remove(0));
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
    let read_only = matches!(op.as_str(), "selection" | "inspect" | "points" | "export");
    let creates_project = matches!(op.as_str(), "new" | "import");
    if expected.is_some() && (read_only || creates_project) {
        return Err("Revision checks apply to edits only".into());
    }
    if path.is_symlink() {
        return Err("Open the project directly instead of through a symbolic link".into());
    }
    // Lock a stable sibling inode because saving replaces the document inode.
    let _lock = if read_only {
        None
    } else {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(sibling(&path, ".liris-lock")?)
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        Some(lock)
    };
    let mut project = if creates_project {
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
            if path.try_exists().map_err(|e| e.to_string())? {
                return Err(format!("Project already exists: {}", path.display()));
            }
            let bytes = if source == "-" {
                data(std::io::stdin().lock())?
            } else {
                let f = File::open(source).map_err(|e| format!("Cannot open {source}: {e}"))?;
                data(f)?
            };
            let svg = std::str::from_utf8(&bytes).map_err(|e| format!("Invalid SVG UTF-8: {e}"))?;
            Document::from_svg(svg)?
        };
        Project {
            format: 1,
            revision: 0,
            document,
            past: vec![],
            future: vec![],
        }
    } else {
        let f = File::open(&path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
        serde_json::from_slice::<Project>(&data(f)?).map_err(|e| format!("Invalid project: {e}"))?
    };
    if project.format != 1 {
        return Err("Unsupported project version".into());
    }
    if expected.is_some_and(|r| r != project.revision) {
        return Err(format!(
            "Revision conflict. Current revision is {}",
            project.revision
        ));
    }
    let mut info = project.document.inspect();
    info["revision"] = json!(project.revision);
    match (op.as_str(), args) {
        ("new" | "import", _) => {}
        ("inspect", []) => return Ok(Some(info)),
        ("inspect", [id]) => return Ok(Some(get_layer(&info, resolve(&info, id)?)?)),
        ("points", [id]) => {
            let points = project.document.points(resolve(&info, id)?)?;
            return Ok(Some(
                json!({"revision": project.revision, "points": points}),
            ));
        }
        ("selection", []) => {
            return Ok(Some(match info["selection"].as_str() {
                Some(id) => get_layer(&info, id)?,
                None => Value::Null,
            }));
        }
        ("export", [target]) => {
            let svg = project.document.svg()?;
            if target == "-" {
                println!("{svg}");
                return Ok(None);
            }
            store(Path::new(target), svg.as_bytes(), false)?;
            return Ok(Some(
                json!({"revision":project.revision,"output":target,"bytes":svg.len()}),
            ));
        }
        ("undo" | "redo", []) => {
            let (src, dst) = if op == "undo" {
                (&mut project.past, &mut project.future)
            } else {
                (&mut project.future, &mut project.past)
            };
            let previous = src.pop().ok_or_else(|| format!("Nothing to {op}"))?;
            dst.push(std::mem::replace(&mut project.document, previous));
        }
        _ if read_only => return Err(format!("Invalid arguments for {op}")),
        _ => {
            let changes = steps(&info, &op, args)?;
            project.past.push(project.document.clone());
            if project.past.len() > HISTORY {
                project.past.remove(0);
            }
            project.document.edit(&changes)?;
            project.future.clear();
        }
    }
    if !creates_project {
        project.revision = project.revision.checked_add(1).ok_or("Revision overflow")?;
    }
    project.document.svg()?;
    let bytes = serde_json::to_vec(&project).map_err(|e| e.to_string())?;
    store(&path, &bytes, !creates_project)?;
    Ok(Some(json!({"revision":project.revision,"action":op})))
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
