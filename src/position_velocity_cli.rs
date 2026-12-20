use liris::{
    EditBatch, MAX_POSITION_SPEED, MIN_VELOCITY_INFLUENCE, PositionVelocity, PositionVelocityPlan,
    ProjectEdit, ProjectError, ProjectFile,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-position-velocity", "apply-position-velocity"];
pub(crate) const MAX_REQUEST: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) revision: u64,
    pub(crate) edit: PositionVelocity,
}

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let edit = json!({"id":"marker","property":"x","from":2,"to":10,
        "outgoing":{"speed":115,"influence":61},"incoming":{"speed":-112,"influence":42}});
    let syntax = format!("liris {workspace} {verb} PROJECT EDIT_JSON --if-revision N");
    Some(json!({
        "verb":verb,"syntax":syntax,"requires_revision":true,
        "arguments":[argument("project","project-file",true),argument("edit","position-velocity-json",true)],
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris {workspace} {verb} cut.json '{edit}' --if-revision 3")],
        "scope":"One top-level picture layer, one X or Y position channel, two adjacent keys on the project timeline. Omit the to field to use the next key on the same channel. Positions and velocities are layer properties before subsequent transforms.",
        "limits":{"speed_px_per_second":MAX_POSITION_SPEED,"minimum_influence_percent":MIN_VELOCITY_INFLUENCE,"maximum_influence_percent":100},
        "behavior":"Preview shows the old curve, proposed curve and sampled positions. Apply saves the proposed outgoing easing on the start key only. It replaces a Hold on that channel. Negative speed travels toward decreasing coordinates. Controller children, depth, expressions and overlapping motion paths are unsupported. Overshoots must fit the existing bounded easing representation.",
        "edit_example":edit,
    }))
}

pub(crate) fn review(
    project: &ProjectFile,
    request: Request,
    apply: bool,
) -> std::result::Result<(u64, PositionVelocityPlan), ProjectError> {
    let snapshot = project.read()?;
    if snapshot.revision != request.revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    let plan = snapshot
        .document
        .preview_position_velocity(&request.edit)
        .map_err(ProjectError::InvalidEdit)?;
    let revision = if apply {
        project
            .update(
                Some(snapshot.revision),
                ProjectEdit::Batch(EditBatch::try_from(vec![plan.change()])?),
            )?
            .revision
    } else {
        snapshot.revision
    };
    Ok((revision, plan))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, input, guard, revision] = args else {
        return Err("Expected PROJECT EDIT_JSON --if-revision N.".into());
    };
    if guard != "--if-revision" || input.len() > MAX_REQUEST {
        return Err("Provide a bounded velocity edit and --if-revision.".into());
    }
    let request = Request {
        revision: revision.parse::<u64>().map_err(|_| "Invalid revision.")?,
        edit: serde_json::from_str(input)
            .map_err(|err| format!("Invalid position velocity: {err}"))?,
    };
    let (revision, plan) = review(
        &ProjectFile::new(path),
        request,
        verb == "apply-position-velocity",
    )
    .map_err(|err| err.to_string())?;
    Ok(Some(json!({"action":verb,"revision":revision,"plan":plan})))
}
