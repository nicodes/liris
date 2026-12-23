use liris::{ProjectError, ProjectFile, ScopeAlpha, VIDEO_SCOPE_MAX_COLUMNS};
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) fn describe(verb: &str) -> Option<Value> {
    (verb=="read-scopes").then(||json!({
        "verb":verb,
        "syntax":"liris video read-scopes PROJECT --frame FRAME --if-revision N [--board ID] [--columns N] [--alpha visible|opaque]",
        "arguments":[argument("project","project-file",true)],
        "options":[option("frame","zero-based-global-frame",true),option("if-revision","nonnegative-integer",true),
            option("board","artboard-id",false),option("columns","integer 1..128",false),option("alpha","visible|opaque",false)],
        "examples":["liris video read-scopes clip.json --frame 12 --columns 64 --alpha visible --if-revision 5"],
        "requires_revision":true,"read_only":true,
        "scope":"Measure the native saved RGBA8 composition after layer effects and clip grading. Full-range sRGB code values 0–255 and rounded Rec.709 luma on encoded channels. Visible includes each pixel with nonzero alpha once, measured as straight color. Opaque requires alpha 255. No matte or caption burn-in. Counts at 0 and 255 indicate output endpoints, not source or gamut clipping.",
        "limits":{"sample_width":1920,"sample_height":1080,"waveform_columns":VIDEO_SCOPE_MAX_COLUMNS,"levels":256},
        "waveform":"Each outer array index is a left-to-right horizontal bin. Inner indices are luma levels 0–255. Columns map by floor(x * columns / sample width). Alpha counts always describe the whole rendered sample."
    }))
}

pub(crate) fn alpha(value: &str) -> Result<ScopeAlpha> {
    match value {
        "visible" => Ok(ScopeAlpha::Visible),
        "opaque" => Ok(ScopeAlpha::Opaque),
        _ => Err("Scope alpha policy must be visible or opaque".into()),
    }
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [path, flags @ ..] = args else {
        return Err("Supply a video project".into());
    };
    let (mut frame, mut revision, mut board, mut columns, mut coverage) =
        (None, None, None, None, None);
    for pair in flags.chunks(2) {
        match pair {
            [name, value] if name == "--frame" && frame.is_none() => {
                frame = Some(super::frame_number(value)?)
            }
            [name, value] if name == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [name, value] if name == "--board" && board.is_none() => board = Some(value.as_str()),
            [name, value] if name == "--columns" && columns.is_none() => {
                columns = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| "Invalid waveform columns")?,
                )
            }
            [name, value] if name == "--alpha" && coverage.is_none() => {
                coverage = Some(alpha(value)?)
            }
            _ => return Err(super::refused_option("read-scopes", flags, &pair[0])),
        }
    }
    let revision = revision.ok_or("Supply --if-revision")?;
    let frame = frame.ok_or("Supply --frame")?;
    let saved = ProjectFile::new(path).read().map_err(|e| e.to_string())?;
    if saved.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: saved.revision,
        }
        .to_string());
    }
    let scopes = saved.document.read_video_scopes(
        frame,
        board,
        columns.unwrap_or(64),
        coverage.unwrap_or_default(),
    )?;
    Ok(Some(json!({"revision":revision,"scopes":scopes})))
}
