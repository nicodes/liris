use liris::{LevelCapture, LevelControlEdit, ProjectEdit, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "read-level-controls",
    "preview-level-control",
    "edit-level-controls",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (behavior, example) = match verb {
        "read-level-controls" => (
            "List saved audio level sets, samples and property links.",
            "",
        ),
        "preview-level-control" => (
            "Measure the current stereo mix on a half-open frame range, with no changes to the project.",
            r#" '{"id":"beat","name":"Beat","from":0,"until":24}'"#,
        ),
        "edit-level-controls" => (
            "Capture, rename, remove, edit one level sample, link or unlink one visual property. Captured samples stay at the original frame indices until explicitly edited.",
            r#" '{"action":"capture","id":"beat","name":"Beat","from":0,"until":24}'"#,
        ),
        _ => return None,
    };
    let argument_suffix = if example.is_empty() { "" } else { " JSON" };
    let mut arguments = vec![argument("file", "project-file", true)];
    if !example.is_empty() {
        arguments.push(argument("options", "json-object", true));
    }
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} FILE{argument_suffix} --if-revision N"),
        "behavior":behavior,
        "arguments":arguments,
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[format!("liris video {verb} scene.json{example} --if-revision 5")],
        "channels":["left","right","both"],
        "properties":["x","y","opacity"],
        "limits":{"controls":liris::MAX_LEVEL_CONTROLS,"rows_total":liris::MAX_LEVEL_CONTROL_ROWS,"rows_per_control":liris::AUDIO_KEY_MAX_FRAMES},
        "edits":[
            {"action":"capture","id":"beat","name":"Beat","from":0,"until":24},
            {"action":"sample","id":"beat","frame":10,"channel":"both","value":42},
            {"action":"rename","id":"beat","name":"New name"},
            {"action":"link","layer":"target","property":"opacity","link":{"control":"beat","channel":"both","silence":0.1,"full":1},"replace":false},
            {"action":"unlink","layer":"target","property":"opacity"},
            {"action":"remove","id":"beat"}
        ]
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, params @ .., guard, revision] = args else {
        return Err("Audio level commands require a project and --if-revision".into());
    };
    if guard != "--if-revision" {
        return Err("Audio level commands require --if-revision".into());
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    let project = ProjectFile::new(file);
    let result = match (verb, params) {
        ("read-level-controls", []) => project
            .read_level_controls(revision)
            .map_err(|error| error.to_string())?,
        ("preview-level-control", [options]) => {
            let options: LevelCapture = serde_json::from_str(options)
                .map_err(|error| format!("Invalid level capture: {error}"))?;
            let preview = project
                .preview_level_control(revision, &options)
                .map_err(|error| error.to_string())?;
            json!({"revision":revision,"control":preview})
        }
        ("edit-level-controls", [edit]) => {
            let edit: LevelControlEdit = serde_json::from_str(edit)
                .map_err(|error| format!("Invalid level edit: {error}"))?;
            let saved = project
                .update(Some(revision), ProjectEdit::LevelControls(edit))
                .map_err(|error| error.to_string())?;
            json!({"revision":saved.revision})
        }
        _ => {
            return Err(describe(verb).unwrap()["syntax"]
                .as_str()
                .unwrap()
                .to_owned());
        }
    };
    Ok(Some(result))
}
