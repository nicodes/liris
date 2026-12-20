use std::{collections::BTreeMap, path::Path};

use liris::{
    LAYER_COMP_EXPORT_MAX_BYTES, LAYER_COMP_EXPORT_MAX_PIXELS, LayerCompExportOptions,
    ProjectError, ProjectFile,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(super) const PLAN: &str = "plan-layer-comp-export";
pub(super) const EXPORT: &str = "export-layer-comps";

pub(super) fn describe(verb: &str) -> Option<Value> {
    let mut options = vec![
        option("if-revision", "nonnegative-integer", true),
        option("options", "layer-comp-export-options-json", false),
    ];
    let path = if verb == EXPORT {
        options.push(option("directory", "new-directory", false));
        options.push(option("zip", "new-zip-file-or-stdout", false));
        " (--directory NEW_DIRECTORY | --zip ZIP|-)"
    } else {
        ""
    };
    let example = if verb == EXPORT {
        " --zip designs.zip"
    } else {
        ""
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris photo {verb} PROJECT --if-revision N{path} [--options JSON]"),
        "arguments":[argument("project","project-file",true)],
        "options":options,
        "examples":[format!("liris photo {verb} design.json --if-revision 3{example}")],
        "behavior":"Export flattened PNG or JPEG images in composition panel order. The plan reports filenames and missing, skipped or locked objects without rendering. The current artwork, selected composition and working state stay unchanged.",
        "selection":"Omit ids for all saved compositions, set active_only for the last applied composition, or provide unique ids. Unknown IDs and portable filename collisions are refused.",
        "example_options":{"ids":["cover","night"],"index":true,"prefix":"Board proofs","comments":true,"format":"png"},
        "outputs":"A directory must be new. A ZIP contains the same flat filenames without replacing an existing file. JPEG accepts optional quality from 1 through 100.",
        "maximum_bytes":LAYER_COMP_EXPORT_MAX_BYTES,
        "maximum_pixels":LAYER_COMP_EXPORT_MAX_PIXELS
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, flags @ ..] = args else {
        return Err("Specify a native Photo project".into());
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Provide a value for every Layer Comp export option".into());
    }
    let mut flags_map = BTreeMap::new();
    for pair in flags.chunks_exact(2) {
        if flags_map
            .insert(pair[0].as_str(), pair[1].as_str())
            .is_some()
        {
            return Err(format!("Repeated Layer Comp export option {}", pair[0]));
        }
    }
    let revision = flags_map
        .remove("--if-revision")
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("Layer Comp export requires --if-revision")?;
    let options: LayerCompExportOptions = flags_map
        .remove("--options")
        .map(|raw| {
            serde_json::from_str(raw)
                .map_err(|error| format!("Invalid Layer Comp export options: {error}"))
        })
        .transpose()?
        .unwrap_or_default();
    let output = if verb == EXPORT {
        match (flags_map.remove("--directory"), flags_map.remove("--zip")) {
            (Some(path), None) if path != "-" => Some((path, false)),
            (None, Some(path)) => Some((path, true)),
            _ => return Err("Choose one new --directory or --zip output path".into()),
        }
    } else {
        None
    };
    if let Some(flag) = flags_map.keys().next() {
        return Err(format!("Unknown Layer Comp export option {flag}"));
    }

    let stem = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Compositions");
    let snapshot = ProjectFile::new(path)
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let result = match output {
        None => {
            let entries = snapshot.document.plan_layer_comp_export(&options, stem)?;
            json!({"revision":revision,"files":entries})
        }
        Some((path, false)) => {
            let entries = snapshot
                .write_layer_comp_directory(Path::new(path), &options, stem)
                .map_err(|error| error.to_string())?;
            json!({"revision":revision,"output":path,"files":entries})
        }
        Some(("-", true)) => {
            return crate::write_binary_stdout(&snapshot.document.export_layer_comp_zip(
                &options,
                stem,
                || false,
            )?);
        }
        Some((path, true)) => {
            let bytes = snapshot
                .write_layer_comp_zip(Path::new(path), &options, stem)
                .map_err(|error| error.to_string())?;
            json!({"revision":revision,"output":path,"bytes":bytes})
        }
    };
    Ok(Some(result))
}
