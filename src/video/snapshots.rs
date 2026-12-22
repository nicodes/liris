use std::path::Path;

use liris::{
    Artboard, ProjectError, ProjectFile, VIDEO_SNAPSHOT_MAX_BYTES, VideoFrameSnapshot,
    VideoSnapshotView,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source, write_binary_stdout};

pub(crate) const VERBS: &[&str] = &[
    "take-frame-snapshot",
    "inspect-frame-snapshot",
    "compare-frame-snapshot",
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let frame = option("frame", "zero-based-global-frame", true);
    let revision = option("if-revision", "nonnegative-integer", true);
    let board = option("board", "artboard-id", false);
    let project = argument("project", "project-file", true);
    let input = argument("snapshot", "snapshot-file-or-stdin", true);
    let (syntax, arguments, flags, example) = match verb {
        "take-frame-snapshot" => (
            "PROJECT OUTPUT.json|- --frame N --if-revision N [--board ID]",
            vec![
                project,
                argument("output", "new-snapshot-file-or-stdout", true),
            ],
            vec![frame, revision, board],
            "shot.json reference.json --frame 4 --if-revision 2",
        ),
        "inspect-frame-snapshot" => ("SNAPSHOT.json|-", vec![input], vec![], "reference.json"),
        "compare-frame-snapshot" => (
            "PROJECT SNAPSHOT.json|- OUTPUT.png|- --frame N --if-revision N [--board ID] [--view wipe|difference] [--wipe PERCENT]",
            vec![
                project,
                input,
                argument("output", "new-png-file-or-stdout", true),
            ],
            vec![
                frame,
                revision,
                board,
                option("view", "wipe|difference", false),
                option("wipe", "integer-0..100", false),
            ],
            "shot.json reference.json difference.png --frame 6 --view difference --if-revision 3",
        ),
        _ => return None,
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris video {verb} {syntax}"),"arguments":arguments,"options":flags,
            "examples":[format!("liris video {verb} {example}")],"read_only":true,
            "scope":"Capture native SDR composited 8-bit sRGBA at up to 1920 × 1080, with proportional downsampling above that size. Version 1 JSON carries the PNG with a digest and descriptive frame/revision/board metadata. Inspection validates the file and PNG, without authenticating project provenance. Nothing is saved into a project.",
            "comparison":"Compare equal board dimensions and sampling scale in viewport-local pixels. Wipe displays the reference on the left at 0–100 percent (default 50). Difference shows absolute premultiplied sRGB and coverage deltas on an opaque proof. JSON reports changed pixels, alpha changes and channel statistics. These diagnostic views never affect ordinary exports."
        }),
    )
}

pub(crate) fn view(mode: Option<&str>, wipe: Option<&str>) -> Result<VideoSnapshotView> {
    match (mode.unwrap_or("wipe"), wipe) {
        ("wipe", wipe) => {
            let percent = wipe
                .unwrap_or("50")
                .parse()
                .map_err(|_| "Use an integer wipe percentage from 0 through 100")?;
            if percent > 100 {
                return Err("Use an integer wipe percentage from 0 through 100".into());
            }
            Ok(VideoSnapshotView::Wipe { percent })
        }
        ("difference", None) => Ok(VideoSnapshotView::Difference),
        _ => Err("Select wipe or difference. Wipe percentage applies to wipe view only".into()),
    }
}

fn read(file: &str) -> Result<VideoFrameSnapshot> {
    if file != "-"
        && !std::fs::metadata(file)
            .map_err(|error| error.to_string())?
            .is_file()
    {
        return Err("Choose a local snapshot file or stdin".into());
    }
    VideoFrameSnapshot::read(&read_source(
        file,
        VIDEO_SNAPSHOT_MAX_BYTES,
        "Video snapshot",
    )?)
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    if verb == VERBS[1] {
        let [file] = args else {
            return Err("Supply a snapshot file or stdin".into());
        };
        return Ok(Some(read(file)?.inspect()));
    }
    let take = verb == VERBS[0];
    let (path, input, output, flags) = if take {
        let [path, output, flags @ ..] = args else {
            return Err("Supply a project and snapshot output".into());
        };
        (path, None, output, flags)
    } else {
        let [path, input, output, flags @ ..] = args else {
            return Err("Supply a project, snapshot input and new PNG output".into());
        };
        (path, Some(input), output, flags)
    };
    let (mut frame, mut revision, mut board, mut mode, mut wipe) = (None, None, None, None, None);
    for args in flags.chunks(2) {
        match args {
            [flag, value] if flag == "--frame" && frame.is_none() => {
                frame = Some(super::frame_number(value)?)
            }
            [flag, value] if flag == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse().map_err(|_| "Invalid revision")?)
            }
            [flag, value]
                if flag == "--board" && board.is_none() && Artboard::is_valid_id(value) =>
            {
                board = Some(value.as_str())
            }
            [flag, value] if !take && flag == "--view" && mode.is_none() => {
                mode = Some(value.as_str())
            }
            [flag, value] if !take && flag == "--wipe" && wipe.is_none() => {
                wipe = Some(value.as_str())
            }
            _ => return Err("Unexpected, invalid or repeated Video snapshot option".into()),
        }
    }
    let frame = frame.ok_or("Supply --frame")?;
    let revision = revision.ok_or("Supply --if-revision")?;
    let saved = ProjectFile::new(path)
        .read()
        .map_err(|error| error.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    if let Some(input) = input {
        let snapshot = read(input)?;
        let (report, png) = saved.document.compare_video_snapshot(
            &snapshot,
            revision,
            frame,
            board,
            view(mode, wipe)?,
        )?;
        if output == "-" {
            return write_binary_stdout(&png);
        }
        saved
            .write_monitor_png(Path::new(output), &png)
            .map_err(|error| error.to_string())?;
        return Ok(Some(report));
    }
    let snapshot = saved.document.take_video_snapshot(revision, frame, board)?;
    if output == "-" {
        return write_binary_stdout(&snapshot.to_json()?);
    }
    if !Path::new(output)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err("Snapshot output must end with .json or use stdout".into());
    }
    snapshot.write_new(Path::new(output))?;
    Ok(Some(snapshot.inspect()))
}
