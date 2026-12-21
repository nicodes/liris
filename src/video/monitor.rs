use std::path::Path;

use liris::{MonitorChannel, ProjectError, ProjectFile, VideoMonitorOptions};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &["read-frame-monitor", "render-frame-monitor"];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let rendering = verb == VERBS[1];
    let mut args = vec![argument("project", "project-file", true)];
    if rendering {
        args.push(argument("output", "new-png-file-or-stdout", true));
    }
    let output = if rendering { " OUTPUT.png|-" } else { "" };
    Some(json!({
        "verb":verb,
        "syntax":format!("liris video {verb} PROJECT{output} --frame FRAME --if-revision N [--board ID] [--view MODE] [--exposure STOPS] [--colorized true|false] [--point X,Y]"),
        "arguments":args,
        "options":[option("frame","zero-based-global-frame",true),option("if-revision","nonnegative-integer",true),
            option("board","artboard-id",false),option("view","rgb|rgb-straight|alpha|red|green|blue",false),
            option("exposure","-6..6-stops",false),option("colorized","true|false",false),option("point","zero-based-sample-x,y",false)],
        "examples":[format!("liris video {verb} shot.json{} --frame 4 --view green --colorized true --point 12,9 --if-revision 6",
            if rendering {" monitor.png"} else {""})],
        "requires_revision":true,"read_only":true,
        "scope":"Inspect the native composited SDR frame at up to 1920 × 1080. RGB keeps source alpha. RGB straight and isolated RGB channels are opaque diagnostics; colorized assigns the isolated channel to its original primary. Alpha is an opaque coverage display. Fully transparent pixels have no recoverable straight RGB. Monitor exposure scales linear-light color through the sRGB transfer function and never affects the project, clip grades or normal exports.",
    }))
}

pub(crate) fn channel(value: &str) -> Result<MonitorChannel> {
    serde_json::from_value(json!(value)).map_err(|_| "Unknown monitor channel".into())
}

pub(crate) fn point(value: &str) -> Result<[u32; 2]> {
    let (x, y) = value
        .split_once(',')
        .ok_or("Monitor point needs sample X,Y")?;
    Ok([
        x.parse()
            .map_err(|_| "Monitor X must be a nonnegative integer")?,
        y.parse()
            .map_err(|_| "Monitor Y must be a nonnegative integer")?,
    ])
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, args @ ..] = args else {
        return Err("Supply a video project".into());
    };
    let rendering = verb == VERBS[1];
    let (output, flags) = if rendering {
        let [output, flags @ ..] = args else {
            return Err("Supply a new PNG path or stdout".into());
        };
        (Some(Path::new(output)), flags)
    } else {
        (None, args)
    };
    let (mut frame, mut revision, mut board, mut view, mut exposure, mut tint, mut xy) =
        (None, None, None, None, None, None, None);
    for pair in flags.chunks(2) {
        match pair {
            [name, value] if name == "--frame" && frame.is_none() => {
                frame = Some(super::frame_number(value)?)
            }
            [name, value] if name == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [name, value] if name == "--board" && board.is_none() => board = Some(value.as_str()),
            [name, value] if name == "--view" && view.is_none() => view = Some(channel(value)?),
            [name, value] if name == "--exposure" && exposure.is_none() => {
                exposure = Some(finite_number(value, "monitor exposure")?)
            }
            [name, value] if name == "--colorized" && tint.is_none() => {
                tint = Some(
                    value
                        .parse::<bool>()
                        .map_err(|_| "Use --colorized true or false")?,
                )
            }
            [name, value] if name == "--point" && xy.is_none() => xy = Some(point(value)?),
            _ => return Err("Unexpected or repeated frame monitor option".into()),
        }
    }
    let frame = frame.ok_or("Supply --frame")?;
    let revision = revision.ok_or("Supply --if-revision")?;
    let saved = ProjectFile::new(path).read().map_err(|e| e.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    let options = VideoMonitorOptions {
        view: view.unwrap_or_default(),
        exposure: exposure.unwrap_or(0.0),
        colorized: tint.unwrap_or(false),
    };
    let (report, png) = saved
        .document
        .video_monitor(frame, board, options, xy, rendering)?;
    let mut result = json!({"revision":revision,"monitor":report});
    if let Some((path, png)) = output.zip(png) {
        if path == Path::new("-") {
            return write_binary_stdout(&png);
        }
        saved
            .write_monitor_png(path, &png)
            .map_err(|e| e.to_string())?;
        result["bytes"] = json!(png.len());
        result["output"] = json!(path);
    }
    Ok(Some(result))
}
