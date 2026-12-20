use std::{collections::BTreeMap, path::Path};

use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, SMART_SOURCE_MAX_BYTES, SmartStackMode,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

const PLACE: &str = "place-smart-stack";
const PREVIEW: &str = "preview-smart-stack";
const SET: &str = "set-smart-stack-mode";
pub(crate) const VERBS: &[&str] = &[PLACE, PREVIEW, SET];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (files, extra, behavior) = match verb {
        PLACE => (
            " IMAGE IMAGE [IMAGE ...]",
            " [--x X] [--y Y]",
            "Places 2 to 12 selected PNG or JPEG exposures, up to 8 MiB total, in one embedded Smart Object. Exposures remain individually editable and are aligned at the top left.",
        ),
        PREVIEW => (
            "",
            " [--output PNG|-]",
            "Renders the selected mode at the embedded source size without editing. Provide --output to write a new PNG or stream it to stdout.",
        ),
        SET => (
            "",
            "",
            "Applies the selected mode to all linked instances of this embedded source in an undoable edit. Use none to restore the normal source composite.",
        ),
        _ => return None,
    };
    let mut arguments = vec![
        argument("project", "project-file", true),
        argument("id", "layer-id", true),
    ];
    let mut options = vec![
        json!({"name":"--mode","type":"enum","required":true,"values":SmartStackMode::ALL}),
        option("if-revision", "nonnegative-integer", true),
    ];
    if verb == PLACE {
        arguments.push(json!({"name":"images","type":"file-list","required":true,"min_items":2,"max_items":12}));
        options.extend([option("x", "number", false), option("y", "number", false)]);
    }
    if verb == PREVIEW {
        options.push(option("output", "new-png-file-or-stdout", false));
    }
    let example = match verb {
        PLACE => {
            "liris photo place-smart-stack exposures.json scene first.png second.png third.png --mode median --if-revision 0"
        }
        PREVIEW => {
            "liris photo preview-smart-stack exposures.json scene --mode mean --if-revision 1 --output mean.png"
        }
        _ => "liris photo set-smart-stack-mode exposures.json scene --mode mean --if-revision 1",
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris photo {verb} PROJECT ID{files} --mode MODE --if-revision N{extra}"),
        "arguments":arguments, "options":options, "examples":[example], "behavior":behavior,
        "statistics":{"standard_deviation":"Color spread in original channel units","variance":"Squared spread in normalized channel units","entropy":"Diversity of values relative to the contributor count","skewness":"Asymmetry shown around mid-gray, with brighter values indicating a bright tail","kurtosis":"Strength of occasional extreme samples"},
        "sampling":"Visible ungrouped Normal-blend raster sources contribute independently through their transforms and masks. Nonzero-alpha samples count equally. The statistical modes make covered pixels opaque and leave uncovered pixels transparent."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, id, rest @ ..] = args else {
        return Err("Specify a Photo project and a Smart Object layer ID".into());
    };
    let boundary = rest
        .iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(rest.len());
    let (files, rest) = rest.split_at(boundary);
    if !rest.len().is_multiple_of(2) {
        return Err("Each Smart Object stack option requires a value".into());
    }
    let mut flags = BTreeMap::new();
    for pair in rest.chunks_exact(2) {
        if !pair[0].starts_with("--") || flags.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err("Invalid or duplicate Smart Object stack option".into());
        }
    }
    let mode = SmartStackMode::parse(flags.remove("--mode").ok_or("Provide --mode")?)?;
    let revision = flags
        .remove("--if-revision")
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("Provide a valid --if-revision")?;
    let project = ProjectFile::new(file);
    let x = coordinate(&mut flags, verb, "--x")?;
    let y = coordinate(&mut flags, verb, "--y")?;
    let output = if verb == PREVIEW {
        flags.remove("--output")
    } else {
        None
    };
    if let Some(flag) = flags.keys().next() {
        return Err(format!("Unknown Smart Object stack option {flag}"));
    }
    if verb == PLACE {
        if !(2..=12).contains(&files.len()) || files.iter().any(|file| file == "-") {
            return Err("Choose 2 to 12 PNG or JPEG files".into());
        }
    } else if !files.is_empty() {
        return Err("Unexpected image filenames".into());
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == PREVIEW {
        let bytes = snapshot.document.smart_stack_preview(id, mode)?;
        if let Some(path) = output {
            if path == "-" {
                return crate::write_binary_stdout(&bytes);
            }
            snapshot
                .write_smart_stack_preview(Path::new(path), &bytes)
                .map_err(|error| error.to_string())?;
        }
        return Ok(Some(
            json!({"revision":revision, "stack_mode":mode, "bytes":bytes.len(), "output":output}),
        ));
    }
    let edit = if verb == PLACE {
        let mut images = Vec::new();
        let mut remaining = SMART_SOURCE_MAX_BYTES;
        for file in files {
            let bytes = super::read_input(file, remaining, "stack exposure")?;
            remaining -= bytes.len();
            images.push(bytes);
        }
        let images: Vec<_> = images.iter().map(Vec::as_slice).collect();
        ProjectEdit::place_smart_stack(&images, mode, id, x, y)
            .map_err(|error| error.to_string())?
    } else {
        ProjectEdit::Batch(
            EditBatch::try_from(vec![
                json!({"op":"set_smart_stack_mode","id":id,"mode":mode}),
            ])
            .map_err(|error| error.to_string())?,
        )
    };
    let saved = project
        .update(Some(revision), edit)
        .map_err(|error| error.to_string())?;
    let mut report = saved.document.inspect_smart_object(id)?;
    report["revision"] = json!(saved.revision);
    Ok(Some(report))
}

fn coordinate(flags: &mut BTreeMap<&str, &str>, verb: &str, key: &str) -> Result<f64> {
    if verb != PLACE {
        return Ok(0.0);
    }
    flags
        .remove(key)
        .map(|value| finite_number(value, key))
        .transpose()
        .map(|value| value.unwrap_or(0.0))
}
