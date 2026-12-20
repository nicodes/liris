use std::path::Path;

use serde_json::{Value, json};

use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile,
    sculpt_lighting::{
        LightingEdit, SculptFrameRange, SculptPathOptions, inspect_sculpt_path_sequence,
    },
};

use crate::Result;

pub(crate) const VERBS: &[&str] = &[
    "read-lighting",
    "edit-lighting",
    "set-environment",
    "path-render",
    "path-sequence",
    "inspect-path",
];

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

pub(crate) fn render(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Option<Value>> {
    let snapshot = project.read().map_err(|error| error.to_string())?;
    let revision = expected.ok_or("Sculpt path render and inspection require --if-revision")?;
    if revision != snapshot.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let settings = |source: &str| -> Result<SculptPathOptions> {
        let bytes = if source == "-" {
            crate::data(std::io::stdin().lock())?
        } else {
            source.as_bytes().to_vec()
        };
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())
    };
    match (verb, args) {
        ("path-render", [output, source]) => {
            let options = settings(source)?;
            let progress = |done, total| {
                if done % 64 == 0 || done == total {
                    crate::diagnostic(json!({"rows":done,"total_rows":total}));
                }
            };
            if output == "-" {
                let (png, _) = snapshot
                    .document
                    .render_sculpt_path(&options, progress, || false)?;
                return crate::write_binary_stdout(&png);
            }
            let render =
                snapshot.write_sculpt_path_png(Path::new(output), &options, progress, || false)?;
            Ok(Some(
                json!({"revision":revision,"output":output,"render":render}),
            ))
        }
        ("path-sequence", [directory, start, end, source]) => {
            let options = settings(source)?;
            let range = SculptFrameRange {
                start: start.parse().map_err(|_| "Invalid start frame")?,
                end: end.parse().map_err(|_| "Invalid exclusive end frame")?,
            };
            let report = snapshot.render_sculpt_path_sequence(
                Path::new(directory),
                range,
                &options,
                |done, total| crate::diagnostic(json!({"frames":done,"total_frames":total})),
                || false,
            )?;
            Ok(Some(json!(report)))
        }
        ("inspect-path", [directory]) => {
            let report = inspect_sculpt_path_sequence(Path::new(directory))?;
            if report
                .as_ref()
                .is_some_and(|manifest| manifest.revision != revision)
            {
                return Err("Sculpt path frame range belongs to another revision".into());
            }
            Ok(Some(json!({"revision":revision,"job":report})))
        }
        _ => Err(format!(
            "Invalid Sculpt {verb} arguments. Run liris sculpt {verb} --help"
        )),
    }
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
