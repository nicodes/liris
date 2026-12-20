use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    sculpt_components::ComponentTarget,
    sculpt_organic::{OrganicEdit, OrganicGesture, OrganicOperation, OrganicView},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-sculpt-strokes",
    "capture-sculpt-stroke",
    "preview-sculpt-stroke",
    "apply-sculpt-stroke",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read {
        object: Option<String>,
        #[serde(default)]
        view: OrganicView,
        #[serde(default)]
        picture: bool,
    },
    Capture {
        target: ComponentTarget,
        gesture: OrganicGesture,
    },
    Preview {
        edit: OrganicEdit,
        #[serde(default)]
        view: OrganicView,
    },
    Apply {
        edit: OrganicEdit,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let read = verb == "read-sculpt-strokes";
    let (syntax, scope) = match verb {
        "read-sculpt-strokes" => (
            "PROJECT [--object ID] [--view front|right|three_quarter] [--picture] [--if-revision N]",
            "Inspect the saved brush recipe, masked vertices and evaluated surface.",
        ),
        "capture-sculpt-stroke" => (
            "PROJECT --spec JSON --if-revision N",
            "Convert a normalized Studio camera gesture into a replayable object-space stroke.",
        ),
        "preview-sculpt-stroke" => (
            "PROJECT --spec JSON --if-revision N [--view front|right|three_quarter]",
            "Preview the guarded brush edit and shaded picture without saving.",
        ),
        "apply-sculpt-stroke" => (
            "PROJECT --spec JSON --if-revision N",
            "Save an object-space brush edit, stroke order change, clear or bake as one undoable project edit.",
        ),
        _ => return None,
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", !read)];
    if read {
        options.push(option("object", "stable-sculpt-object-id", false));
        options.push(json!({"name":"--picture","type":"switch","required":false}));
    } else {
        options.push(option("spec", "brush-request-json", true));
    }
    if read || verb == "preview-sculpt-stroke" {
        options.push(option("view", "front|right|three_quarter", false));
    }
    let example = match verb {
        "read-sculpt-strokes" => r#"liris sculpt read-sculpt-strokes scene.json --view front"#,
        "capture-sculpt-stroke" => {
            r#"review=$(liris sculpt read-sculpt-strokes scene.json) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["review"]["target"],"gesture":{"id":"detail-example","view":"front","profile":{"radius":0.15,"strength":0.25,"brush":{"kind":"draw","inward":False}},"samples":[{"position":[0.45,0.55],"pressure_bp":7500}]}}))') &&
liris sculpt capture-sculpt-stroke scene.json --spec "$spec" --if-revision "$revision""#
        }
        "preview-sculpt-stroke" => {
            r#"review=$(liris sculpt read-sculpt-strokes scene.json) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["review"]["target"],"gesture":{"id":"detail-example","view":"front","profile":{"radius":0.15,"strength":0.25,"brush":{"kind":"draw","inward":False}},"samples":[{"position":[0.45,0.55],"pressure_bp":7500}]}}))') &&
captured=$(liris sculpt capture-sculpt-stroke scene.json --spec "$spec" --if-revision "$revision") &&
spec=$(printf '%s\n' "$captured" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps(data["edit"]))') &&
liris sculpt preview-sculpt-stroke scene.json --spec "$spec" --if-revision "$revision""#
        }
        "apply-sculpt-stroke" => {
            r#"review=$(liris sculpt read-sculpt-strokes scene.json) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
spec=$(printf '%s\n' "$review" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps({"target":data["review"]["target"],"gesture":{"id":"detail-example","view":"front","profile":{"radius":0.15,"strength":0.25,"brush":{"kind":"draw","inward":False}},"samples":[{"position":[0.45,0.55],"pressure_bp":7500}]}}))') &&
captured=$(liris sculpt capture-sculpt-stroke scene.json --spec "$spec" --if-revision "$revision") &&
spec=$(printf '%s\n' "$captured" | python3 -c 'import json, sys; data=json.load(sys.stdin); print(json.dumps(data["edit"]))') &&
liris sculpt preview-sculpt-stroke scene.json --spec "$spec" --if-revision "$revision" &&
liris sculpt apply-sculpt-stroke scene.json --spec "$spec" --if-revision "$revision""#
        }
        _ => return None,
    };
    Some(
        json!({"examples":[example],"example_context":"Use a sphere or another active mesh that covers the sample in Front view. Preview and Apply replay the captured edit at its reviewed revision.",
        "verb":verb,"syntax":format!("liris sculpt {verb} {syntax}"),"scope":scope,
            "arguments":[argument("project","project-file",true)],"options":options,
            "example":{"target":{"object":"object","base_asset":"BASE_MESH_DIGEST"},"operation":{"action":"add",
                "stroke":{"id":"cheek","profile":{"radius":0.5,"strength":0.35,"symmetry":[true,false,false],"brush":{"kind":"draw","inward":false}},
                          "samples":[{"point":[0.25,1.0,0.1],"pressure_bp":7500}]}}},
        }),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid brush arguments. Run liris sculpt describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    let mut source = flags.iter();
    let mut revision = None;
    let mut object = None;
    let mut view = None;
    let mut picture = false;
    let mut spec = None;
    let read = verb == "read-sculpt-strokes";
    while let Some(flag) = source.next() {
        if flag == "--picture" && read && !picture {
            picture = true;
            continue;
        }
        let value = source.next().ok_or_else(invalid)?;
        match flag.as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--object" if read && object.is_none() => object = Some(value.clone()),
            "--view" if (read || verb == "preview-sculpt-stroke") && view.is_none() => {
                view = Some(match value.as_str() {
                    "front" => OrganicView::Front,
                    "right" => OrganicView::Right,
                    "three_quarter" => OrganicView::ThreeQuarter,
                    _ => return Err(invalid()),
                })
            }
            "--spec" if !read && spec.is_none() && value.len() <= 32 * 1024 => spec = Some(value),
            _ => return Err(invalid()),
        }
    }
    let view = view.unwrap_or_default();
    let request = match verb {
        "read-sculpt-strokes" => Request::Read {
            object,
            view,
            picture,
        },
        "capture-sculpt-stroke" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Capture {
                target: ComponentTarget,
                gesture: OrganicGesture,
            }
            let data: Capture = serde_json::from_str(spec.ok_or_else(invalid)?)
                .map_err(|error| format!("Invalid gesture ({error})"))?;
            Request::Capture {
                target: data.target,
                gesture: data.gesture,
            }
        }
        "preview-sculpt-stroke" | "apply-sculpt-stroke" => {
            let edit: OrganicEdit = serde_json::from_str(spec.ok_or_else(invalid)?)
                .map_err(|error| format!("Invalid stroke edit ({error})"))?;
            if verb == "preview-sculpt-stroke" {
                Request::Preview { edit, view }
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
    if expected.is_none() && !matches!(&request, Request::Read { .. }) {
        return Err(invalid(
            "Sculpt brush commands require an expected revision".into(),
        ));
    }
    match request {
        Request::Read {
            object,
            view,
            picture,
        } => {
            let object = object
                .as_deref()
                .or_else(|| snapshot.document.active_sculpt_object())
                .ok_or_else(|| {
                    invalid("Add a Sculpt object before opening the brush editor".into())
                })?;
            let review = snapshot
                .document
                .inspect_sculpt_strokes(object)
                .map_err(invalid)?;
            let png = if picture {
                Some(
                    STANDARD.encode(
                        snapshot
                            .document
                            .render_sculpt_brush_view(object, view)
                            .map_err(invalid)?,
                    ),
                )
            } else {
                None
            };
            Ok(json!({"revision":revision,"review":review,"picture_png":png}))
        }
        Request::Capture { target, gesture } => {
            let stroke = snapshot
                .document
                .sculpt_stroke_from_gesture(&target, &gesture)
                .map_err(invalid)?;
            let edit = OrganicEdit {
                target,
                operation: OrganicOperation::Add { stroke },
            };
            require_unchanged(file, revision)?;
            Ok(json!({"revision":revision,"edit":edit}))
        }
        Request::Preview { edit, view } => {
            let (review, png) = snapshot
                .document
                .preview_sculpt_stroke(edit, view)
                .map_err(invalid)?;
            require_unchanged(file, revision)?;
            Ok(json!({"revision":revision,"review":review,"picture_png":STANDARD.encode(png)}))
        }
        Request::Apply { edit } => {
            let object = edit.target.object.clone();
            let updated =
                file.update(Some(revision), ProjectEdit::SculptOrganic(Box::new(edit)))?;
            let review = updated
                .document
                .inspect_sculpt_strokes(&object)
                .map_err(invalid)?;
            Ok(json!({"revision":updated.revision,"review":review}))
        }
    }
}

fn require_unchanged(file: &ProjectFile, revision: u64) -> std::result::Result<(), ProjectError> {
    let current = file.read()?.revision;
    if current != revision {
        return Err(ProjectError::Conflict {
            current_revision: current,
        });
    }
    Ok(())
}
