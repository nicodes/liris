use std::collections::BTreeMap;

use liris::{EditBatch, MATERIAL_BRANCH_MAX_BYTES, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &[
    "export-material-branch",
    "preview-paste-material-branch",
    "paste-material-branch",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let export = verb == VERBS[0];
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut flags = vec![option("if-revision", "nonnegative-integer", true)];
    let (extra, example) = if export {
        flags.push(option("node", "repeatable-material-node-id", true));
        (
            "--node ID [--node ID ...]",
            "source.json --node roughness --node normal --if-revision 1 > branch.json",
        )
    } else {
        arguments.push(argument("branch", "version-1-branch-file-or-stdin", true));
        flags.extend([
            option("mode", "internal|detached", false),
            option("offset", "integer-X,Y", false),
            option("id", "repeatable-SOURCE=NEW", false),
            option("bind", "repeatable-FOREIGN=DESTINATION", false),
        ]);
        (
            "BRANCH.json|- [--mode internal|detached] [--offset X,Y] [--id SOURCE=NEW] [--bind FOREIGN=DESTINATION]",
            "target.json branch.json --mode internal --offset 40,40 --bind gradient=gradient --if-revision 0",
        )
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT {extra} --if-revision N"),
        "arguments":arguments,"options":flags,"examples":[format!("liris sculpt {verb} {example}")],
        "scope":"Exchange selected editable procedural nodes as version 1 JSON. Retains full node settings, effective exposed values, bypass state and relative node positions. No bitmap assets, exposed control definitions, comments, presets, graph settings or output assignments are carried.",
        "behavior":"Internal mode keeps wires within the branch. Every foreign input stays disconnected unless explicitly bound to a compatible existing destination node. Detached mode omits all copied wires. Preview lists ID remaps, positions, kept and omitted wires, unresolved inputs, and the destination output bindings. A bypass that cannot operate with the reviewed inputs blocks paste.",
        "seed":"The destination retains its own procedural seed. A transplanted noise or random node may give different pixels, even with matching node settings.",
        "limits":{"nodes":64,"wires":128,"input_bytes":MATERIAL_BRANCH_MAX_BYTES,"max_absolute_offset":8192},
        "exports":"Branch JSON is written to stdout. Edits require one revision-guarded transaction and support one Undo."
    }))
}

fn pair(value: &str, description: &str) -> Result<(String, String)> {
    let (left, right) = value
        .split_once('=')
        .ok_or_else(|| format!("Supply {description}"))?;
    if left.is_empty() || right.is_empty() || right.contains('=') {
        return Err(format!("Supply {description}"));
    }
    Ok((left.into(), right.into()))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, args @ ..] = args else {
        return Err("Supply a material project".into());
    };
    let export = verb == VERBS[0];
    let (input, args) = if export {
        (None, args)
    } else {
        let [input, rest @ ..] = args else {
            return Err("Supply a branch JSON file or stdin".into());
        };
        (Some(input), rest)
    };
    let (mut revision, mut mode, mut offset) = (None, None, None);
    let (mut ids, mut bindings) = (BTreeMap::new(), BTreeMap::new());
    let mut selected = Vec::new();
    for args in args.chunks(2) {
        match args {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [flag, value] if flag == "--node" && export && selected.len() < 64 => {
                selected.push(value.clone())
            }
            [flag, value] if flag == "--mode" && !export && mode.is_none() => {
                mode = Some(match value.as_str() {
                    "internal" | "detached" => value.as_str(),
                    _ => return Err("Use --mode internal or detached".into()),
                })
            }
            [flag, value] if flag == "--offset" && !export && offset.is_none() => {
                let (x, y) = value
                    .split_once(',')
                    .ok_or("Provide integer --offset X,Y")?;
                let coordinate = |text: &str| {
                    text.parse::<i32>()
                        .map_err(|_| "Provide integer --offset X,Y")
                };
                offset = Some([coordinate(x)?, coordinate(y)?]);
            }
            [flag, value] if flag == "--id" && !export && ids.len() < 64 => {
                let (source, target) = pair(value, "--id SOURCE=NEW")?;
                if ids.insert(source, target).is_some() {
                    return Err("Duplicate source in --id overrides".into());
                }
            }
            [flag, value] if flag == "--bind" && !export && bindings.len() < 128 => {
                let (source, target) = pair(value, "--bind FOREIGN=DESTINATION")?;
                if bindings.insert(source, target).is_some() {
                    return Err("Duplicate dependency in --bind inputs".into());
                }
            }
            _ => return Err("Unexpected, repeated or over-limit material transfer option".into()),
        }
    }
    let revision = revision.ok_or("Material transfer requires --if-revision")?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if export {
        return snapshot
            .document
            .export_material_branch(&selected)
            .map(Some);
    }
    let source = input.expect("required file");
    if source != "-" && !std::path::Path::new(source).is_file() {
        return Err("Provide a regular material branch file or - for standard input".into());
    }
    let data = read_source(source, MATERIAL_BRANCH_MAX_BYTES, "material branch")?;
    let text = String::from_utf8(data).map_err(|_| "Material branch JSON must be UTF-8")?;
    let change = json!({"op":"edit_material","edit":{"action":"paste_branch","edit":{
        "branch_json":text,"mode":mode.unwrap_or("internal"),"offset":offset.unwrap_or([40,40]),
        "ids":ids,"bindings":bindings,
    }}});
    let mut review = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == VERBS[2] {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    review["revision"] = json!(revision);
    Ok(Some(review))
}
