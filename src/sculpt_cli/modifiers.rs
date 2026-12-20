use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile, SculptRenderOptions, sculpt_modifiers::ModifierEdit,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-modifiers",
    "read-modifier-edges",
    "preview-modifier-edit",
    "apply-modifier-edit",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read {
        object: Option<String>,
    },
    Edges {
        object: Option<String>,
        position: Option<usize>,
        offset: Option<usize>,
    },
    Preview {
        edit: ModifierEdit,
    },
    Apply {
        edit: ModifierEdit,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, scope) = match verb {
        "read-modifiers" => (
            "PROJECT [--object ID] [--if-revision N]",
            "Compare the saved base mesh and evaluated modifier stack on one object.",
        ),
        "read-modifier-edges" => (
            "PROJECT [--object ID] [--position N] [--offset N] [--if-revision N]",
            "List edge IDs and the input asset digest before a zero-based stack position. Defaults to after the last modifier.",
        ),
        "preview-modifier-edit" => (
            "PROJECT --spec JSON --if-revision N",
            "Preview a stack edit and wireframe without writing the project.",
        ),
        "apply-modifier-edit" => (
            "PROJECT --spec JSON --if-revision N",
            "Save a guarded stack edit. Apply first bakes the enabled first modifier into the base mesh.",
        ),
        _ => return None,
    };
    let write = matches!(verb, "preview-modifier-edit" | "apply-modifier-edit");
    let mut options = vec![option("if-revision", "nonnegative-integer", write)];
    if write {
        options.push(option("spec", "modifier-edit-json", true));
    } else {
        options.push(option("object", "sculpt-object-id", false));
    }
    if verb == "read-modifier-edges" {
        options.extend([
            option("position", "zero-based-stack-input", false),
            option("offset", "component-page-offset", false),
        ]);
    }
    let example = match verb {
        "read-modifiers" => r#"liris sculpt read-modifiers scene.json"#,
        "read-modifier-edges" => {
            r#"liris sculpt read-modifier-edges scene.json --position 0 --offset 0"#
        }
        "preview-modifier-edit" => {
            r#"review=$(liris sculpt read-modifiers scene.json) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["review"]["target"],"operation":{"action":"add","modifier":{"id":"detail-example","enabled":True,"effect":{"kind":"subdivision","levels":1,"smooth":True}}}}))') &&
liris sculpt preview-modifier-edit scene.json --spec "$spec" --if-revision "$revision""#
        }
        "apply-modifier-edit" => {
            r#"review=$(liris sculpt read-modifiers scene.json) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["review"]["target"],"operation":{"action":"add","modifier":{"id":"detail-example","enabled":True,"effect":{"kind":"subdivision","levels":1,"smooth":True}}}}))') &&
liris sculpt preview-modifier-edit scene.json --spec "$spec" --if-revision "$revision" &&
liris sculpt apply-modifier-edit scene.json --spec "$spec" --if-revision "$revision""#
        }
        _ => return None,
    };
    Some(json!({
        "examples":[example],"example_context":"Use scene.json with an active mesh and an unused detail-example modifier ID.",
        "verb":verb,"syntax":format!("liris sculpt {verb} {syntax}"),"scope":scope,
        "arguments":[argument("project","project-file",true)],"options":options,
        "example":{"target":{"object":"object","base_asset":"BASE_MESH_DIGEST"},
            "operation":{"action":"add","modifier":{"id":"detail","enabled":true,"effect":{"kind":"subdivision","levels":1,"smooth":true}}}},
        "effects":["subdivision","bevel","boolean"],"operations":["add","update","enable","move","remove","apply_first"],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid modifier arguments. Run liris sculpt describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut object = None;
    let mut position = None;
    let mut offset = None;
    let mut spec = None;
    for pair in flags.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--object"
                if object.is_none() && matches!(verb, "read-modifiers" | "read-modifier-edges") =>
            {
                object = Some(value.clone())
            }
            "--position" if position.is_none() && verb == "read-modifier-edges" => {
                position = Some(value.parse().map_err(|_| invalid())?)
            }
            "--offset" if offset.is_none() && verb == "read-modifier-edges" => {
                offset = Some(value.parse().map_err(|_| invalid())?)
            }
            "--spec"
                if spec.is_none()
                    && matches!(verb, "preview-modifier-edit" | "apply-modifier-edit")
                    && value.len() <= 8192 =>
            {
                spec = Some(value)
            }
            _ => return Err(invalid()),
        }
    }
    let request = match verb {
        "read-modifiers" => Request::Read { object },
        "read-modifier-edges" => Request::Edges {
            object,
            position,
            offset,
        },
        "preview-modifier-edit" | "apply-modifier-edit" => {
            let edit = serde_json::from_str(spec.ok_or_else(invalid)?)
                .map_err(|error| format!("Invalid modifier edit ({error})"))?;
            if verb == "preview-modifier-edit" {
                Request::Preview { edit }
            } else {
                Request::Apply { edit }
            }
        }
        _ => return Err(invalid()),
    };
    execute(&ProjectFile::new(path), revision, request)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    file: &ProjectFile,
    expected: Option<u64>,
    request: Request,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let snapshot = file.read()?;
    let revision = snapshot.revision;
    if expected.is_some_and(|wanted| wanted != revision) {
        return Err(ProjectError::Conflict {
            current_revision: revision,
        });
    }
    let active = || {
        snapshot
            .document
            .active_sculpt_object()
            .map(str::to_owned)
            .ok_or_else(|| invalid("The scene has no object".into()))
    };
    match request {
        Request::Read { object } => {
            let object = object.map(Ok).unwrap_or_else(active)?;
            let review = snapshot
                .document
                .inspect_sculpt_modifiers(&object)
                .map_err(invalid)?;
            Ok(json!({"revision":revision,"review":review}))
        }
        Request::Edges {
            object,
            position,
            offset,
        } => {
            let object = object.map(Ok).unwrap_or_else(active)?;
            let end = snapshot
                .document
                .sculpt_modifier_stack(&object)
                .map_err(invalid)?
                .len();
            let page = snapshot
                .document
                .sculpt_modifier_edges(&object, position.unwrap_or(end), offset.unwrap_or(0), 32)
                .map_err(invalid)?;
            Ok(json!({"revision":revision,"page":page}))
        }
        Request::Preview { edit } => {
            require_revision(expected)?;
            let before = snapshot
                .document
                .inspect_sculpt_modifiers(&edit.target.object)
                .map_err(invalid)?;
            let options = SculptRenderOptions {
                width: 384,
                height: 288,
                view: "wire".into(),
                ..Default::default()
            };
            let (review, png) = snapshot
                .document
                .preview_sculpt_modifier_edit(edit, &options)
                .map_err(invalid)?;
            let current = file.read()?.revision;
            if current != revision {
                return Err(ProjectError::Conflict {
                    current_revision: current,
                });
            }
            Ok(
                json!({"revision":revision,"before":before,"review":review,"wire_png":STANDARD.encode(png)}),
            )
        }
        Request::Apply { edit } => {
            let object = edit.target.object.clone();
            let snapshot = file.update(
                Some(require_revision(expected)?),
                ProjectEdit::SculptModifiers(Box::new(edit)),
            )?;
            let review = snapshot
                .document
                .inspect_sculpt_modifiers(&object)
                .map_err(invalid)?;
            Ok(json!({"revision":snapshot.revision,"review":review}))
        }
    }
}

fn require_revision(expected: Option<u64>) -> std::result::Result<u64, ProjectError> {
    expected.ok_or_else(|| {
        ProjectError::InvalidEdit("Sculpt modifier edits require an expected revision".into())
    })
}
