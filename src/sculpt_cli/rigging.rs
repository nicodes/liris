use std::io::{self, Read};

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, SculptRenderOptions,
    sculpt_components::VertexId, sculpt_rigging::RigEdit,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const MAX_BODY: usize = 256 * 1024;
pub(crate) const VERBS: &[&str] = &["read-rig", "preview-rig", "edit-rig"];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Read {
        object: Option<String>,
        #[serde(default)]
        vertices: Vec<VertexId>,
    },
    Preview {
        edit: RigEdit,
        #[serde(default)]
        vertices: Vec<VertexId>,
    },
    Apply {
        edit: RigEdit,
        #[serde(default)]
        vertices: Vec<VertexId>,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (syntax, behavior) = match verb {
        "read-rig" => (
            "[--object ID] [--vertices JSON] [--if-revision N]",
            "Inspect a Sculpt object's saved rig, rest and posed joints, constraints, mesh bounds and selected skin weights.",
        ),
        "preview-rig" => (
            "--spec JSON|- [--vertices JSON] --if-revision N",
            "Evaluate an unsaved rig, skin or constraint edit and render a local posed mesh proof.",
        ),
        "edit-rig" => (
            "--spec JSON|- --if-revision N",
            "Save a guarded rig edit batch in one project revision with Undo.",
        ),
        _ => return None,
    };
    let read = verb == "read-rig";
    let mut options = vec![option("if-revision", "nonnegative-integer", !read)];
    if read {
        options.push(option("object", "sculpt-object-id", false));
    } else {
        options.push(option("spec", "rig-edit-json-or-stdin", true));
    }
    if verb != "edit-rig" {
        options.push(option(
            "vertices",
            "up-to-256-stable-welded-vertex-ids",
            false,
        ));
    }
    let example = if read {
        "liris sculpt read-rig scene.json".to_owned()
    } else {
        format!(
            r#"liris sculpt {verb} scene.json --if-revision 0 --spec "$(liris sculpt read-rig scene.json --if-revision 0 | python3 -c 'import json, sys
rig = json.load(sys.stdin)["rig"]
bone = dict(id="root", name="Root", length=1)
ops = [dict(action="set_bone", bone=bone), dict(action="bind", automatic=dict(kind="root", bone="root"))]
print(json.dumps(dict(object=rig["object"], expected_asset=rig["asset"], operations=ops)))')""#
        )
    };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} PROJECT {syntax}"),
        "arguments":[argument("project","project-file",true)],"options":options,"behavior":behavior,
        "space":"Object-local meters. Bones extend along local +Y. Pose rotations are XYZW quaternions with unit scale.",
        "examples":[example],"example_context":"Use an imported unrigged mesh in scene.json at revision 0.",
        "edit_examples":[{"object":"limb","expected_asset":"CURRENT_BASE_ASSET","operations":[
            {"action":"set_bone","bone":{"id":"upper","name":"Upper arm","length":1}},
            {"action":"set_bone","bone":{"id":"lower","name":"Lower arm","parent":"upper","length":1,
                "rest":{"translation":[0,1,0],"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]}}},
            {"action":"bind","automatic":{"kind":"nearest"}}
        ]}],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid rig arguments. Run liris sculpt describe {verb}");
    let [path, flags @ ..] = args else {
        return Err(invalid());
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut revision = None;
    let mut object = None;
    let mut vertices = None;
    let mut spec = None;
    let read = verb == "read-rig";
    for flag in flags.chunks_exact(2) {
        match flag[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(flag[1].parse::<u64>().map_err(|_| invalid())?)
            }
            "--object" if object.is_none() && read => object = Some(flag[1].clone()),
            "--vertices" if vertices.is_none() && verb != "edit-rig" && flag[1].len() <= 4096 => {
                vertices = Some(
                    serde_json::from_str(&flag[1])
                        .map_err(|error| format!("Invalid rig vertex IDs: {error}"))?,
                );
            }
            "--spec" if spec.is_none() && !read => spec = Some(flag[1].as_str()),
            _ => return Err(invalid()),
        }
    }
    let vertices = vertices.unwrap_or_default();
    let request = if read {
        Request::Read { object, vertices }
    } else {
        let input = match spec {
            Some("-") => {
                let mut bytes = Vec::new();
                io::stdin()
                    .lock()
                    .take(MAX_BODY as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|error| error.to_string())?;
                bytes
            }
            Some(input) => input.as_bytes().to_vec(),
            None => return Err(invalid()),
        };
        if input.len() > MAX_BODY {
            return Err("Rig edit JSON exceeds 256 KiB".into());
        }
        let edit = serde_json::from_slice(&input)
            .map_err(|error| format!("Invalid Sculpt rig edit: {error}"))?;
        if verb == "preview-rig" {
            Request::Preview { edit, vertices }
        } else {
            Request::Apply { edit, vertices }
        }
    };
    execute(&ProjectFile::new(path), revision, request)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn execute(
    file: &ProjectFile,
    expected_revision: Option<u64>,
    request: Request,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let mut snapshot = file.read()?;
    let revision = snapshot.revision;
    if expected_revision.is_some_and(|expected| expected != revision) {
        return Err(ProjectError::Conflict {
            current_revision: revision,
        });
    }
    if expected_revision.is_none() && !matches!(&request, Request::Read { .. }) {
        return Err(invalid(
            "Rig previews and edits require an expected project revision".into(),
        ));
    }
    match request {
        Request::Read { object, vertices } => {
            let object = object
                .as_deref()
                .or_else(|| snapshot.document.active_sculpt_object())
                .ok_or_else(|| invalid("Create or select a Sculpt mesh first".into()))?;
            let rig = snapshot
                .document
                .inspect_sculpt_rig(object, &vertices)
                .map_err(invalid)?;
            Ok(json!({"revision":revision,"rig":rig}))
        }
        Request::Preview { edit, vertices } => {
            let object = edit.object.clone();
            snapshot
                .document
                .edit(&[json!({"op":"sculpt_rig","edit":edit})])
                .map_err(invalid)?;
            let rig = snapshot
                .document
                .inspect_sculpt_rig(&object, &vertices)
                .map_err(invalid)?;
            let options = SculptRenderOptions {
                width: 448,
                height: 320,
                view: "material".into(),
                ..SculptRenderOptions::default()
            };
            let png = snapshot
                .document
                .render_mesh_png(&options)
                .map_err(invalid)?;
            let current_revision = file.read()?.revision;
            if current_revision != revision {
                return Err(ProjectError::Conflict { current_revision });
            }
            Ok(json!({"revision":revision,"rig":rig,"png":STANDARD.encode(png)}))
        }
        Request::Apply { edit, vertices } => {
            if !vertices.is_empty() {
                return Err(invalid(
                    "Sample updated weights with a separate read after the rig edit".into(),
                ));
            }
            let object = edit.object.clone();
            let batch = EditBatch::try_from(vec![json!({"op":"sculpt_rig","edit":edit})])?;
            let saved = file.update(Some(revision), ProjectEdit::Batch(batch))?;
            let rig = saved
                .document
                .inspect_sculpt_rig(&object, &[])
                .map_err(invalid)?;
            Ok(json!({"revision":saved.revision,"rig":rig}))
        }
    }
}
