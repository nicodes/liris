use serde_json::{Value, json};

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile, sculpt_lighting::LightingEdit};

use crate::Result;

pub(crate) const VERBS: &[&str] = &["read-lighting", "edit-lighting", "set-environment"];

pub(crate) fn run(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Value> {
    if verb == "read-lighting" {
        if !args.is_empty() {
            return Err("Expected liris sculpt read-lighting PROJECT".into());
        }
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if expected.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        return Ok(
            json!({"revision":snapshot.revision,"setups":snapshot.document.sculpt_lighting()}),
        );
    }
    let revision = expected.ok_or("Sculpt lighting edits require --if-revision")?;
    let edit = match (verb, args) {
        ("edit-lighting", [source]) => {
            let input = if source == "-" {
                crate::data(std::io::stdin().lock())?
            } else {
                source.as_bytes().to_vec()
            };
            let edit: LightingEdit =
                serde_json::from_slice(&input).map_err(|error| error.to_string())?;
            let batch = EditBatch::try_from(vec![json!({"op":"sculpt_lighting","edit":edit})])
                .map_err(|error| error.to_string())?;
            ProjectEdit::Batch(batch)
        }
        ("set-environment", [setup, source]) => {
            let png = crate::photo::read_png(source)?;
            ProjectEdit::set_sculpt_environment(setup, &png).map_err(|error| error.to_string())?
        }
        _ => {
            return Err(format!(
                "Invalid Sculpt {verb} arguments. Run liris sculpt {verb} --help"
            ));
        }
    };
    let saved = project
        .update(Some(revision), edit)
        .map_err(|error| error.to_string())?;
    Ok(json!({"revision":saved.revision,"action":verb,"setups":saved.document.sculpt_lighting()}))
}

pub(crate) fn help() -> Value {
    json!({
        "operations":["create","rename","remove","set_lamp","remove_lamp","set_environment","clear_environment"],
        "lamp_sources":["point","directional","spot"],
        "environment":{"format":"2:1 equirectangular PNG","max_width":2048},
        "example":{"operations":[
            {"action":"create","id":"key","name":"Warm key"},
            {"action":"set_lamp","setup":"key","lamp":{"id":"main","name":"Main","source":{"kind":"spot","position":[2,4,3],"target":[0,0,0],"cone_degrees":45},"color":[1,0.8,0.6],"intensity":24,"shadows":true}}
        ]},
        "preview":"liris sculpt render PROJECT preview.png --view material --lighting key",
        "studio":"POST [PROJECT_PREFIX]/apply with a sculpt_lighting change and revision"
    })
}
