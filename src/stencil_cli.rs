use std::{io::ErrorKind, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    Document, EditBatch, MAX_STENCIL_COMMANDS, MAX_STENCIL_CONTOURS, MAX_STENCIL_INPUT_BYTES,
    MAX_STENCIL_PIXELS, MAX_STENCIL_SVG_BYTES, ProjectEdit, ProjectError, ProjectFile, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, read_source, write_binary_stdout};

mod placement;
pub(crate) mod print_proof;
mod production;
mod registration;

pub(crate) const VERBS: &[&str] = &[
    "import-stencil",
    "trace-stencil",
    "read-stencil",
    "move-stencil-contour",
    "set-stencil-point",
    "remove-stencil-contour",
    "set-stencil-sheet",
    "export-stencil",
    "inspect-stencil-registration",
    "export-stencil-registration",
    "preview-stencil-placement",
    "apply-stencil-placement",
    "read-stencil-print-proof",
    "export-stencil-print-proof",
    "set-stencil-production",
    "set-stencil-mat",
    "remove-stencil-mat",
    "assign-stencil-mat",
    "release-stencil-mat",
    "preview-stencil-mat",
    "read-stencil-production",
    "export-stencil-sheet",
    "dry-run-stencil",
    "read-stencil-sheet-map",
    "export-stencil-sheet-map",
];

pub(crate) fn production_help() -> Value {
    production::help()
}

