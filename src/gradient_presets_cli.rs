use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    GRADIENT_PRESET_MAX_BYTES, GradientPresetEdit, ProjectEdit, ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::Result;

const COMMANDS: &[(&str, &str, &str)] = &[
    ("gradient-presets", "", ""),
    (
        "save-gradient-preset",
        "ID (--from LAYER | --paint JSON) [--name NAME] [--replace true]",
        "sunrise --from @selection --name Sunrise",
    ),
    (
        "apply-gradient-preset",
        "ID [LAYER ...]",
        "sunrise @selection",
    ),
    ("remove-gradient-preset", "ID", "sunrise"),
    ("export-gradient-presets", "OUTPUT.json|-", "presets.json"),
    (
        "import-gradient-presets",
        "INPUT.json|- [--replace true]",
        "presets.json",
    ),
];

pub(crate) fn verbs() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|entry| entry.0)
}

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let (_, usage, example) = COMMANDS.iter().find(|entry| entry.0 == verb)?;
    let mut arguments = vec![crate::argument("project", "project-file", true)];
    match verb {
        "save-gradient-preset" | "remove-gradient-preset" | "apply-gradient-preset" => {
            arguments.push(crate::argument("id", "gradient-preset-id", true));
            if verb == "apply-gradient-preset" {
                arguments.push(json!({
                    "name":"layers", "type":"layer-id", "required":false,
                    "variadic":true, "default":["@selection"]
                }));
            }
        }
        "export-gradient-presets" => {
            arguments.push(crate::argument("output", "json-file-or-stdout", true));
        }
        "import-gradient-presets" => {
            arguments.push(crate::argument("input", "json-file-or-stdin", true));
        }
        _ => {}
    }
    let space = if usage.is_empty() { "" } else { " " };
    let mut options = vec![crate::option("if-revision", "nonnegative-integer", true)];
    if verb == "save-gradient-preset" {
        options.extend([
            crate::option("from", "layer-id", false),
            crate::option("paint", "JSON", false),
            crate::option("name", "string", false),
        ]);
    }
    if matches!(verb, "save-gradient-preset" | "import-gradient-presets") {
        options.push(crate::option("replace", "boolean", false));
    }
    Some(json!({
        "verb":verb, "syntax":format!("liris {workspace} {verb} PROJECT{space}{usage} --if-revision N"),
        "examples":[format!("liris {workspace} {verb} drawing.json{space}{example} --if-revision 1")],
        "arguments":arguments, "options":options,
        "paint":{"kind":"linear","stops":[{"offset":0,"color":"#203060"},{"offset":1,"color":"#d59032","opacity":0.65}],"spread":"reflect","repeats":2},
        "scope":"Store reusable gradient fills in the project. Applying copies editable stops and retains same-type placement. A different paint type fits the target. Transfer a versioned JSON collection between projects. Existing IDs require explicit replacement.",
        "limits":{"presets":liris::MAX_GRADIENT_PRESETS,"import_bytes":GRADIENT_PRESET_MAX_BYTES}
    }))
}

pub(crate) fn run(verb: &str, project: &ProjectFile, input: &[String]) -> Result<Option<Value>> {
    let option_start = input
        .iter()
        .position(|s| s.starts_with("--"))
        .unwrap_or(input.len());
    let (args, flags) = input.split_at(option_start);
    let mut pairs = flags.chunks_exact(2);
    let mut flags = BTreeMap::new();
    for pair in &mut pairs {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("repeated gradient preset option {:?}", pair[0]));
        }
    }
    if !pairs.remainder().is_empty() {
        return Err("gradient preset options require values".into());
    }
    let revision = flags
        .remove("--if-revision")
        .ok_or("specify --if-revision")?
        .parse::<u64>()
        .map_err(|_| "invalid gradient preset revision")?;

    if matches!(verb, "gradient-presets" | "export-gradient-presets") {
        if !flags.is_empty() {
            return Err("unexpected gradient preset read option".into());
        }
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        return match (verb, args) {
            ("gradient-presets", []) => {
                let mut response = snapshot.document.gradient_presets();
                response["revision"] = json!(revision);
                Ok(Some(response))
            }
            ("export-gradient-presets", [output]) if output == "-" => {
                crate::write_binary_stdout(&snapshot.document.export_gradient_presets()?)
            }
            ("export-gradient-presets", [output]) => {
                let bytes = snapshot
                    .write_gradient_presets(Path::new(output))
                    .map_err(|error| error.to_string())?;
                Ok(Some(
                    json!({"revision":revision,"bytes":bytes,"output":output}),
                ))
            }
            _ => Err("provide the gradient preset output file or - for stdout".into()),
        };
    }

    let mut replace = || {
        flags
            .remove("--replace")
            .map(|value| value.parse::<bool>())
            .transpose()
            .map(|value| value.unwrap_or(false))
            .map_err(|_| "expect true or false for --replace")
    };
    let edit = match (verb, args) {
        ("save-gradient-preset", [id]) => json!({"action":"save","id":id, "replace":replace()?,
            "name":flags.remove("--name"),"source":flags.remove("--from"),
            "paint":flags.remove("--paint").map(serde_json::from_str::<Value>).transpose().map_err(|error| error.to_string())?}),
        ("apply-gradient-preset", [id, targets @ ..]) => {
            let mut targets: Vec<_> = targets.iter().map(String::as_str).collect();
            if targets.is_empty() {
                targets.push("@selection");
            }
            json!({"action":"apply","id":id,"targets":targets})
        }
        ("remove-gradient-preset", [id]) => json!({"action":"remove","id":id}),
        ("import-gradient-presets", [source]) => {
            json!({"action":"import","bundle":read_bundle(source)?,"replace":replace()?})
        }
        _ => return Err("invalid gradient preset arguments; see the command description".into()),
    };
    if !flags.is_empty() {
        return Err("unexpected gradient preset edit option".into());
    }
    let edit: GradientPresetEdit =
        serde_json::from_value(edit).map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::GradientPreset(edit))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"revision":saved.revision,"action":verb})))
}

fn read_bundle(source: &str) -> Result<Value> {
    let input: Box<dyn Read> = if source == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(File::open(source).map_err(|error| error.to_string())?)
    };
    let mut bytes = Vec::new();
    input
        .take(GRADIENT_PRESET_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > GRADIENT_PRESET_MAX_BYTES {
        return Err("gradient preset bundle exceeds 512 KiB".into());
    }
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}
