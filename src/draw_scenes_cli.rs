use liris::{EditBatch, MAX_DRAW_SCENES, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-scenes",
    "seek-scene",
    "edit-draw-scene",
    "preview-scene-stretch",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![option(
        "if-revision",
        "nonnegative-integer",
        matches!(verb, "edit-draw-scene" | "preview-scene-stretch"),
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
        "preview-scene-stretch" => {
            arguments.push(argument("scene", "scene-id", true));
            options.push(option("frames", "positive-frame-count", true));
            options.push(option("frame", "zero-based-proposed-local-frame", false));
            (
                "PROJECT SCENE --frames N [--frame LOCAL] --if-revision N",
                "story.json intro --frames 13 --if-revision 4",
                "Preview explicit scene stretch at the saved revision. Return the reviewed key and visibility maps and scene cuts as JSON, or an SVG at the proposed local frame when --frame is supplied.",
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
            {"action":"resize","id":"intro","frames":13,"scale_keys":true,"plan":"digest-from-preview-scene-stretch"},
            {"action":"duplicate","id":"intro","into":"outro","name":"Closing"},
            {"action":"reorder","id":"outro","index":0},
            {"action":"delete","id":"outro"},
            {"action":"edit","id":"intro","changes":[{"op":"create","kind":"rectangle","id":"plate","x":0,"y":0,"width":48,"height":36,"fill":"#305B65"}]},
        ]);
        help["batch_example"] = json!([{"op":"edit_draw_scene","edit":{"action":"create","id":"intro","name":"Intro","frames":12}}]);
    }
    if matches!(verb, "edit-draw-scene" | "preview-scene-stretch") {
        help["stretch"] = json!({
            "behavior":"Keep keys unchanged by default. Explicit scaling maps local frame zero and the last frame to the new endpoints. Local visibility spans scale their half-open endpoints. Rounding goes to the nearest frame and half frames go toward the end.",
            "guards":"Reject same-layer key collisions, collapsed visibility spans, visibility changes at a key caused by rounding, locked timing and layers with an independent clock or guided motion path. Global tracks and other scene content keep their own timing.",
            "review":"Stretch requires the exact plan from preview-scene-stretch and the guarded project revision. The preview reports up to 48 examples of each change, total counts and all old and new scene cut positions."
        });
        if verb == "preview-scene-stretch" {
            help["examples"] = json!([
                "liris draw preview-scene-stretch story.json intro --frames 13 --if-revision 4",
                "liris draw preview-scene-stretch story.json intro --frames 13 --frame 5 --if-revision 4 > proposed.svg",
            ]);
        }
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
    let mut frames = None;
    let mut local_frame = None;
    for option in &mut options {
        match option[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(option[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--step" if verb == "seek-scene" && step.is_none() => step = Some(option[1].as_str()),
            "--frames" if verb == "preview-scene-stretch" && frames.is_none() => {
                frames = Some(
                    option[1]
                        .parse::<u32>()
                        .map_err(|_| "Invalid proposed frame count")?,
                );
            }
            "--frame" if verb == "preview-scene-stretch" && local_frame.is_none() => {
                local_frame = Some(
                    option[1]
                        .parse::<u32>()
                        .map_err(|_| "Invalid proposed local frame")?,
                );
            }
            _ => return Err("Unknown or repeated Draw scene option".into()),
        }
    }
    if matches!(verb, "edit-draw-scene" | "preview-scene-stretch") && revision.is_none() {
        return Err("Editing or previewing Draw scene timing requires --if-revision".into());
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
        "preview-scene-stretch" => {
            let frames = frames.ok_or("Provide the proposed duration with --frames")?;
            if let Some(frame) = local_frame {
                let output = before
                    .document
                    .preview_draw_scene_stretch_svg(&input[1], frames, frame)?;
                return crate::write_binary_stdout(output.as_bytes());
            }
            before
                .document
                .preview_draw_scene_stretch(&input[1], frames)?
        }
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
