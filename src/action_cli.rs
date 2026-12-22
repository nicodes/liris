use crate::{Result, argument, option};
use liris::{ACTION_MAX_BYTES, ActionRecipe, ProjectFile};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
};

pub(crate) const VERBS: &[&str] = &[
    "capture-action",
    "author-action",
    "inspect-action",
    "preview-action",
    "replay-action",
];

pub(crate) fn describe(namespace: &str, verb: &str) -> Option<Value> {
    let (syntax, example, positions, mut options, behavior) = match verb {
        "capture-action" => (
            "FILE BATCH --name NAME --if-revision N",
            "drawing.json batch.json --name 'Proof marks' --if-revision 4 > action.json",
            vec![
                argument("file", "project-file", true),
                argument("batch", "json-file-or-stdin", true),
            ],
            vec![
                option("name", "text", true),
                option("if-revision", "nonnegative-integer", true),
            ],
            "Commits an eligible edit batch and writes the portable recipe to stdout after the edit succeeds.",
        ),
        "author-action" => (
            "--spec JSON",
            r#"--spec '{"version":2,"name":"Proof mark","steps":[{"target":"mark","enabled":true,"edit":{"kind":"move","dx":12,"dy":4}}]}' > action.json"#,
            vec![],
            vec![option("spec", "artwork-recipe-json", true)],
            "Validates an inert typed version-two recipe and writes portable JSON to stdout. Edit the name, target roles, step order, enabled switches and typed values in the specification.",
        ),
        "inspect-action" => (
            "RECIPE",
            "action.json",
            vec![argument("recipe", "json-file-or-stdin", true)],
            vec![],
            "Checks structure and lists required targets, generated outputs, and operations without opening a project.",
        ),
        "preview-action" | "replay-action" => (
            "FILE RECIPE [--map JSON] --if-revision N",
            r#"drawing.json action.json --map '{"subject":"mark"}' --if-revision 4"#,
            vec![
                argument("file", "project-file", true),
                argument("recipe", "json-file-or-stdin", true),
            ],
            vec![
                option("map", "target-map-json", false),
                option("if-revision", "nonnegative-integer", true),
            ],
            if verb == "preview-action" {
                "Resolves actual layer IDs and validates on a throwaway project copy."
            } else {
                "Applies the validated recipe in one undoable guarded edit and reports the actual layer IDs."
            },
        ),
        _ => return None,
    };
    let syntax = if verb == "preview-action" {
        options.push(option("proof-output", "new-png-path", false));
        options.push(option("board", "artboard-id", false));
        format!("{syntax} [--proof-output PNG [--board ID]]")
    } else {
        syntax.to_owned()
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris {namespace} {verb} {syntax}"),
        "examples":[format!("liris {namespace} {verb} {example}")],"arguments":positions,"options":options,
        "behavior":behavior,
        "operations":["create rectangle/ellipse/path","duplicate","move","move_point","set","reorder"],
        "artwork_v2":"Named explicit target roles with enabled steps. Each edit uses kind move (dx and dy), opacity (value), fill or stroke (color). Map enabled target roles to distinct editable static vector layers. Rendered proof is available for version two. No external files are read by steps.",
        "limit_bytes":ACTION_MAX_BYTES
    }))
}

fn read_source(source: &str) -> Result<Vec<u8>> {
    let reader: Box<dyn Read> = if source == "-" {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| error.to_string())?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err("action input must be a regular file or stdin".into());
        }
        Box::new(file)
    };
    let mut bytes = Vec::new();
    reader
        .take(ACTION_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > ACTION_MAX_BYTES {
        return Err("action input exceeds 256 KiB".into());
    }
    Ok(bytes)
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    if verb == "author-action" {
        let [flag, spec] = input else {
            return Err("Provide --spec JSON for a version-two artwork recipe".into());
        };
        if flag != "--spec" {
            return Err("Provide --spec JSON for a version-two artwork recipe".into());
        }
        let recipe = ActionRecipe::read(spec.as_bytes()).map_err(|error| error.to_string())?;
        if !recipe.is_artwork() {
            return Err("author-action requires version 2".into());
        }
        let bytes = serde_json::to_vec(&recipe).map_err(|error| error.to_string())?;
        return crate::write_binary_stdout(&bytes);
    }
    if verb == "inspect-action" {
        let [source] = input else {
            return Err("expected one action recipe".into());
        };
        let recipe =
            ActionRecipe::read(&read_source(source)?).map_err(|error| error.to_string())?;
        return Ok(Some(json!(
            recipe.info().map_err(|error| error.to_string())?
        )));
    }
    let [path, source, options @ ..] = input else {
        return Err("expected a project and action input".into());
    };
    if !options.len().is_multiple_of(2) {
        return Err("action options require values".into());
    }
    let mut flags = BTreeMap::new();
    for option in options.chunks_exact(2) {
        if flags
            .insert(option[0].as_str(), option[1].as_str())
            .is_some()
        {
            return Err(format!("duplicate option {}", option[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("actions require --if-revision N")?;
    let project = ProjectFile::new(path);
    if verb == "capture-action" {
        let name = flags
            .remove("--name")
            .ok_or("capture-action requires --name")?;
        if !flags.is_empty() {
            return Err("unexpected capture option".into());
        }
        let changes =
            serde_json::from_slice(&read_source(source)?).map_err(|error| error.to_string())?;
        let captured = project
            .capture_action(revision, name, changes)
            .map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec(&captured.recipe).map_err(|error| error.to_string())?;
        return crate::write_binary_stdout(&bytes).map_err(|error| {
            format!(
                "Edit saved at revision {}. Recipe output failed: {error}",
                captured.revision
            )
        });
    }
    let targets = flags
        .remove("--map")
        .map(serde_json::from_str)
        .transpose()
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    let proof = flags.remove("--proof-output");
    let board = flags.remove("--board");
    if (verb != "preview-action" && proof.is_some()) || (proof.is_none() && board.is_some()) {
        return Err("--proof-output and optional --board are only for preview-action".into());
    }
    if !flags.is_empty() {
        return Err("unexpected action replay option".into());
    }
    let recipe = ActionRecipe::read(&read_source(source)?).map_err(|error| error.to_string())?;
    if let Some(proof) = proof {
        let path = std::path::Path::new(proof);
        if !path
            .extension()
            .and_then(|part| part.to_str())
            .is_some_and(|part| part.eq_ignore_ascii_case("png"))
        {
            return Err("Choose a new .png proof destination".into());
        }
        let (review, _, after) = project
            .preview_artwork_action(revision, &recipe, &targets, board)
            .map_err(|error| error.to_string())?;
        liris::write_photo_action_preview(path, &after).map_err(|error| error.to_string())?;
        return Ok(Some(json!(review)));
    }
    let outcome = if verb == "preview-action" {
        project.preview_action(revision, &recipe, &targets)
    } else {
        project.replay_action(revision, &recipe, &targets)
    };
    Ok(Some(json!(outcome.map_err(|error| error.to_string())?)))
}
