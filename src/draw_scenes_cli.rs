use liris::{EditBatch, MAX_DRAW_SCENES, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-scenes", "seek-scene", "edit-draw-scene"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option(
        "if-revision",
        "nonnegative-integer",
        verb == "edit-draw-scene",
    )];
    let (syntax, example, behavior) = match verb {
        "read-scenes" => (
            "PROJECT [--if-revision N]",
            "story.json --if-revision 4",
            "List scenes with their half-open global frame ranges, scene-only duration and retained global clock.",
        ),
        "seek-scene" => {
            arguments.push(argument("scene", "scene-id", true));
            options.push(option("step", "previous|next", false));
            (
                "PROJECT SCENE [--step previous|next] [--if-revision N]",
                "story.json intro --step next --if-revision 4",
                "Compute the saved frame for this scene or its adjacent scene without saving. Adjacent seeks at either edge stay at that edge.",
            )
        }
        "edit-draw-scene" => {
            arguments.push(argument("edit", "scene-edit-json-or-stdin", true));
            (
                "PROJECT EDIT_JSON|- --if-revision N",
                r#"story.json '{"action":"create","id":"intro","name":"Intro","frames":12}' --if-revision 0"#,
                "Create, rename, resize, duplicate, reorder, delete or apply scoped artwork edits. Reorder indices and local keyframes are zero-based. Scene retiming does not ripple global layers or audio.",
            )
        }
        _ => return None,
    };
    let mut help = json!({"verb":verb,"syntax":syntax,"arguments":arguments,"options":options,
        "behavior":behavior,"examples":[format!("liris draw {verb} {example}")],
        "scene_limit":MAX_DRAW_SCENES});
    if verb == "edit-draw-scene" {
        help["scene_edits"] = json!([
            {"action":"create","id":"intro","name":"Intro","frames":12},
            {"action":"rename","id":"intro","name":"Opening"},
            {"action":"resize","id":"intro","frames":18},
            {"action":"duplicate","id":"intro","into":"outro","name":"Closing"},
            {"action":"reorder","id":"outro","index":0},
            {"action":"delete","id":"outro"},
            {"action":"edit","id":"intro","changes":[{"op":"create","kind":"rectangle","id":"plate","x":0,"y":0,"width":48,"height":36,"fill":"#305B65"}]},
        ]);
        help["batch_example"] = json!([{"op":"edit_draw_scene","edit":{"action":"create","id":"intro","name":"Intro","frames":12}}]);
    }
    Some(help)
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let positional = if verb == "read-scenes" { 1 } else { 2 };
    if input.len() < positional {
        return Err(format!(
            "Expected liris draw {verb} {}",
            describe(verb).unwrap()["syntax"].as_str().unwrap()
        ));
    }
    let mut options = input[positional..].chunks_exact(2);
    if !options.remainder().is_empty() {
        return Err("Scene options require flag and value pairs".into());
    }
    let mut revision = None;
    let mut step = None;
    for option in &mut options {
        match option[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(option[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--step" if verb == "seek-scene" && step.is_none() => step = Some(option[1].as_str()),
            _ => return Err("Unknown or repeated Draw scene option".into()),
        }
    }
    if verb == "edit-draw-scene" && revision.is_none() {
        return Err("Editing Draw scenes requires --if-revision".into());
    }
    let project = ProjectFile::new(&input[0]);
    let before = project.read().map_err(|error| error.to_string())?;
    if revision.is_some_and(|wanted| wanted != before.revision) {
        return Err(ProjectError::Conflict {
            current_revision: before.revision,
        }
        .to_string());
    }
    let mut report = match verb {
        "read-scenes" => before.document.draw_scene_sequence()?,
        "seek-scene" => before.document.draw_scene_position(&input[1], step)?,
        "edit-draw-scene" => {
            let bytes = if input[1] == "-" {
                crate::data(std::io::stdin().lock())?
            } else {
                input[1].as_bytes().to_vec()
            };
            let edit: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("Invalid Draw scene edit: {error}"))?;
            let batch = EditBatch::try_from(vec![json!({"op":"edit_draw_scene","edit":edit})])
                .map_err(|error| error.to_string())?;
            let saved = project
                .update(revision, ProjectEdit::Batch(batch))
                .map_err(|error| error.to_string())?;
            let mut report = saved.document.draw_scene_sequence()?;
            report["previous_timeline_frames"] =
                before.document.draw_scene_sequence()?["timeline_frames"].clone();
            report["revision"] = json!(saved.revision);
            return Ok(Some(report));
        }
        _ => return Err("Unknown Draw scene command".into()),
    };
    report["revision"] = json!(before.revision);
    Ok(Some(report))
}
