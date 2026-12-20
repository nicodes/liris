use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    ProjectEdit, ProjectError, ProjectFile,
    sculpt_density::{
        DENSE_MEMORY_DEFAULT_MIB, DENSE_OBJ_MAX_BYTES, PreparedDenseMesh, preflight_dense_obj,
    },
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preflight-dense-mesh", "import-dense-mesh"];

#[derive(Debug)]
pub(crate) struct ImportOptions {
    pub id: String,
    pub name: String,
    pub sha256: String,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let read = verb == "preflight-dense-mesh";
    let (syntax, scope) = match verb {
        "preflight-dense-mesh" => (
            "INPUT.obj|- [--memory-mib N] [--cancel-file PATH]",
            "Estimate triangle counts, memory and asset storage before building an opt-in dense OBJ mesh.",
        ),
        "import-dense-mesh" => (
            "PROJECT INPUT.obj|- --id ID --name NAME --sha256 DIGEST --if-revision N [--memory-mib N] [--cancel-file PATH]",
            "Import the reviewed OBJ as an editable Sculpt object and select it. The existing scene is kept on cancellation or failure.",
        ),
        _ => return None,
    };
    let mut arguments = Vec::new();
    let mut options = vec![
        option("memory-mib", "32-256 MiB (default 224)", false),
        option("cancel-file", "local-cancellation-marker", false),
    ];
    if !read {
        arguments.push(argument("project", "existing-project", true));
        options.extend([
            option("id", "stable-sculpt-object-id", true),
            option("name", "display-name", true),
            option("sha256", "digest-returned-by-preflight", true),
            option("if-revision", "nonnegative-integer", true),
        ]);
    }
    arguments.push(argument("input", "OBJ-file-or-stdin", true));
    let example = match verb {
        "preflight-dense-mesh" => r#"liris sculpt preflight-dense-mesh mesh.obj --memory-mib 224"#,
        "import-dense-mesh" => {
            r#"review=$(liris sculpt read-scene scene.json) &&
revision=$(printf '%s\n' "$review" | python3 -c 'import json, sys; print(json.load(sys.stdin)["revision"])') &&
proof=$(liris sculpt preflight-dense-mesh mesh.obj --memory-mib 224) &&
digest=$(printf '%s\n' "$proof" | python3 -c 'import json, sys; data=json.load(sys.stdin); assert data["can_prepare"]; print(data["source_sha256"])') &&
liris sculpt import-dense-mesh scene.json mesh.obj --id dense-example --name 'Dense sample' --sha256 "$digest" --if-revision "$revision" --memory-mib 224"#
        }
        _ => return None,
    };
    Some(
        json!({"examples":[example],"example_context":"Use a local mesh.obj and an existing scene.json. The import uses the source digest from the preflight and a guarded project revision.",
        "verb":verb,"syntax":format!("liris sculpt {verb} {syntax}"),"scope":scope,"arguments":arguments,"options":options,
        "limits":{"input_bytes":DENSE_OBJ_MAX_BYTES,"vertices":liris::sculpt_density::DENSE_MAX_VERTICES,
                  "triangles":liris::sculpt_density::DENSE_MAX_TRIANGLES,"working_storage":"estimated before geometry allocation"}}),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid dense mesh arguments. Run liris sculpt describe {verb}");
    let (destination, input, flags) = match (verb, args) {
        ("preflight-dense-mesh", [input, flags @ ..]) => (None, input, flags),
        ("import-dense-mesh", [destination, input, flags @ ..]) => {
            (Some(destination), input, flags)
        }
        _ => return Err(invalid()),
    };
    if !flags.len().is_multiple_of(2) {
        return Err(invalid());
    }
    let mut memory = None;
    let mut marker = None;
    let mut revision = None;
    let mut id = None;
    let mut name = None;
    let mut sha256 = None;
    for pair in flags.chunks_exact(2) {
        let value = &pair[1];
        match pair[0].as_str() {
            "--memory-mib" if memory.is_none() => {
                memory = Some(value.parse().map_err(|_| invalid())?)
            }
            "--cancel-file" if marker.is_none() => marker = Some(Path::new(value)),
            "--if-revision" if destination.is_some() && revision.is_none() => {
                revision = Some(value.parse().map_err(|_| invalid())?)
            }
            "--id" if destination.is_some() && id.is_none() => id = Some(value.clone()),
            "--name" if destination.is_some() && name.is_none() => name = Some(value.clone()),
            "--sha256" if destination.is_some() && sha256.is_none() => sha256 = Some(value.clone()),
            _ => return Err(invalid()),
        }
    }
    let mut cancelled = || marker.is_some_and(|path| path.symlink_metadata().is_ok());
    let memory = memory.unwrap_or(DENSE_MEMORY_DEFAULT_MIB);
    if let Some(destination) = destination {
        let options = ImportOptions {
            id: id.ok_or_else(invalid)?,
            name: name.ok_or_else(invalid)?,
            sha256: sha256.ok_or_else(invalid)?,
        };
        let revision = revision.ok_or_else(invalid)?;
        let project = ProjectFile::new(destination);
        guard(&project, revision).map_err(|error| error.to_string())?;
        let bytes = read(input, &mut cancelled)?;
        return import(&project, revision, &bytes, memory, options, &mut cancelled)
            .map(Some)
            .map_err(|error| error.to_string());
    }
    let bytes = read(input, &mut cancelled)?;
    preflight_dense_obj(&bytes, memory, cancelled).map(|estimate| Some(json!(estimate)))
}

fn read(input: &str, cancelled: &mut impl FnMut() -> bool) -> Result<Vec<u8>> {
    let read: Box<dyn Read> = if input == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(File::open(input).map_err(|error| error.to_string())?)
    };
    let mut bounded = read.take((DENSE_OBJ_MAX_BYTES + 1) as u64);
    let mut bytes = Vec::new();
    let mut block = [0; 64 * 1024];
    loop {
        if cancelled() {
            return Err("Dense mesh import was cancelled before publication".into());
        }
        let size = bounded
            .read(&mut block)
            .map_err(|error| error.to_string())?;
        if size == 0 {
            break;
        }
        bytes.extend_from_slice(&block[..size]);
    }
    if bytes.len() > DENSE_OBJ_MAX_BYTES {
        return Err(format!(
            "Dense OBJ exceeds the {DENSE_OBJ_MAX_BYTES}-byte upload limit"
        ));
    }
    Ok(bytes)
}

