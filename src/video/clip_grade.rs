use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{ClipGradeEdit, EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

pub(crate) const VERBS: &[&str] = &[
    "read-clip-grade",
    "preview-clip-grade",
    "set-clip-grade",
    "export-clip-grade",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    if verb == "export-clip-grade" {
        return Some(json!({"verb":verb,
            "syntax":"liris video export-clip-grade PROJECT CLIP --name NAME --if-revision N",
            "arguments":[argument("project","project-file",true),argument("clip","ordinary-timed-raster-id",true)],
            "options":[option("name","preset-display-name",true),option("if-revision","nonnegative-integer",true)],
            "examples":["liris video export-clip-grade take.json shot --name 'Window light' --if-revision 3 > window.json"],
            "scope":"Emit portable version 1 SDR settings as JSON. Apply in any project through preview-paste-attributes and paste-attributes with --preset and explicit --target IDs.",
            "requires_revision":true
        }));
    }
    let read = verb == VERBS[0];
    let preview = verb == VERBS[1];
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    let mut suffix = String::new();
    if !read {
        options.extend([
            option("exposure", "stops -4..4", false),
            option("contrast", "percent -100..100", false),
            option("saturation", "percent 0..200", false),
            option("reset", "true", false),
        ]);
        suffix.push_str(
            " [--exposure STOPS] [--contrast PERCENT] [--saturation PERCENT] [--reset true]",
        );
    }
    if preview {
        options.push(option("frame", "absolute-active-frame", false));
        suffix.push_str(" [--frame FRAME]");
    }
    Some(json!({
        "verb":verb,"syntax":format!("liris video {verb} PROJECT CLIP --if-revision N{suffix}"),
        "arguments":[argument("project","project-file",true),argument("clip","ordinary-timed-raster-id",true)],
        "options":options,
        "examples":[format!("liris video {verb} take.json shot --if-revision 3{}",if read {""} else {" --exposure 0.5 --saturation 85"})],
        "requires_revision":true,
        "scope":"Grade one ordinary top-level timed raster clip using linear-light SDR exposure, contrast and saturation. Unspecified fields retain their saved values. Reset removes the grade. Grade is applied to source RGB before layer opacity, masks, blend and whole-stack adjustments. Preview includes the composited frame as base64 PNG. Time-sampled PNG and movie exports use the same processing; editable timeline exchange refuses saved grades. Media, alpha, trims and linked audio remain intact.",
        "limits":{"grade_source_pixels":liris::MULTICAM_MAX_PIXELS,"exposure":[-4,4],"contrast":[-100,100],"saturation":[0,200]}
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, id, flags @ ..] = args else {
        return Err("Supply the video project and clip ID".into());
    };
    if verb == "export-clip-grade" {
        let [first, a, second, b] = flags else {
            return Err("Provide --name NAME and --if-revision N".into());
        };
        let (name, revision) = match (first.as_str(), second.as_str()) {
            ("--name", "--if-revision") => (a, b),
            ("--if-revision", "--name") => (b, a),
            _ => return Err("Provide --name NAME and --if-revision N".into()),
        };
        let revision = revision.parse::<u64>().map_err(|_| "Invalid revision")?;
        let saved = ProjectFile::new(path).read().map_err(|e| e.to_string())?;
        if saved.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: saved.revision,
            }
            .to_string());
        }
        let preset = saved.document.export_clip_grade(id, name)?;
        return serde_json::to_value(preset)
            .map(Some)
            .map_err(|e| e.to_string());
    }
    let mut edit = ClipGradeEdit {
        id: id.clone(),
        exposure: None,
        contrast: None,
        saturation: None,
        reset: false,
    };
    let mut revision = None;
    let mut frame = None;
    let editing = verb != VERBS[0];
    for pair in flags.chunks(2) {
        match pair {
            [key, value] if key == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [key, value] if key == "--frame" && verb == VERBS[1] && frame.is_none() => {
                frame = Some(super::frame_number(value)?)
            }
            [key, value] if key == "--exposure" && editing && edit.exposure.is_none() => {
                edit.exposure = Some(finite_number(value, "exposure")?)
            }
            [key, value] if key == "--contrast" && editing && edit.contrast.is_none() => {
                edit.contrast = Some(finite_number(value, "contrast")?)
            }
            [key, value] if key == "--saturation" && editing && edit.saturation.is_none() => {
                edit.saturation = Some(finite_number(value, "saturation")?)
            }
            [key, value] if key == "--reset" && value == "true" && editing && !edit.reset => {
                edit.reset = true
            }
            _ => return Err("Unexpected, invalid or repeated clip grade option".into()),
        }
    }
    let revision = revision.ok_or("Clip grade requires --if-revision")?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(|e| e.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let report = match verb {
        "read-clip-grade" => {
            json!({"revision":revision,"clip":snapshot.document.read_clip_grade(id)?})
        }
        "preview-clip-grade" => {
            let (report, png) = snapshot.document.preview_clip_grade(&edit, frame)?;
            json!({"revision":revision,"clip":report,"png":STANDARD.encode(png)})
        }
        "set-clip-grade" => {
            let mut change = serde_json::to_value(edit).map_err(|e| e.to_string())?;
            change["op"] = json!("set_clip_grade");
            let batch = EditBatch::try_from(vec![change]).map_err(|e| e.to_string())?;
            let saved = project
                .update(Some(revision), ProjectEdit::Batch(batch))
                .map_err(|e| e.to_string())?;
            json!({"revision":saved.revision,"clip":saved.document.read_clip_grade(id)?})
        }
        _ => unreachable!(),
    };
    Ok(Some(report))
}
