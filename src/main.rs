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

fn help() -> Value {
    json!({
        "usage":"liris vector VERB FILE [arguments]",
        "commands":{
            "new":"--width N --height N",
            "create":"rectangle|ellipse ID --x X --y Y --width W --height H [--fill COLOR]",
            "select":"ID", "selection":"", "inspect":"[ID]",
            "move":"ID --x X --y Y",
            "set":"ID [--fill COLOR] [--width W] [--height H] [--opacity 0..1] [--visible BOOL] [--locked BOOL]",
            "duplicate":"ID NEW_ID", "delete":"ID", "reorder":"ID --index N",
            "apply":"JSON_ARRAY or - for stdin","undo":"","redo":"","export":"OUTPUT.svg or - for stdout"
        },
        "coordinates":"Pixels from the top left. Reorder index 0 is the back layer.",
        "edit_options":"--if-revision N rejects stale writes. Use @selection for the active layer ID.",
        "example_batch":[{"op":"move","id":"dot","x":12,"y":50},{"op":"set","id":"dot","fill":"#ffc233"}]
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
        if p.get(k).is_some() {
            return Err(format!("Repeated --{k}"));
        }
        p[k] = match k {
            "fill" => json!(v),
            "visible" | "locked" => json!(
                v.parse::<bool>()
                    .map_err(|_| format!("Expected true or false for {k}"))?
            ),
            "index" | "x" | "y" | "width" | "height" | "opacity" => {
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
        ("move" | "set" | "reorder", [id, flags @ ..]) if !flags.is_empty() => {
            let mut p = props(flags)?;
            p["id"] = json!(resolve(doc, id)?);
            p
        }
        ("delete" | "select", [id]) => json!({"id":resolve(doc,id)?}),
        ("duplicate", [id, new_id]) => json!({"id":resolve(doc,id)?,"new_id":new_id}),
        _ => {
            return Err(format!(
                "Unknown command or arguments for {op}. Run liris vector help"
            ));
        }
    };
    v["op"] = json!(op);
    Ok(vec![v])
}
fn run() -> Result<Option<Value>> {
    let mut input = env::args().skip(1).collect::<Vec<_>>();
    if input.first().is_some_and(|a| a == "vector") {
        input.remove(0);
    } else if !input.is_empty()
        && !matches!(input[0].as_str(), "help" | "--help" | "-h" | "--version")
    {
        return Err("Expected liris vector VERB. Run liris help".into());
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
    let read_only = matches!(op.as_str(), "selection" | "inspect" | "export");
    if expected.is_some() && (read_only || op == "new") {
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
    let mut project = if op == "new" {
        let p = props(args)?;
        if args.len() != 4 {
            return Err("Provide --width and --height".into());
        }
        let size = |k: &str| {
            p[k].as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("Expected integer --{k}"))
        };
        Project {
            format: 1,
            revision: 0,
            document: Document::new(size("width")?, size("height")?)?,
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
        ("new", _) => {}
        ("inspect", []) => return Ok(Some(info)),
        ("inspect", [id]) => return Ok(Some(get_layer(&info, resolve(&info, id)?)?)),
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
    if op != "new" {
        project.revision = project.revision.checked_add(1).ok_or("Revision overflow")?;
    }
    project.document.svg()?;
    let bytes = serde_json::to_vec(&project).map_err(|e| e.to_string())?;
    store(&path, &bytes, op != "new")?;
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
