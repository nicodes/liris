use std::path::Path;

use liris::{
    ANIMATION_MAX_FRAMES, GIF_MAX_FPS, PNG_MAX_DIMENSION, PNG_MAX_PIXELS, SPRITE_SHEET_MAX_PADDING,
    SPRITE_SHEET_MAX_ZIP_BYTES, Snapshot, SpriteSheetOptions,
};
use serde_json::{Value, json};

use crate::{Result, scale_value, write_binary_stdout};

pub(super) const FORMAT: &str = "sprite-sheet";

pub(crate) fn columns(value: &str) -> Result<u32> {
    super::frame_number(value)
        .ok()
        .filter(|columns| (1..=ANIMATION_MAX_FRAMES).contains(columns))
        .ok_or_else(|| {
            format!("Sprite sheet columns must be an integer from 1 to {ANIMATION_MAX_FRAMES}")
        })
}

pub(crate) fn padding(value: &str) -> Result<u32> {
    super::frame_number(value)
        .ok()
        .filter(|padding| *padding <= SPRITE_SHEET_MAX_PADDING)
        .ok_or_else(|| {
            format!("Sprite sheet padding must be an integer from 0 to {SPRITE_SHEET_MAX_PADDING}")
        })
}

pub(crate) fn help() -> Value {
    json!({
        "format":FORMAT,
        "output":"Use a .png filename to create the PNG and a sibling .json file. Use .zip or - for a ZIP with sheet.png and sheet.json. Existing files are protected.",
        "range":"Exports every frame in an inclusive zero-based range. Omitted bounds use the full timeline.",
        "columns":{"minimum":1,"maximum":ANIMATION_MAX_FRAMES,"default":"ceiling of square root of exported frame count","clamped_to_frame_count":true},
        "padding":{"minimum":0,"maximum":SPRITE_SHEET_MAX_PADDING,"default":0,"unit":"pixel gap between frames"},
        "metadata":"TexturePacker JSON with untrimmed frame rectangles named by the output stem and absolute one-based frame number. Frame durations are expressed in milliseconds with playback capped at 50 fps.",
        "frame_fields":["frame","rotated","trimmed","spriteSourceSize","sourceSize","duration"],
        "meta_fields":["app","version","frameRate","image","format","scale","size"],
        "paired_file_response":["revision","format","output","sidecar","width","height","frame_width","frame_height","columns","rows","padding","frames","from","to","fps","png_bytes","json_bytes","scale","board"],
        "zip_file_response":["revision","format","output","bytes","scale","board"],
        "zip_entries":["sheet.png","sheet.json"],
        "maximum_playback_fps":GIF_MAX_FPS,
        "maximum_dimension":PNG_MAX_DIMENSION,
        "maximum_pixels":PNG_MAX_PIXELS,
        "maximum_zip_bytes":SPRITE_SHEET_MAX_ZIP_BYTES
    })
}

pub(crate) fn render(
    snapshot: &Snapshot,
    target: &str,
    options: SpriteSheetOptions<'_>,
) -> Result<Option<Value>> {
    if target == "-" {
        return write_binary_stdout(&snapshot.document.render_sprite_sheet_zip(options)?);
    }
    let path = Path::new(target);
    let extension = path.extension().and_then(|extension| extension.to_str());
    let mut report = match extension {
        Some(extension) if extension.eq_ignore_ascii_case("png") => {
            let sheet = snapshot
                .write_sprite_sheet(path, options)
                .map_err(|e| e.to_string())?;
            let mut result = json!(sheet);
            result["sidecar"] = json!(path.with_extension("json"));
            result
        }
        Some(extension) if extension.eq_ignore_ascii_case("zip") => {
            let bytes = snapshot
                .write_sprite_sheet_zip(path, options)
                .map_err(|e| e.to_string())?;
            json!({"bytes":bytes})
        }
        _ => return Err("Sprite sheet output requires a .png or .zip filename or -".into()),
    };
    report["revision"] = json!(snapshot.revision);
    report["output"] = json!(target);
    report["format"] = json!(FORMAT);
    report["scale"] = scale_value(options.animation.scale);
    if let Some(board) = options.animation.board {
        report["board"] = json!(board);
    }
    Ok(Some(report))
}
