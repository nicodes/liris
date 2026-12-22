use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-sketch-arc", "create-sketch-arc"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris sculpt {verb} PROJECT --spec JSON --if-revision N"),
        "arguments":[argument("project","project-file",true)],
        "options":[option("spec","arc-construction-json",true),option("if-revision","nonnegative-integer",true)],
        "examples":[format!(r#"liris sculpt {verb} profile.json --spec '{{"id":"crown","layer":"drawing","construction":{{"kind":"three_points","start":[8,0],"through":[0,8],"end":[-8,0]}}}}' --if-revision 0"#)],
        "construction":{
            "three_points":["start","through","end"],
            "end_radius":["start","end","radius","center_side","direction?"],
            "center_endpoints":["center","start","end","direction?"],
            "center_angles":["center","radius","start_angle","sweep"],
            "center_sweep":["center","start","sweep"],
            "center_chord":["center","start","chord","direction?"],
            "ends_sweep":["start","end","sweep"],
            "ends_tangent":["start","end","tangent"]
        },
        "coordinates":"Points, radii and chord lengths use the saved sketch unit. Angles use degrees in mathematical XY. Positive sweeps turn counterclockwise; negative sweeps turn clockwise. The tangency angle is the forward direction at the requested start. Chord construction takes the minor arc.",
        "choices":"Direction defaults to counterclockwise and can be clockwise. Center side is left or right as seen from the start looking toward the end. The semicircle has one center regardless of side.",
        "review":"Preview reports requested endpoint order in sketch units and canonical counterclockwise geometry and bounds in mm. Create saves an ordinary editable arc in one Undo. Coincident, inconsistent, ill-conditioned and out-of-range geometry is refused. Endpoints must remain at least 0.000001 mm apart after solving and the canonical sweep must be distinguishable from zero and a full turn in DXF."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, spec_flag, spec, revision_flag, revision] = args else {
        return Err("Supply PROJECT --spec JSON --if-revision N".into());
    };
    if spec_flag != "--spec" || revision_flag != "--if-revision" || spec.len() > 4096 {
        return Err("Supply PROJECT --spec JSON (up to 4096 bytes) --if-revision N".into());
    }
    let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(file);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let request: Value =
        serde_json::from_str(spec).map_err(|error| format!("Invalid arc request: {error}"))?;
    let change = json!({"op":"edit_sketch","edit":{"action":"construct_arc","request":request}});
    let mut plan = snapshot.document.preview_edit(change.clone())?;
    let revision = if verb == VERBS[1] {
        let batch = EditBatch::try_from(vec![change]).map_err(|error| error.to_string())?;
        project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    } else {
        revision
    };
    plan["revision"] = json!(revision);
    Ok(Some(plan))
}
