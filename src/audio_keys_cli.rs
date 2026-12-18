use liris::{AUDIO_KEY_MAX_FRAMES, AudioKeyOptions, AudioKeyRequest, ProjectFile};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-audio-keys", "bake-audio-keys"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (behavior, replace) = match verb {
        "preview-audio-keys" => (
            "Read left, right and combined mean absolute audio levels per video frame and preview editable keys without writing.",
            "",
        ),
        "bake-audio-keys" => (
            "Commit the previewed frames as a single undoable edit. Explicitly allow replacement to overwrite existing keys of the selected property in the range.",
            " [--replace]",
        ),
        _ => return None,
    };
    let mut options = vec![option("if-revision", "nonnegative-integer", true)];
    if !replace.is_empty() {
        options.push(option("replace", "switch", false));
    }
    let example_options = json!({"from":0,"until":30,"target":"beacon","property":"opacity","channel":"both","silence":0,"full":1});
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} FILE OPTIONS_JSON --if-revision N{replace}"),
        "arguments":[argument("file","project-file",true),argument("options","json-object",true)],
        "options":options,
        "behavior":behavior,
        "maximum_frames":AUDIO_KEY_MAX_FRAMES,
        "range":"from inclusive, until exclusive, in video frames",
        "levels":"Mean absolute amplitude in percent, rounded to 0.01. Both averages left and right.",
        "properties":["x","y","opacity","rotation"],
        "channels":["left","right","both"],
        "mapping":"Linear from silence to full. Opacity uses 0..1.",
        "interpolation":"The new keys can change interpolation before and after the range. Other key properties are preserved.",
        "example_options":example_options,
        "examples":[format!("liris video {verb} project.json '{example_options}' --if-revision 8")],
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let (args, replace) = match args {
        [args @ .., flag] if flag == "--replace" && verb == "bake-audio-keys" => (args, true),
        args => (args, false),
    };
    let [file, options, guard, revision] = args else {
        return Err(describe(verb).unwrap()["syntax"]
            .as_str()
            .unwrap()
            .to_string());
    };
    if guard != "--if-revision" {
        return Err("Audio keys require --if-revision".into());
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    let options: AudioKeyOptions = serde_json::from_str(options)
        .map_err(|error| format!("Invalid audio key options: {error}"))?;
    let project = ProjectFile::new(file);
    let request = AudioKeyRequest {
        revision,
        options,
        replace,
    };
    let result = if verb == "preview-audio-keys" {
        let plan = project
            .preview_audio_keys(&request)
            .map_err(|error| error.to_string())?;
        json!({"revision":revision,"plan":plan})
    } else {
        let saved = project
            .accept_audio_keys(request)
            .map_err(|error| error.to_string())?;
        json!({"revision":saved.revision,"action":verb})
    };
    Ok(Some(result))
}
