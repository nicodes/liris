use std::path::Path;

use liris::{EditBatch, MaskRefinement, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

const PREVIEW: &str = "preview-mask-refinement";
pub(crate) const VERBS: &[&str] = &[PREVIEW, "refine-mask"];

pub(crate) fn describe(verb: &str) -> Value {
    let mut options = vec![
        option("spec", "mask-refinement-json", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    let preview = verb == PREVIEW;
    if preview {
        options.extend([
            option("view", "before-or-result", false),
            option("output", "new-png-file-or-stdout", false),
        ]);
    }
    let extra = if preview {
        " [--output PNG|- [--view before|result]]"
    } else {
        ""
    };
    let proof = if preview {
        " --output reviewed.png"
    } else {
        ""
    };
    json!({
        "verb":verb,"syntax":format!("liris photo {verb} PROJECT LAYER --spec JSON --if-revision N{extra}"),
        "arguments":[argument("project","project-file",true),argument("layer","layer-id",true)],
        "options":options,
        "read_only":preview,
        "examples":[format!("liris photo {verb} portrait.json image --spec '{{\"kind\":\"expand\",\"radius\":2,\"footprint\":\"round\"}}' --if-revision 1{proof}")],
        "operations":[{"kind":"expand","radius":2},{"kind":"contract","radius":2},{"kind":"border","radius":2},{"kind":"invert"}],
        "scope":"Refine stored white-alpha raster mask coverage in layer-local pixels. Proof PNG is opaque grayscale. Source image, feather, density and enabled state are kept.",
        "coverage":"Outside the mask is transparent. Square uses maximum for Expand and minimum for Contract. Round weights neighboring samples with a one-pixel radial ramp (complemented for Contract). Border subtracts contracted from expanded coverage. Invert complements stored coverage. No thresholding is applied.",
        "limits":{"pixels":liris::MASK_REFINE_MAX_PIXELS,"square_radius":liris::MASK_REFINE_MAX_RADIUS,"round_radius":liris::MASK_REFINE_MAX_ROUND_RADIUS,"work":"Large round operations can exceed the pixel work budget. Square has linear work independent of radius."}
    })
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, id, flags @ ..] = args else {
        return Err("Provide the Photo project and raster layer ID".into());
    };
    let (mut revision, mut spec, mut output, mut view) = (None, None, None, None);
    for pair in flags.chunks(2) {
        match pair {
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [flag, value] if flag == "--spec" && spec.is_none() => spec = Some(value.as_str()),
            [flag, value] if verb == PREVIEW && flag == "--output" && output.is_none() => {
                output = Some(value.as_str())
            }
            [flag, value] if verb == PREVIEW && flag == "--view" && view.is_none() => {
                view = Some(value.as_str())
            }
            _ => return Err("Unknown, repeated, or missing mask refinement option".into()),
        }
    }
    let index = match (view, output) {
        (Some("before"), Some(_)) => 0,
        (Some("result"), Some(_)) | (None, _) => 1,
        _ => return Err("--view requires --output and must be before or result".into()),
    };
    if let Some(path) = output.filter(|path| *path != "-")
        && !Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("png"))
    {
        return Err("Choose a new .png proof path or stdout".into());
    }
    let revision = revision.ok_or("Mask refinement requires --if-revision N")?;
    let spec = spec.ok_or("Provide --spec JSON")?;
    if spec.len() > 1024 {
        return Err("Mask refinement specification exceeds 1 KiB".into());
    }
    let operation: MaskRefinement =
        serde_json::from_str(spec).map_err(|error| error.to_string())?;
    let file = ProjectFile::new(project);
    let snapshot = file.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let id = if id == "@selection" {
        let state = snapshot.document.inspect();
        state["selection"]
            .as_str()
            .ok_or("No layer selected")?
            .to_owned()
    } else {
        id.clone()
    };
    let preview = snapshot
        .document
        .preview_mask_refinement(&id, operation, output.is_some())?;
    if let (Some(output), Some(proof)) = (output, preview.proof) {
        if output == "-" {
            return crate::write_binary_stdout(&proof[index]);
        }
        liris::write_photo_action_preview(Path::new(output), &proof[index])
            .map_err(|error| error.to_string())?;
    }
    let changed = preview.report.changed();
    let revision = if verb == PREVIEW {
        revision
    } else {
        let edit = json!({"op":"refine_mask","id":id,"operation":operation});
        let batch = EditBatch::try_from(vec![edit]).map_err(|error| error.to_string())?;
        file.update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?
            .revision
    };
    Ok(Some(
        json!({"revision":revision,"changed":changed,"report":preview.report}),
    ))
}