pub(crate) fn guard(project: &ProjectFile, revision: u64) -> std::result::Result<(), ProjectError> {
    let current = project.read()?.revision;
    if current != revision {
        return Err(ProjectError::Conflict {
            current_revision: current,
        });
    }
    Ok(())
}

pub(crate) fn import(
    project: &ProjectFile,
    revision: u64,
    bytes: &[u8],
    memory_mib: usize,
    options: ImportOptions,
    cancelled: &mut impl FnMut() -> bool,
) -> std::result::Result<Value, ProjectError> {
    let prepared = PreparedDenseMesh::prepare(
        bytes,
        &options.sha256,
        options.id,
        options.name,
        memory_mib,
        &mut *cancelled,
    )
    .map_err(ProjectError::InvalidEdit)?;
    let object_id = prepared.object_id().to_owned();
    let estimate = prepared.estimate().clone();
    let saved = project.update_cancellable(
        revision,
        ProjectEdit::SculptDense(Box::new(prepared)),
        cancelled,
    )?;
    let scene = saved
        .document
        .inspect_sculpt_scene()
        .map_err(ProjectError::InvalidEdit)?;
    let object = scene
        .objects
        .iter()
        .find(|object| object.id == object_id)
        .expect("new dense Sculpt object");
    Ok(json!({"revision":saved.revision,"object":object,"estimate":estimate}))
}
