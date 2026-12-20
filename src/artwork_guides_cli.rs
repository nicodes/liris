use liris::{ArtworkGuideEdit, GuideSnapRequest, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-layout-guides",
    "edit-layout-guides",
    "preview-guide-snap",
];

pub(crate) fn describe(workspace: &str, verb: &str) -> Option<Value> {
    let (name, kind, description, example) = match verb {
        "list-layout-guides" => (
            "board",
            "board-id",
            "List native layout guides and their resolved artwork coordinates.",
            "main",
        ),
        "edit-layout-guides" => (
            "edit",
            "json-object",
            "Add, move, show, hide, lock, unlock, remove or clear guides, or apply a precise layer snap.",
            r#"'{"action":"add","board":"main","guide":{"id":"middle","orientation":"vertical","position":{"unit":"percent","value":50}}}'"#,
        ),
        "preview-guide-snap" => (
            "request",
            "json-object",
            "Preview a root layer's proposed position snapped to the nearest visible guide on each axis.",
            r#"'{"board":"main","id":"card","x":155,"y":20,"tolerance":8}'"#,
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris {workspace} {verb} PROJECT {} --if-revision N",name.to_uppercase()),
        "behavior":description,
        "arguments":[argument("project","project-file",true),argument(name,kind,true)],
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris {workspace} {verb} design.json {example} --if-revision 4")],
        "edits":{
            "add":{"board":"main","guide":{"id":"column","orientation":"vertical","position":{"unit":"px","value":80.25}}},
            "move":{"board":"main","id":"column","position":{"unit":"percent","value":25}},
            "set":{"board":"main","id":"column","visible":false,"locked":true},
            "remove":{"board":"main","id":"column"},
            "clear":{"board":"main"},
            "snap":{"request":{"board":"main","id":"card","x":155,"y":20,"tolerance":8,"anchor_x":"start","anchor_y":"center"}}
        },
        "guide_units":{"px":"Signed artboard-local pixel offset", "percent":"0–100% of the current artboard extent"},
        "clear":"Keep locked and hidden guides.",
        "anchors":["start","center","end"],
    }))
}

pub(crate) fn run(workspace: &str, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, input, guard, revision] = args else {
        return Err(describe(workspace, verb).unwrap()["syntax"]
            .as_str()
            .unwrap()
            .into());
    };
    if guard != "--if-revision" {
        return Err("Layout guide commands require --if-revision".into());
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    if input.len() > 4096 {
        return Err("Layout guide input is limited to 4096 bytes".into());
    }
    let file = ProjectFile::new(file);
    match verb {
        "list-layout-guides" => {
            let snapshot = file.read().map_err(|error| error.to_string())?;
            if snapshot.revision != revision {
                return Err(ProjectError::Conflict {
                    current_revision: snapshot.revision,
                }
                .to_string());
            }
            let guides = snapshot.document.artwork_guides(input)?;
            Ok(Some(
                json!({"revision":revision,"board":input,"guides":guides}),
            ))
        }
        "edit-layout-guides" => {
            let edit: ArtworkGuideEdit = serde_json::from_str(input)
                .map_err(|error| format!("Invalid layout guide edit: {error}"))?;
            let board = edit.board().to_owned();
            let saved = file
                .update(Some(revision), ProjectEdit::ArtworkGuides(edit))
                .map_err(|error| error.to_string())?;
            let guides = saved.document.artwork_guides(&board)?;
            Ok(Some(
                json!({"revision":saved.revision,"board":board,"guide_count":guides.len(),"guides":guides}),
            ))
        }
        "preview-guide-snap" => {
            let request: GuideSnapRequest = serde_json::from_str(input)
                .map_err(|error| format!("Invalid layout guide snap request: {error}"))?;
            let plan = file
                .preview_artwork_guide_snap(revision, &request)
                .map_err(|error| error.to_string())?;
            Ok(Some(json!({"revision":revision,"plan":plan})))
        }
        _ => unreachable!(),
    }
}
