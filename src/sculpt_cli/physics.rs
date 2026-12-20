use std::path::Path;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, sculpt_physics::SculptPhysics};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const VERBS: &[&str] = &[
    "read-physics",
    "set-physics",
    "clear-physics",
    "bake-physics",
    "sample-physics",
];

pub(crate) fn run(
    file: &ProjectFile,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Value> {
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let revision = snapshot.revision;
    if verb == "read-physics" && args.is_empty() {
        return Ok(
            json!({"revision":revision,"physics":snapshot.document.sculpt_physics_status()}),
        );
    }
    if let ("sample-physics", [frame]) = (verb, args) {
        let frame = frame
            .parse()
            .map_err(|_| "Expected a zero-based Sculpt physics frame")?;
        let mut sample = snapshot.document.sample_sculpt_physics(frame)?;
        sample["revision"] = json!(revision);
        return Ok(sample);
    }
    let expected = expected.ok_or("Sculpt physics edits require --if-revision")?;
    let edit = match (verb, args) {
        ("set-physics", [source]) => {
            let bytes = if source == "-" {
                crate::data(std::io::stdin().lock())?
            } else {
                source.as_bytes().to_vec()
            };
            let settings: SculptPhysics =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            ProjectEdit::Batch(
                EditBatch::try_from(vec![json!({"op":"sculpt_physics","settings":settings})])
                    .map_err(|error| error.to_string())?,
            )
        }
        ("clear-physics", []) => ProjectEdit::Batch(
            EditBatch::try_from(vec![json!({"op":"sculpt_physics","settings":null})])
                .map_err(|error| error.to_string())?,
        ),
        ("bake-physics", args) => {
            let cancel_path = match args {
                [] => None,
                [flag, path] if flag == "--cancel-file" => Some(Path::new(path)),
                _ => {
                    return Err(
                        "Expected bake-physics PROJECT [--cancel-file PATH] --if-revision N".into(),
                    );
                }
            };
            let bake = snapshot.document.prepare_sculpt_physics(
                |done, total| crate::diagnostic(json!({"completed":done,"total":total})),
                || cancel_path.is_some_and(Path::exists),
            )?;
            if cancel_path.is_some_and(Path::exists) {
                return Err("Sculpt physics bake cancelled".into());
            }
            ProjectEdit::SculptPhysicsBake(Box::new(bake))
        }
        _ => {
            return Err(format!(
                "Invalid Sculpt {verb} arguments. Run liris sculpt {verb} --help"
            ));
        }
    };
    let saved = file
        .update(Some(expected), edit)
        .map_err(|error| error.to_string())?;
    Ok(json!({"revision":saved.revision,"physics":saved.document.sculpt_physics_status()}))
}

pub(crate) fn help() -> Value {
    json!({
        "timing":"Explicit shared timeline, zero-based sampled frames, exclusive end. Frame 0 is the initial state.",
        "rigid_shapes":["sphere","box"],
        "static_colliders":["plane","box"],
        "cloth":"Pin native zero-based vertex indices with optional spring stiffness and damping. Chart seams at identical positions move together.",
        "units":"Meters, seconds and kilograms.",
        "bounds":{"frames":240,"substeps":16,"rigid_objects":32,"cloth_objects":4,"static_colliders":16,"cloth_vertex_frames":100000},
        "example":{"gravity":[0,-9.81,0],"substeps":4,"end_frame":48,"bodies":{
            "ball":{"shape":"sphere","mass":1,"restitution":0.3,"friction":0.2,"initial_velocity":[0,0,0]}
        },"colliders":[{"kind":"plane","id":"ground","normal":[0,1,0],"offset":0}]},
        "bake":"liris sculpt bake-physics PROJECT --if-revision N",
        "sample":"liris sculpt sample-physics PROJECT FRAME",
        "render":"liris sculpt render PROJECT frame.png --frame FRAME"
    })
}
