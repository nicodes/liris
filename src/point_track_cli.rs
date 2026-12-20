use liris::{PointTrackRequest, ProjectEdit, ProjectFile};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "point-track-frame",
    "preview-point-track",
    "apply-point-track",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    source: String,
    board: String,
    frame: u32,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let options =
        r#"{"source":"footage","board":"main","anchor":0,"point":[26,25],"from":0,"through":8}"#;
    let (behavior, example) = match verb {
        "point-track-frame" => (
            "Write the isolated source frame as PNG to stdout. Point coordinates use this image's top-left pixel origin.",
            r#"liris video point-track-frame footage.json '{"source":"footage","board":"main","frame":0}' --if-revision 2 > source.png"#.to_owned(),
        ),
        "preview-point-track" => (
            "Review a bounded point track, loss or ambiguity, and optional editable position keys. Leaves the project unchanged.",
            format!("liris video {verb} footage.json '{{\"options\":{options}}}' --if-revision 2"),
        ),
        "apply-point-track" => (
            "Apply a complete reviewed trajectory as editable linear X/Y keys in one guarded change.",
            format!("liris video {verb} footage.json '{{\"options\":{options},\"application\":{{\"mode\":\"follow\",\"target\":\"caption\"}}}}' --if-revision 2"),
        ),
        _ => return None,
    };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT JSON --if-revision N"),
        "behavior":behavior,
        "arguments":[argument("project","project-file",true),argument("options","json-object",true)],
        "options":[option("if-revision","nonnegative-integer",true)],
        "examples":[example],
        "range":"Zero-based inclusive from and through frames, with an anchor within the range",
        "application":{"follow":{"mode":"follow","target":"caption","align":false},"stabilize":{"mode":"stabilize"}},
        "replacement":"Inspect replace_frames and set replace:true to replace selected X/Y keys. Outside-frame motion is guarded.",
        "max_frames": liris::POINT_TRACK_MAX_FRAMES
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, input, guard, revision] = args else {
        return Err("Point tracking expects PROJECT JSON --if-revision N".into());
    };
    if guard != "--if-revision" {
        return Err("Point tracking requires --if-revision".into());
    }
    let revision = revision
        .parse::<u64>()
        .map_err(|_| "Expected a nonnegative revision")?;
    if input.len() > 4096 {
        return Err("Point tracking options are limited to 4096 bytes".into());
    }
    let project = ProjectFile::new(path);
    if verb == "point-track-frame" {
        let options: Frame = serde_json::from_str(input)
            .map_err(|error| format!("Invalid frame options: {error}"))?;
        let png = project
            .point_track_frame(revision, &options.source, &options.board, options.frame)
            .map_err(|error| error.to_string())?;
        return write_binary_stdout(&png);
    }
    let request: PointTrackRequest = serde_json::from_str(input)
        .map_err(|error| format!("Invalid point track request: {error}"))?;
    if verb == "preview-point-track" {
        let plan = project
            .preview_point_track(revision, &request)
            .map_err(|error| error.to_string())?;
        Ok(Some(json!({"revision":revision,"plan":plan})))
    } else {
        let snapshot = project
            .update(Some(revision), ProjectEdit::PointTrack(request))
            .map_err(|error| error.to_string())?;
        Ok(Some(json!({"revision":snapshot.revision})))
    }
}
