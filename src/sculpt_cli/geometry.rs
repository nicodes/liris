use std::io::{self, Read};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, SculptRenderOptions,
    sculpt_geometry::{GeometryEdit, GeometryGraph},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const MAX_BODY: usize = 32 * 1024;
pub(crate) const VERBS: &[&str] = &[
    "geometry-template",
    "read-geometry",
    "preview-geometry",
    "edit-geometry",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read { object: Option<String> },
    Preview { edit: GeometryEdit },
    Apply { edit: GeometryEdit },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if verb == "geometry-template" {
        return Some(
            json!({"verb":verb,"syntax":"liris sculpt geometry-template","arguments":[],"options":[],
            "behavior":"Return a reusable typed fluted-vase graph with named geometry parameters.",
            "examples":["liris sculpt geometry-template"],
            "graph":GeometryGraph::fluted_vase()}),
        );
    }
    let (flags, behavior) = match verb {
        "read-geometry" => (
            "[--object ID] [--if-revision N]",
            "Read the selected object's graph, generated and current base identities, bounds and mesh counts.",
        ),
        "preview-geometry" => (
            "--spec JSON|- --if-revision N",
            "Evaluate a checked geometry edit and render a local proof without saving.",
        ),
        "edit-geometry" => (
            "--spec JSON|- --if-revision N",
            "Create, change or detach one object's geometry graph in a single undo entry.",
        ),
        _ => return None,
    };
    let read = verb == "read-geometry";
    let example = if read {
        "liris sculpt read-geometry scene.json".to_owned()
    } else {
        format!(
            r#"liris sculpt {verb} scene.json --if-revision 0 --spec "$(liris sculpt geometry-template | python3 -c 'import json, sys
spec = json.load(sys.stdin)
spec.update(action="create", id="vase", name="Fluted vase")
print(json.dumps(spec))')""#
        )
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT {flags}"),
        "arguments":[argument("project","project-file",true)],
        "options":[option("if-revision","nonnegative-integer",!read),
            if read {option("object","sculpt-object-id",false)} else {option("spec","geometry-edit-json-or-stdin",true)}],
        "behavior":behavior,"actions":["create","parameters","replace_graph","detach"],
        "examples":[example],"example_context":"Preview or create the vase in a new scene.json at revision 0.",
        "edit_examples":[{"action":"create","id":"vase","name":"Fluted vase","graph":GeometryGraph::fluted_vase()},
            {"action":"parameters","object":"vase","expected_asset":"CURRENT_BASE_ASSET","values":{"height":{"type":"length","value":0.3}}}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid geometry arguments. Run liris sculpt describe {verb}");
    if verb == "geometry-template" && args.is_empty() {
        return Ok(Some(json!({"graph":GeometryGraph::fluted_vase()})));
    }
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if verb == "geometry-template" || !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let read = verb == "read-geometry";
    let mut object = None;
    let mut revision = None;
    let mut spec = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--object" if read && object.is_none() => object = Some(pair[1].clone()),
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| invalid())?)
            }
            "--spec" if !read && spec.is_none() => spec = Some(pair[1].as_str()),
            _ => return Err(invalid()),
        }
    }
    let request = if read {
        Request::Read { object }
    } else {
        let input = match spec {
            Some("-") => {
                let mut input = Vec::new();
                io::stdin()
                    .lock()
                    .take(MAX_BODY as u64 + 1)
                    .read_to_end(&mut input)
                    .map_err(|error| error.to_string())?;
                input
            }
            Some(input) => input.as_bytes().to_vec(),
            None => return Err(invalid()),
        };
        if input.len() > MAX_BODY {
            return Err("Geometry input exceeds 32 KiB".into());
        }
        let edit = serde_json::from_slice(&input)
            .map_err(|error| format!("Invalid geometry edit: {error}"))?;
        if verb == "preview-geometry" {
            Request::Preview { edit }
        } else {
            Request::Apply { edit }
        }
    };
    execute(&ProjectFile::new(path), revision, request)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    file: &ProjectFile,
    expected_revision: Option<u64>,
    request: Request,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let mut snapshot = file.read()?;
    let revision = snapshot.revision;
    if expected_revision.is_some_and(|expected| expected != revision) {
        return Err(ProjectError::Conflict {
            current_revision: revision,
        });
    }
    if expected_revision.is_none() && !matches!(&request, Request::Read { .. }) {
        return Err(invalid(
            "Geometry previews and edits require an expected project revision".into(),
        ));
    }
    match request {
        Request::Read { object } => {
            let object = object
                .as_deref()
                .or_else(|| snapshot.document.active_sculpt_object());
            let geometry = object
                .map(|id| snapshot.document.inspect_sculpt_geometry(id))
                .transpose()
                .map_err(invalid)?;
            Ok(
                json!({"revision":revision,"geometry":geometry,"template":GeometryGraph::fluted_vase()}),
            )
        }
        Request::Preview { edit } => {
            let object = edit.object().to_owned();
            snapshot
                .document
                .edit(&[json!({"op":"sculpt_geometry","edit":edit})])
                .map_err(invalid)?;
            let geometry = snapshot
                .document
                .inspect_sculpt_geometry(&object)
                .map_err(invalid)?;
            let style = SculptRenderOptions {
                width: 448,
                height: 320,
                view: "material".into(),
                ..SculptRenderOptions::default()
            };
            let png = snapshot.document.render_mesh_png(&style).map_err(invalid)?;
            let current_revision = file.read()?.revision;
            if revision != current_revision {
                return Err(ProjectError::Conflict { current_revision });
            }
            Ok(json!({"revision":revision,"geometry":geometry,"png":STANDARD.encode(png)}))
        }
        Request::Apply { edit } => {
            let object = edit.object().to_owned();
            let batch = EditBatch::try_from(vec![json!({"op":"sculpt_geometry","edit":edit})])?;
            let saved = file.update(Some(revision), ProjectEdit::Batch(batch))?;
            let geometry = saved
                .document
                .inspect_sculpt_geometry(&object)
                .map_err(invalid)?;
            Ok(json!({"revision":saved.revision,"geometry":geometry}))
        }
    }
}
