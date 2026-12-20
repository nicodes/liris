use liris::{ProjectEdit, ProjectFile, SceneDetectionEdit, SceneDetectionOptions};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-scene-detection", "apply-scene-detection"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (behavior, input) = match verb {
        "preview-scene-detection" => (
            "Inspect scene cut candidates against original embedded footage without saving changes.",
            r#"{"layer":"footage","sensitivity":50,"min_shot_frames":6}"#,
        ),
        "apply-scene-detection" => (
            "Apply selected reviewed cuts as editable splits, timeline markers or both in one guarded edit.",
            r#"{"options":{"layer":"footage"},"cuts":[12,30],"output":"split"}"#,
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT JSON --if-revision N"),
        "behavior":behavior,
        "arguments":[argument("project","project-file",true),argument("options","json-object",true)],
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} footage.json '{input}' --if-revision 4")],
        "outputs":["split","markers","split-and-markers"],
        "range":"Optional from and through are inclusive zero-based timeline frames inside the clip. Source frames are zero-based.",
        "segments":"The full visible clip divided at every proposed cut, with exclusive timeline_end and source_end. Only chosen cuts are applied.",
        "markers":"Markers are on the timeline. Each marker comment records the original embedded source frame.",
        "limits":"One ordinary forward embedded MOV or image sequence. Up to 128 cuts, sensitivity 0–100 and 1–1024 minimum shot frames.",
        "linked_audio":"Picture and linked sound are split together. Cuts inside linked fades, locked tracks and ambiguous timing are refused.",
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, input, guard, revision] = args else {
        return Err("Scene detection expects PROJECT JSON --if-revision N".into());
    };
    if guard != "--if-revision" || input.len() > 4096 {
        return Err(
            "Scene detection requires --if-revision and JSON no larger than 4096 bytes".into(),
        );
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    let project = ProjectFile::new(path);
    if verb == "preview-scene-detection" {
        let options: SceneDetectionOptions = serde_json::from_str(input)
            .map_err(|error| format!("Invalid scene detection options: {error}"))?;
        let plan = project
            .preview_scene_detection(revision, &options)
            .map_err(|error| error.to_string())?;
        Ok(Some(json!({"revision":revision,"plan":plan})))
    } else {
        let edit: SceneDetectionEdit = serde_json::from_str(input)
            .map_err(|error| format!("Invalid scene detection edit: {error}"))?;
        let receipt = json!({"cuts":edit.cuts,"output":edit.output});
        let saved = project
            .update(Some(revision), ProjectEdit::SceneDetection(edit))
            .map_err(|error| error.to_string())?;
        Ok(Some(json!({"revision":saved.revision,"applied":receipt})))
    }
}
