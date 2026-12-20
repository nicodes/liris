use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile, SculptRenderOptions,
    sculpt_components::{ComponentEdit, ComponentKind, ComponentSelection, ComponentTarget},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-components",
    "select-components",
    "preview-component-edit",
    "apply-component-edit",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read {
        object: Option<String>,
        kind: ComponentKind,
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    Select {
        target: ComponentTarget,
        selection: ComponentSelection,
    },
    Preview {
        edit: ComponentEdit,
    },
    Apply {
        edit: ComponentEdit,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, detail) = match verb {
        "read-components" => (
            "PROJECT [--object ID] [--kind vertices|edges|faces] [--offset N] [--limit N] [--if-revision N]",
            "Read a bounded page of object-space component IDs and the pooled base mesh identity.",
        ),
        "select-components" => (
            "PROJECT --spec JSON --if-revision N",
            "Look up a typed vertex, edge or face selection on the exact reviewed mesh.",
        ),
        "preview-component-edit" => (
            "PROJECT --spec JSON --if-revision N",
            "Preview the new topology, material assignments and wireframe without saving.",
        ),
        "apply-component-edit" => (
            "PROJECT --spec JSON --if-revision N",
            "Apply the reviewed geometry edit to the selected object in one Undo operation.",
        ),
        _ => return None,
    };
    let read = verb == "read-components";
    let mut options = vec![option("if-revision", "nonnegative-integer", !read)];
    if read {
        options.extend([
            option("object", "sculpt-object-id", false),
            option("kind", "vertices|edges|faces", false),
            option("offset", "nonnegative-integer", false),
            option("limit", "1-256", false),
        ]);
    } else {
        options.push(option("spec", "component-request-json", true));
    }
    let example = match verb {
        "read-components" => r#"liris sculpt read-components scene.json --kind vertices --limit 8"#,
        "select-components" => {
            r#"review=$(liris sculpt read-components scene.json --kind vertices --limit 1) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["page"]["target"],"selection":{"kind":"vertices","ids":[data["page"]["items"][0]["id"]]}}))') &&
liris sculpt select-components scene.json --spec "$spec" --if-revision "$revision""#
        }
        "preview-component-edit" => {
            r#"review=$(liris sculpt read-components scene.json --kind vertices --limit 1) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["page"]["target"],"operation":{"action":"move_vertices","ids":[data["page"]["items"][0]["id"]],"offset":[0,0.01,0]}}))') &&
liris sculpt preview-component-edit scene.json --spec "$spec" --if-revision "$revision""#
        }
        "apply-component-edit" => {
            r#"review=$(liris sculpt read-components scene.json --kind vertices --limit 1) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["page"]["target"],"operation":{"action":"move_vertices","ids":[data["page"]["items"][0]["id"]],"offset":[0,0.01,0]}}))') &&
liris sculpt preview-component-edit scene.json --spec "$spec" --if-revision "$revision" &&
liris sculpt apply-component-edit scene.json --spec "$spec" --if-revision "$revision""#
        }
        _ => return None,
    };
    Some(json!({
        "examples":[example],"example_context":"Use scene.json with an active mesh. Edits use the revision and base asset from the same component read.",
        "verb":verb,"syntax":format!("liris sculpt {verb} {syntax}"),
        "arguments":[argument("project","project-file",true)],"options":options,"scope":detail,
        "selection_example":{"target":{"object":"object","base_asset":"USE_CURRENT_ASSET"},"selection":{"kind":"edges","ids":[[0,1]]}},
        "edit_examples":[{"action":"move_vertices","ids":[1,2],"offset":[0.25,0,0]},
                         {"action":"extrude_face","face":0,"distance":0.25},
                         {"action":"bevel_edge","edge":[0,1],"width":0.1}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid component arguments. Run liris sculpt describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut object = None;
    let mut kind = None;
    let mut offset = None;
    let mut limit = None;
    let mut spec = None;
    let read = verb == "read-components";
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        match flag {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--object" if read && object.is_none() => object = Some(value.clone()),
            "--kind" if read && kind.is_none() => {
                kind = Some(match value.as_str() {
                    "vertices" => ComponentKind::Vertices,
                    "edges" => ComponentKind::Edges,
                    "faces" => ComponentKind::Faces,
                    _ => return Err(invalid()),
                })
            }
            "--offset" if read && offset.is_none() => {
                offset = Some(value.parse().map_err(|_| invalid())?)
            }
            "--limit" if read && limit.is_none() => {
                limit = Some(value.parse().map_err(|_| invalid())?)
            }
            "--spec" if !read && spec.is_none() && value.len() <= 8192 => spec = Some(value),
            _ => return Err(invalid()),
        }
    }
    let request = if read {
        Request::Read {
            object,
            kind: kind.unwrap_or(ComponentKind::Faces),
            offset: offset.unwrap_or(0),
            limit,
        }
    } else {
        let spec = spec.ok_or_else(invalid)?;
        match verb {
            "select-components" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Select {
                    target: ComponentTarget,
                    selection: ComponentSelection,
                }
                let selection: Select = serde_json::from_str(spec)
                    .map_err(|error| format!("Invalid selection ({error})"))?;
                Request::Select {
                    target: selection.target,
                    selection: selection.selection,
                }
            }
            "preview-component-edit" | "apply-component-edit" => {
                let edit: ComponentEdit = serde_json::from_str(spec)
                    .map_err(|error| format!("Invalid component edit ({error})"))?;
                if verb == "preview-component-edit" {
                    Request::Preview { edit }
                } else {
                    Request::Apply { edit }
                }
            }
            _ => return Err(invalid()),
        }
    };
    execute(&ProjectFile::new(path), revision, request)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    file: &ProjectFile,
    revision: Option<u64>,
    request: Request,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let snapshot = file.read()?;
    if revision.is_some_and(|expected| expected != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    if revision.is_none() && !matches!(&request, Request::Read { .. }) {
        return Err(invalid(
            "Component selections and edits require an expected project revision".into(),
        ));
    }
    let revision = snapshot.revision;
    match request {
        Request::Read {
            object,
            kind,
            offset,
            limit,
        } => {
            let object = object
                .as_deref()
                .or_else(|| snapshot.document.active_sculpt_object())
                .ok_or_else(|| invalid("The scene has no object to edit".into()))?;
            let page = snapshot
                .document
                .sculpt_components(object, kind, offset, limit.unwrap_or(32))
                .map_err(invalid)?;
            Ok(json!({"revision":revision,"page":page}))
        }
        Request::Select { target, selection } => {
            let selected = snapshot
                .document
                .sculpt_component_selection(&target, &selection)
                .map_err(invalid)?;
            Ok(json!({"revision":revision,"target":target,"selected":selected}))
        }
        Request::Preview { edit } => {
            let plan = snapshot
                .document
                .prepare_sculpt_components(&edit)
                .map_err(invalid)?;
            let report = plan.report().clone();
            let style = SculptRenderOptions {
                width: 384,
                height: 288,
                view: "wire".into(),
                ..SculptRenderOptions::default()
            };
            let (asset, png) = snapshot
                .document
                .preview_sculpt_components(plan, &style)
                .map_err(invalid)?;
            let current = file.read()?.revision;
            if current != revision {
                return Err(ProjectError::Conflict {
                    current_revision: current,
                });
            }
            Ok(
                json!({"revision":revision,"asset":asset,"report":report,"wire_png":STANDARD.encode(png)}),
            )
        }
        Request::Apply { edit } => {
            let plan = snapshot
                .document
                .prepare_sculpt_components(&edit)
                .map_err(invalid)?;
            let report = plan.report().clone();
            let saved = file.update(
                Some(revision),
                ProjectEdit::SculptComponents(Box::new(plan)),
            )?;
            let asset = saved
                .document
                .sculpt_object_mesh(&edit.target.object)
                .map_err(invalid)?
                .asset;
            Ok(json!({"revision":saved.revision,"asset":asset,"report":report}))
        }
    }
}
