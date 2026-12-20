use std::{
    io::{self, Read},
    path::Path,
};

use liris::{EditBatch, PhotoMaskEffectApply, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "list-mask-effects",
    "save-mask-effect",
    "rename-mask-effect",
    "delete-mask-effect",
    "preview-mask-effect",
    "apply-mask-effect",
];

pub(crate) fn describe(verb: &str) -> Value {
    let list = verb == "list-mask-effects";
    let preview = verb == "preview-mask-effect";
    let example = match verb {
        "save-mask-effect" => {
            r#"{"id":"light-shaft","name":"Light shaft","source":{"photo":"cedar","mask":"west"},"fields":["exposure"]}"#
        }
        "rename-mask-effect" => r#"{"id":"light-shaft","name":"Evening light"}"#,
        "delete-mask-effect" => r#"{"id":"light-shaft"}"#,
        _ => {
            r#"{"effect":"light-shaft","targets":[{"photo":"dune","mask":"reflection"}],"fields":["exposure"]}"#
        }
    };
    let spec = if list {
        String::new()
    } else {
        format!(" --spec '{example}'")
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if !list {
        options.push(option("spec", "mask-effect-json-or-stdin", true));
    }
    if preview {
        options.extend([
            option("photo", "reviewed-target-photo-id", false),
            option("view", "before-or-result", false),
            option("output", "new-png-file-or-stdout", false),
        ]);
    }
    json!({
        "verb":verb,
        "syntax":format!("liris photo {verb} PROJECT --if-revision N{}{}",if list {""} else {" --spec JSON|-"},
            if preview {" [--photo ID --view before|result --output OUTPUT.png|-]"} else {""}),
        "arguments":[argument("project","project-file",true)],
        "options":options,
        "fields":["exposure","saturation","shadows"],
        "behavior":"Save captures chosen values from a saved local mask. Apply patches only selected fields on existing saved masks. Omit fields on apply to use every field in the effect. Geometry, global development and the other local settings are preserved. Preview reports exact before/after field values.",
        "limits":{"presets":liris::PHOTO_MASK_EFFECT_MAX_PRESETS,"targets":liris::PHOTO_MASK_EFFECT_MAX_TARGETS},
        "examples":[format!("liris photo {verb} library.json --if-revision 4{spec}")],
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, flags @ ..] = args else {
        return Err("Provide the Photo project".into());
    };
    let (mut revision, mut spec, mut photo, mut view, mut output) = (None, None, None, None, None);
    let pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Supply a value for each mask effect option".into());
    }
    for pair in pairs {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            "--spec" if spec.is_none() && verb != "list-mask-effects" => {
                spec = Some(pair[1].as_str())
            }
            "--photo" if photo.is_none() && verb == "preview-mask-effect" => {
                photo = Some(pair[1].as_str())
            }
            "--view" if view.is_none() && verb == "preview-mask-effect" => {
                view = Some(pair[1].as_str())
            }
            "--output" if output.is_none() && verb == "preview-mask-effect" => {
                output = Some(pair[1].as_str())
            }
            _ => return Err(format!("Unknown or repeated option {:?}", pair[0])),
        }
    }
    let expected = revision.ok_or("Specify --if-revision N")?;
    let file = ProjectFile::new(project);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != expected {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "list-mask-effects" {
        let mut result = snapshot.document.photo_mask_effects();
        result["revision"] = json!(expected);
        return Ok(Some(result));
    }
    let spec = spec.ok_or("Specify --spec JSON or --spec -")?;
    let mut input = Vec::new();
    if spec == "-" {
        io::stdin()
            .lock()
            .take(8193)
            .read_to_end(&mut input)
            .map_err(|error| error.to_string())?;
    }
    let input = if spec == "-" {
        input.as_slice()
    } else {
        spec.as_bytes()
    };
    if input.len() > 8192 {
        return Err("Mask effect specifications must fit in 8 KiB".into());
    }
    let spec: Value = serde_json::from_slice(input)
        .map_err(|error| format!("Invalid mask effect specification: {error}"))?;
    if verb == "preview-mask-effect" {
        let request: PhotoMaskEffectApply =
            serde_json::from_value(spec).map_err(|error| error.to_string())?;
        if let (Some(photo), Some(view @ ("before" | "result")), Some(output)) =
            (photo, view, output)
        {
            let png = snapshot.document.render_photo_mask_effect_preview(
                &request,
                photo,
                view == "before",
            )?;
            if output == "-" {
                return crate::write_binary_stdout(&png);
            }
            crate::jpeg_cli::check_extension(output, false)?;
            liris::write_photo_action_preview(Path::new(output), &png)
                .map_err(|error| error.to_string())?;
            return Ok(Some(
                json!({"revision":expected,"bytes":png.len(),"photo":photo,"view":view}),
            ));
        }
        if photo.is_some() || view.is_some() || output.is_some() {
            return Err("Specify --photo ID, --view before|result and --output together".into());
        }
        let mut result = snapshot.document.preview_photo_mask_effect(&request)?;
        result["revision"] = json!(expected);
        return Ok(Some(result));
    }
    let command = if verb == "apply-mask-effect" {
        json!({"op":"apply_photo_mask_effect","request":spec})
    } else {
        let mut edit = spec
            .as_object()
            .cloned()
            .ok_or("Expected a mask effect object")?;
        if edit.contains_key("action") {
            return Err("The verb determines the effect action".into());
        }
        let action = match verb {
            "save-mask-effect" => "save",
            "rename-mask-effect" => "rename",
            _ => "delete",
        };
        edit.insert("action".into(), json!(action));
        json!({"op":"edit_photo_mask_effect","edit":edit})
    };
    let batch = EditBatch::try_from(vec![command]).map_err(|error| error.to_string())?;
    let after = file
        .update(Some(expected), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let mut result = after.document.photo_mask_effects();
    result["revision"] = json!(after.revision);
    Ok(Some(result))
}
