use std::collections::BTreeMap;

use liris::{EditBatch, MAX_OBJECT_BLEND_STEPS, ProjectEdit, ProjectError, ProjectFile};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "preview-object-blend",
    "make-object-blend",
    "read-object-blends",
    "set-object-blend",
    "release-object-blend",
    "expand-object-blend",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewRequest {
    pub revision: u64,
    pub edit: Value,
    pub board: Option<String>,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let create = matches!(verb, "preview-object-blend" | "make-object-blend");
    let read = verb == "read-object-blends";
    let mut arguments = vec![
        argument("file", "project-file", true),
        argument("id", "blend-id", !read),
    ];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if create {
        arguments.extend([
            argument("first", "layer-id", true),
            argument("second", "layer-id", true),
        ]);
    }
    if create || verb == "set-object-blend" {
        options.push(json!({"name":"--steps","type":"integer","required":true,"minimum":1,"maximum":MAX_OBJECT_BLEND_STEPS}));
    }
    if verb == "preview-object-blend" {
        options.push(option("board", "artboard-id", false));
    }
    let tail = if create {
        "ID FIRST SECOND --steps N"
    } else if read {
        "[ID]"
    } else if verb == "set-object-blend" {
        "ID --steps N"
    } else {
        "ID"
    };
    let example = if create {
        "art.json spring left right --steps 3 --if-revision 2"
    } else if verb == "set-object-blend" {
        "art.json spring --steps 5 --if-revision 3"
    } else {
        "art.json spring --if-revision 3"
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris draw {verb} PROJECT {tail} --if-revision N{}",if verb=="preview-object-blend" {" [--board ID]"}else{""}),
        "arguments":arguments,"options":options,"requires_revision":true,
        "examples":[format!("liris draw {verb} {example}")],
        "object_blend":{
            "scope":"Two adjacent root shapes in paint order. Use two rectangles, two ellipses, or two paths with matching commands and fill rule. Solid RGB fill, no stroke, live effects, animation, path spine, or custom easing. Endpoints can be translated.",
            "steps":"Specify 1 to 32 strictly interior shapes. Position, geometry and RGB channels interpolate evenly.",
            "edits":"Edit either endpoint with normal compatible geometry and fill edits. Derived steps are read-only. Release restores the endpoint IDs as ordinary artwork. Expand retains the group and makes all steps editable.",
            "export":"Normal SVG, PNG and vector PDF carry the current artwork. The native project retains the live blend."
        }
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let positions = args
        .iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(args.len());
    let (positions, flags) = args.split_at(positions);
    if !flags.len().is_multiple_of(2) {
        return Err("Object blend options require a value".into());
    }
    let mut options = BTreeMap::new();
    for entry in flags.chunks_exact(2) {
        if options
            .insert(entry[0].as_str(), entry[1].as_str())
            .is_some()
        {
            return Err("Repeated object blend option".into());
        }
    }
    let revision = options
        .remove("--if-revision")
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("Object blends require --if-revision N")?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "read-object-blends" && options.is_empty() && positions.len() <= 1 {
        let mut report = snapshot
            .document
            .read_draw_object_blends(positions.first().map(String::as_str))?;
        report["revision"] = json!(revision);
        return Ok(Some(report));
    }
    let steps = options
        .remove("--steps")
        .map(|value| {
            value
                .parse::<u8>()
                .ok()
                .filter(|value| (1..=MAX_OBJECT_BLEND_STEPS).contains(value))
                .ok_or("Object blend steps must be a nonnegative integer from 1 to 32")
        })
        .transpose()?;
    let board = if verb == "preview-object-blend" {
        options.remove("--board")
    } else {
        None
    };
    if !options.is_empty() {
        return Err("Unknown object blend option".into());
    }
    let edit = match (verb, positions, steps) {
        ("make-object-blend" | "preview-object-blend", [id, first, second], Some(steps)) => {
            json!({"action":"create","id":id,"members":[first,second],"steps":steps})
        }
        ("set-object-blend", [id], Some(steps)) => {
            json!({"action":"set_steps","id":id,"steps":steps})
        }
        ("release-object-blend", [id], None) => json!({"action":"release","id":id}),
        ("expand-object-blend", [id], None) => json!({"action":"expand","id":id}),
        _ => return Err("Invalid object blend arguments; see the command's --help".into()),
    };
    if verb == "preview-object-blend" {
        let mut preview = snapshot.document.preview_draw_object_blend(edit, board)?;
        preview["revision"] = json!(revision);
        return Ok(Some(preview));
    }
    let batch = EditBatch::try_from(vec![json!({"op":"object_blend","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"revision":saved.revision,"action":verb})))
}