pub(crate) fn help() -> Value {
    json!({
        "units":"Sheet dimensions, path points and contour translations use millimetres. SVG uses 96 CSS pixels per inch. Supported physical viewport units are px, mm, cm, in, pt, pc and quarter-millimetres.",
        "vector":"Import editable rectangle, ellipse, and path outlines, including groups, transforms and compound curves. SVG meet, slice and none are interpreted in physical viewport coordinates. Artwork outside the sheet fails with the affected contour. Supported solid strokes provide centerline geometry on closed paths. Inert class attributes are accepted without CSS. Hidden and unpainted elements contribute no contours. Explicit data-layer, data-kind and data-operation values must be cut. A marked stroke-only outline without an explicit or inherited fill-rule uses even-odd nesting. Clipping, partial opacity, gradients, patterns, dashed strokes and arbitrary effects are outside stencil import.",
        "trace":"Trace dark foreground on a still PNG or JPEG at 96 DPI by default. Threshold is 0 through 255 and includes the threshold level. Alpha composites over white. Vertices follow the exact pixel edges. Diagonally touching foreground pixels stay in separate 4-connected contours, and holes have opposite winding.",
        "editing":"Contour IDs persist through point edits and translations. Segment and point indices are zero based. A sheet resize preserves artwork coordinates and fails if a contour would be out of bounds. Importing or tracing over a saved stencil requires --replace true.",
        "export":"Write a standalone physical SVG with a millimetre viewport and closed outline paths.",
        "limits":{"input_image_bytes":MAX_STENCIL_INPUT_BYTES,"source_svg_bytes":MAX_STENCIL_SVG_BYTES,"image_pixels":MAX_STENCIL_PIXELS,"contours":MAX_STENCIL_CONTOURS,"commands":MAX_STENCIL_COMMANDS,"sheet_mm":[0.01,10000],"dpi":[12,1200]},
        "production":production::help(),
        "manual_registration":registration::scope(),
        "stencil_placement":placement::scope(),
        "batch_import":{
            "svg":{"op":"import_stencil","svg":"<svg width='24mm' height='18mm' viewBox='0 0 24 18'><rect x='2' y='2' width='16' height='10'/></svg>","replace":false},
            "raster":{"op":"trace_stencil","image_data":"BASE64_PNG_OR_JPEG","threshold":128,"dpi":96,"replace":false}
        },
        "batch_example":[{"op":"edit_stencil","edit":{"kind":"move_contour","id":"contour-1","dx":1.25,"dy":0.5}}]
    })
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if let Some(value) = placement::describe(verb)
        .or_else(|| registration::describe(verb))
        .or_else(|| production::describe(verb))
        .or_else(|| print_proof::describe(verb))
    {
        return Some(value);
    }
    let project = argument("file", "project-file", true);
    let number = |name| option(name, "millimetres", true);
    let id = || argument("id", "stencil-contour-id", true);
    let source = |kind| argument("source", kind, true);
    let replace = || option("replace", "true|false", false);
    let (args, mut options, syntax, example) = match verb {
        "import-stencil" => (
            vec![project, source("svg-file-or-stdin")],
            vec![replace()],
            "FILE SOURCE.svg|- [--replace BOOL]",
            "paper.json artwork.svg",
        ),
        "trace-stencil" => (
            vec![project, source("png-or-jpeg-file-or-stdin")],
            vec![
                option("threshold", "integer-0-through-255", false),
                option("dpi", "number-12-through-1200", false),
                replace(),
            ],
            "FILE IMAGE|- [--threshold N] [--dpi N] [--replace BOOL]",
            "paper.json silhouette.png --threshold 128 --dpi 96",
        ),
        "read-stencil" => (vec![project], vec![], "FILE", "paper.json"),
        "move-stencil-contour" => (
            vec![project, id()],
            vec![number("dx"), number("dy")],
            "FILE ID --dx MM --dy MM",
            "paper.json contour-1 --dx 1.25 --dy 0.5",
        ),
        "set-stencil-point" => (
            vec![project, id()],
            vec![
                option("segment", "zero-based-segment-index", true),
                option("point", "zero-based-segment-point-index", true),
                number("x"),
                number("y"),
            ],
            "FILE ID --segment N --point N --x MM --y MM",
            "paper.json contour-1 --segment 2 --point 0 --x 16 --y 11",
        ),
        "remove-stencil-contour" => (
            vec![project, id()],
            vec![],
            "FILE ID",
            "paper.json contour-2",
        ),
        "set-stencil-sheet" => (
            vec![project],
            vec![number("width"), number("height")],
            "FILE --width MM --height MM",
            "paper.json --width 60 --height 40",
        ),
        "export-stencil" => (
            vec![project, argument("output", "new-svg-file-or-stdout", true)],
            vec![],
            "FILE OUTPUT.svg|-",
            "paper.json cuts.svg",
        ),
        _ => return None,
    };
    options.push(option("if-revision", "nonnegative-integer", false));
    Some(
        json!({"verb":verb,"syntax":format!("liris sculpt {verb} {syntax} [--if-revision N]"),
        "arguments":args,"options":options,"examples":[format!("liris sculpt {verb} {example}")],
        "stencil":help()}),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if placement::VERBS.contains(&verb) {
        return placement::run(verb, args);
    }
    if print_proof::VERBS.contains(&verb) {
        return print_proof::run(verb, args);
    }
    if registration::VERBS.contains(&verb) {
        return registration::run(verb, args);
    }
    if production::VERBS.contains(&verb) {
        return production::run(verb, args);
    }
    let count = if matches!(verb, "read-stencil" | "set-stencil-sheet") {
        1
    } else {
        2
    };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Missing stencil arguments or option values. Run liris sculpt describe {verb}"
        ));
    }
    let (args, flags) = args.split_at(count);
    let project = ProjectFile::new(&args[0]);
    let mut revision = None;
    let mut properties = serde_json::Map::new();
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = pair[1].as_str();
        if flag == "--if-revision" && revision.is_none() {
            revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?);
            continue;
        }
        let property = match (verb, flag) {
            ("import-stencil" | "trace-stencil", "--replace") => json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "--replace expects true or false")?
            ),
            ("trace-stencil", "--threshold") => json!(
                value
                    .parse::<u8>()
                    .map_err(|_| "--threshold must be an integer from 0 to 255")?
            ),
            ("trace-stencil", "--dpi")
            | ("move-stencil-contour", "--dx" | "--dy")
            | ("set-stencil-point", "--x" | "--y")
            | ("set-stencil-sheet", "--width" | "--height") => json!(finite_number(value, flag)?),
            ("set-stencil-point", "--segment" | "--point") => json!(
                value
                    .parse::<usize>()
                    .map_err(|_| format!("{flag} needs a zero-based index"))?
            ),
            _ => return Err(format!("Unknown or repeated stencil option {flag}")),
        };
        if properties.insert(flag[2..].into(), property).is_some() {
            return Err(format!("Repeated stencil option {flag}"));
        }
    }
    if matches!(verb, "read-stencil" | "export-stencil") {
        let snapshot = pinned(&project, revision)?;
        if verb == "read-stencil" {
            let mut outline = snapshot.document.read_stencil()?;
            outline["revision"] = json!(snapshot.revision);
            return Ok(Some(outline));
        }
        let output = &args[1];
        if output == "-" {
            return write_binary_stdout(snapshot.document.stencil_svg()?.as_bytes());
        }
        let path = Path::new(output);
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
        {
            return Err("stencil export requires a .svg file or -".into());
        }
        let bytes = snapshot
            .write_stencil_svg(path)
            .map_err(|error| error.to_string())?;
        return Ok(Some(
            json!({"revision":snapshot.revision,"output":output,"bytes":bytes,"unit":"mm"}),
        ));
    }
    let input = matches!(verb, "import-stencil" | "trace-stencil");
    let change = match verb {
        "import-stencil" => {
            let svg =
                String::from_utf8(read_source(&args[1], MAX_STENCIL_SVG_BYTES, "stencil SVG")?)
                    .map_err(|_| "Stencil SVG must be UTF-8")?;
            properties.insert("svg".into(), json!(svg));
            properties.insert("op".into(), json!("import_stencil"));
            Value::Object(properties)
        }
        "trace-stencil" => {
            let bytes = read_source(&args[1], MAX_STENCIL_INPUT_BYTES, "stencil raster")?;
            properties.insert("image_data".into(), json!(STANDARD.encode(bytes)));
            properties.insert("op".into(), json!("trace_stencil"));
            Value::Object(properties)
        }
        _ => {
            let kind = match verb {
                "move-stencil-contour" => "move_contour",
                "set-stencil-point" => "set_contour_point",
                "remove-stencil-contour" => "remove_contour",
                "set-stencil-sheet" => "set_sheet",
                _ => unreachable!("validated stencil edit verb"),
            };
            properties.insert("kind".into(), json!(kind));
            if let Some(id) = args.get(1) {
                properties.insert("id".into(), json!(id));
            }
            json!({"op":"edit_stencil","edit":properties})
        }
    };
    let changes = vec![change];
    let snapshot = if input && revision.is_none() {
        match project.read() {
            Ok(current) => apply(&project, Some(current.revision), changes)?,
            Err(ProjectError::Storage { source, .. }) if source.kind() == ErrorKind::NotFound => {
                let mut document = Document::new(1, 1)?;
                document.edit(&changes)?;
                project
                    .create(document)
                    .map_err(|error| error.to_string())?
            }
            Err(error) => return Err(error.to_string()),
        }
    } else {
        apply(&project, revision, changes)?
    };
    Ok(Some(json!({"revision":snapshot.revision,"action":verb})))
}

fn apply(project: &ProjectFile, revision: Option<u64>, changes: Vec<Value>) -> Result<Snapshot> {
    let batch = EditBatch::try_from(changes).map_err(|error| error.to_string())?;
    project
        .update(revision, ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())
}

fn pinned(project: &ProjectFile, expected: Option<u64>) -> Result<Snapshot> {
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|value| value != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    Ok(snapshot)
}
