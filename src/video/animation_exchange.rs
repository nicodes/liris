use std::{
    fs,
    io::{self, Read},
    path::Path,
};

use liris::{ANIMATION_IMPORT_MAX_BYTES, AnimationImport, AnimationImportFormat, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-animation", "import-animation"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let options = [option("format", "aep|aepx|lottie", false)];
    let (arguments, syntax, options, example) = match verb {
        "read-animation" => (
            vec![argument("source", "animation-file-or-stdin", true)],
            "SOURCE|- [--format aep|aepx|lottie]",
            options.to_vec(),
            "scene.aep",
        ),
        "import-animation" => (
            vec![
                argument("project", "new-project-file", true),
                argument("source", "animation-file-or-stdin", true),
            ],
            "PROJECT SOURCE|- [--format aep|aepx|lottie] [--composition ID] [--allow-loss]",
            [
                options.to_vec(),
                vec![
                    option("composition", "composition-id", false),
                    option("allow-loss", "switch", false),
                ],
            ]
            .concat(),
            "scene.json scene.aepx --composition 28",
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} {syntax}"),
        "arguments":arguments,"options":options,"examples":[format!("liris video {verb} {example}")],
        "scope":"Inspect composition IDs and conversion losses, then create a new native Video project. Explicit loss approval applies to the selected composition.",
        "supported":{
            "aep_aepx":"Big-endian RIFX Egg! AEP and AfterEffectsProject AEPX chunk XML. Reads 2D normal-blend solid layers, order, names, frame spans, static anchor/scale/rotation, and whole-frame linear or paired hold position and opacity keys.",
            "lottie":"Bodymovin JSON solids, rectangles, ellipses, compound Bezier paths with static flat paint, whole-frame transform/opacity keys, static null parent transforms, and inline PNG layers with editable spans. Static parent transforms are baked into each dependent layer."
        },
        "limitations":[
            "AEP/AEPX import does not implement footage, nested compositions, non-solid layers, effects, masks, time remapping, camera, lighting or expressions.",
            "Lottie import does not implement dotLottie archives, linked media, nested compositions, text, expressions, curved spatial motion, animated anchors or shape paths, gradients, masks, or effects.",
            "Embedded Lottie PNGs reopen as raster layers. Original source geometry is available from vector JSON when supported."
        ],
        "maximum_input_bytes":ANIMATION_IMPORT_MAX_BYTES,
        "format_detection":"Local .aep, .aepx and .json extensions are detected. Standard input requires --format.",
        "assets":"No source-supplied local path or URL is opened."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (project, source, mut flags) = match (verb, args) {
        ("read-animation", [source, flags @ ..]) => (None, source, flags),
        ("import-animation", [project, source, flags @ ..]) => {
            (Some(ProjectFile::new(project)), source, flags)
        }
        _ => {
            return Err(
                "Expected an animation source and, for import, a new project destination".into(),
            );
        }
    };
    if let Some(project) = &project {
        project
            .check_new_destination()
            .map_err(|error| error.to_string())?;
    }
    let mut format: Option<AnimationImportFormat> = None;
    let mut composition = None;
    let mut allow_loss = false;
    while let Some((flag, rest)) = flags.split_first() {
        match (flag.as_str(), rest) {
            ("--format", [value, tail @ ..]) if format.is_none() => {
                format = Some(value.parse()?);
                flags = tail;
            }
            ("--composition", [value, tail @ ..]) if project.is_some() && composition.is_none() => {
                composition = Some(value.as_str());
                flags = tail;
            }
            ("--allow-loss", tail) if project.is_some() && !allow_loss => {
                allow_loss = true;
                flags = tail;
            }
            _ => {
                return Err(format!(
                    "Unexpected, duplicate or incomplete animation option {flag}"
                ));
            }
        }
    }
    let format = format.map_or_else(|| guess(source), Ok)?;
    let input = AnimationImport::read(&read(source)?, format)?;
    if let Some(project) = project {
        let (document, mut summary) = input.document(composition, allow_loss)?;
        let saved = project
            .create(document)
            .map_err(|error| error.to_string())?;
        summary["revision"] = json!(saved.revision);
        return Ok(Some(summary));
    }
    Ok(Some(input.report()))
}

fn guess(path: &str) -> Result<AnimationImportFormat> {
    match Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("aep") => Ok(AnimationImportFormat::Aep),
        Some("aepx") => Ok(AnimationImportFormat::Aepx),
        Some("json") => Ok(AnimationImportFormat::Lottie),
        _ => Err("Provide --format aep|aepx|lottie for this animation input".into()),
    }
}

fn read(path: &str) -> Result<Vec<u8>> {
    let input: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin().lock())
    } else {
        let metadata =
            fs::symlink_metadata(path).map_err(|error| format!("Cannot read {path}: {error}"))?;
        if !metadata.is_file() || metadata.len() > ANIMATION_IMPORT_MAX_BYTES as u64 {
            return Err(
                "Animation input requires a bounded regular file without a symbolic link".into(),
            );
        }
        Box::new(fs::File::open(path).map_err(|error| format!("Cannot read {path}: {error}"))?)
    };
    let mut bytes = Vec::new();
    input
        .take(ANIMATION_IMPORT_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > ANIMATION_IMPORT_MAX_BYTES {
        return Err("Animation exceeds the input byte limit".into());
    }
    Ok(bytes)
}
