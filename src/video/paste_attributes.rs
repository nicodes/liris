use liris::{
    ClipGradePreset, GRADE_PRESET_MAX_BYTES, ProjectEdit, ProjectFile, VideoAttributePaste,
};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-paste-attributes", "paste-attributes"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let applying = verb == VERBS[1];
    let extra = if applying {
        "--plan TOKEN"
    } else {
        "[--proof TARGET]"
    };
    Some(json!({"verb":verb,
        "syntax":format!("liris video {verb} PROJECT (--spec JSON | --preset FILE|- --target ID [--target ID …]) --if-revision N {extra}"),
        "arguments":[argument("project","project-file",true)],
        "options":[option("spec","picture-attributes-json",false),option("preset","version-1-grade-json-or-stdin",false),option("target","repeatable-target-id",false),option("if-revision","nonnegative-integer",true),
            if applying {option("plan","reviewed-token",true)} else {option("proof","selected-target-id",false)}],
        "examples":[format!(r#"liris video {verb} scene.json --spec '{{"source":"lead","targets":["echo","tail"],"groups":["framing","opacity"]}}' --if-revision 5 {}"#,
            if applying {r#"--plan "$plan""#} else {"--proof echo"})],
        "requires_revision":true,
        "scope":"Transfer static framing, opacity, blend and grade from one saved ordinary picture clip to up to 24 explicit targets. Framing needs equal source aspect ratios. Keyed properties, dependent transforms, multicam and locked targets are refused. Source bytes, timing, linked audio, masks, effects and unselected properties stay in place. A portable preset supplies just the grade group. The optional proof composites the first frame of one selected target before and after the proposed paste. Apply requires the reviewed plan and is one Undo."
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, flags @ ..] = args else {
        return Err("Supply the video project".into());
    };
    let applying = verb == VERBS[1];
    let (mut spec, mut revision, mut plan, mut proof) = (None, None, None, None);
    let mut preset = None;
    let mut targets = Vec::new();
    for item in flags.chunks(2) {
        match item {
            [key, value] if key == "--spec" && spec.is_none() && value.len() <= 8192 => {
                spec = Some(
                    serde_json::from_str::<VideoAttributePaste>(value)
                        .map_err(|e| format!("Invalid attribute selection: {e}"))?,
                )
            }
            [key, value] if key == "--preset" && preset.is_none() => preset = Some(value.as_str()),
            [key, value] if key == "--target" => targets.push(value.clone()),
            [key, value] if key == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [key, value]
                if key == "--plan"
                    && applying
                    && plan.is_none()
                    && value.len() == 64
                    && value.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                plan = Some(value.clone())
            }
            [key, value] if key == "--proof" && !applying && proof.is_none() => {
                proof = Some(value.as_str())
            }
            _ => return Err("Unexpected, repeated or invalid attribute paste option".into()),
        }
    }
    let revision = revision.ok_or("Supply --if-revision")?;
    let spec = match (spec, preset, targets.is_empty()) {
        (Some(spec), None, true) => spec,
        (None, Some(path), false) => {
            let bytes = crate::read_source(path, GRADE_PRESET_MAX_BYTES, "clip grade preset")?;
            VideoAttributePaste::from_preset(ClipGradePreset::from_json(&bytes)?, targets)
        }
        _ => return Err("Supply --spec or --preset with explicit --target IDs".into()),
    };
    let project = ProjectFile::new(path);
    if applying {
        let token = plan.ok_or("Supply the reviewed --plan from preview-paste-attributes")?;
        let saved = project
            .update(
                Some(revision),
                ProjectEdit::PasteVideoAttributes(spec, token),
            )
            .map_err(|e| e.to_string())?;
        Ok(Some(json!({"action":verb,"revision":saved.revision})))
    } else {
        project
            .preview_video_attribute_paste(revision, &spec, proof)
            .map(Some)
            .map_err(|e| e.to_string())
    }
}
