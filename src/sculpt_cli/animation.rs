use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, sculpt_animation::SculptAnimationEdit,
};
use serde_json::{Value, json};

use crate::Result;

pub(crate) const VERBS: &[&str] = &["read-animation", "edit-animation", "sample-animation"];

pub(crate) fn run(
    project: &ProjectFile,
    verb: &str,
    args: &[String],
    expected: Option<u64>,
) -> Result<Value> {
    if let ("edit-animation", [source]) = (verb, args) {
        let revision = expected.ok_or("Sculpt animation edits require --if-revision")?;
        let bytes = if source == "-" {
            crate::data(std::io::stdin().lock())?
        } else {
            source.as_bytes().to_vec()
        };
        let edit: SculptAnimationEdit =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        let batch = EditBatch::try_from(vec![json!({"op":"sculpt_animation","edit":edit})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        return Ok(
            json!({"revision":saved.revision,"animation":saved.document.sculpt_animation(),"clock":saved.document.timeline_clock()}),
        );
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    match (verb, args) {
        ("read-animation", []) => Ok(
            json!({"revision":snapshot.revision,"animation":snapshot.document.sculpt_animation(),"clock":snapshot.document.timeline_clock()}),
        ),
        ("sample-animation", [input]) => {
            let frame = input
                .parse()
                .map_err(|_| "Expected a zero-based Sculpt frame")?;
            let mut sample = snapshot.document.sample_sculpt_animation(frame)?;
            sample["revision"] = json!(snapshot.revision);
            Ok(sample)
        }
        _ => Err(format!(
            "Invalid Sculpt {verb} arguments. Run liris sculpt {verb} --help"
        )),
    }
}

pub(crate) fn help() -> Value {
    use std::f64::consts::FRAC_1_SQRT_2;

    json!({
        "clock":"Use sculpt set-timeline and zero-based frames.",
        "pose":{"translation":"meters","rotation_xyzw":"finite quaternion","scale":"positive per-axis multiplier"},
        "interpolation":{"linear":"Linear translation and scale, shortest-path quaternion rotation.","hold":"Hold this pose to the next key."},
        "example":{"operations":[{"action":"set_object_key","object":"arm","key":{
            "frame":24,"pose":{"translation":[1,0,0],"rotation_xyzw":[0,0,FRAC_1_SQRT_2,FRAC_1_SQRT_2],"scale":[1,1,1]}}}]},
        "bone_example":{"operations":[{"action":"set_bone_key","object":"arm","bone":"lower","key":{
            "frame":24,"interpolation":"linear","pose":{"translation":[0,0,0],"rotation_xyzw":[0,0,FRAC_1_SQRT_2,FRAC_1_SQRT_2],"scale":[1,1,1]}}}]},
        "sample":"liris sculpt sample-animation PROJECT 12",
        "render":"liris sculpt render PROJECT preview.png --frame 12",
        "sequence":"liris sculpt path-sequence PROJECT frames 0 24 - --if-revision 3"
    })
}
