use std::path::Path;

use liris::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, AnimationOptions, LOTTIE_MAX_BYTES, LottieMode,
    PNG_MAX_DIMENSION, PNG_MAX_PIXELS, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, write_binary_stdout};

pub(crate) const MODES: &[&str] = &["vector", "frames"];

pub(crate) fn mode(value: &str) -> Result<LottieMode> {
    match value {
        "vector" => Ok(LottieMode::Vector),
        "frames" => Ok(LottieMode::Frames),
        _ => Err("Lottie mode must be vector or frames".into()),
    }
}

pub(crate) fn help() -> Value {
    json!({
        "format":"lottie",
        "media_type":"application/json",
        "mode":{"values":MODES,"default":"vector"},
        "vector":"Exports supported editable vector shapes. If an effect or layer is incompatible, choose --lottie-mode frames for rasterized output.",
        "vector_limits":"Use frames mode for groups, masks, raster artwork, gradients, editable text, non-normal blending, and unsupported transforms. Text can also be outlined for vector export.",
        "frames":"Renders each selected frame with the shared renderer and embeds PNG images in the JSON.",
        "range":"Exports the full timeline or the inclusive zero-based --from/--to range, with local output frame zero at the selected start. Both modes are silent.",
        "output":"Use a .json filename or - for raw Lottie JSON on stdout. File export refuses existing destinations.",
        "maximum_bytes":LOTTIE_MAX_BYTES,
        "maximum_frames":ANIMATION_MAX_FRAMES,
        "maximum_frame_dimension":PNG_MAX_DIMENSION,
        "maximum_frame_pixels":PNG_MAX_PIXELS,
        "maximum_total_frame_pixels":ANIMATION_MAX_PIXELS,
        "file_response":["revision","output","format","mode","width","height","from","to","frames","fps","bytes","scale","board"]
    })
}

pub(crate) fn render(
    snapshot: &Snapshot,
    target: &str,
    options: AnimationOptions<'_>,
    mode: LottieMode,
) -> Result<Option<Value>> {
    if target == "-" {
        return write_binary_stdout(&snapshot.document.render_lottie(options, mode)?);
    }
    let path = Path::new(target);
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    {
        return Err("Lottie output requires a .json filename or -".into());
    }
    let summary = snapshot
        .write_lottie(path, options, mode)
        .map_err(|error| error.to_string())?;
    let mut report = json!(summary);
    report["revision"] = json!(snapshot.revision);
    report["output"] = json!(target);
    report["format"] = json!("lottie");
    report["mode"] = json!(match mode {
        LottieMode::Vector => "vector",
        LottieMode::Frames => "frames",
    });
    report["scale"] = json!(options.scale);
    if let Some(board) = options.board {
        report["board"] = json!(board);
    }
    Ok(Some(report))
}
