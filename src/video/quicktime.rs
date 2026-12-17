use std::path::Path;

use liris::{AnimationOptions, JPEG_DEFAULT_QUALITY, MOV_MAX_BYTES, Snapshot};
use serde_json::{Value, json};

use crate::{Result, jpeg_cli, write_binary_stdout};

pub(crate) const AUDIO_MODES: &[&str] = &["auto", "none"];

pub(crate) fn audio(value: &str) -> Result<bool> {
    match value {
        "auto" => Ok(true),
        "none" => Ok(false),
        _ => Err("QuickTime audio must be auto or none".into()),
    }
}

pub(crate) fn has_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mov"))
}

pub(crate) fn has_mp4_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"))
}

pub(crate) fn mp4_help() -> Value {
    json!({"format":"mp4","media_type":"video/mp4","video_codec":"H.264","audio_codec":"AAC-LC",
        "behavior":"Renders an inclusive zero-based range to 8-bit SDR H.264 with optional AAC sound. Use an .mp4 filename or --format mp4 with - for stdout. Requires local FFmpeg with libx264 and FFprobe.",
        "availability":liris::CodecTools::availability(),"maximum_bytes":MOV_MAX_BYTES,
        "audio":{"values":AUDIO_MODES,"default":"auto"},"quality":jpeg_cli::quality_info()})
}

pub(crate) fn help() -> Value {
    json!({
        "format":"mov",
        "media_type":"video/quicktime",
        "video_codec":"Motion JPEG",
        "range":"Inclusive zero-based frame range. Defaults to the full timeline.",
        "quality":jpeg_cli::quality_info(),
        "audio":{"values":AUDIO_MODES,"default":"auto","auto":"Mixes the saved audio session as stereo PCM16 when present.","none":"Exports video only."},
        "background":{"default":"#000000","type":"hex-rgb"},
        "maximum_bytes":MOV_MAX_BYTES,
        "maximum_frames":liris::ANIMATION_MAX_FRAMES,
        "maximum_total_pixels":liris::ANIMATION_MAX_PIXELS,
        "file_response":["revision","output","format","width","height","from","to","frames","bytes","fps","scale","quality","audio","audio_track","board"],
        "audio_track":"Reports the encoded channels, sample_rate, sample_frames and bit_depth, or null for video only.",
        "behavior":"Use a .mov filename or --format mov with - for stdout. Use --board, --scale, --background, --quality, --audio, --from or --to to customize export. QuickTime output requires an existing timeline."
    })
}

pub(crate) fn render(
    snapshot: &Snapshot,
    target: &str,
    options: AnimationOptions<'_>,
    quality: Option<u8>,
    include_audio: Option<bool>,
    burn_captions: Option<&str>,
    compressed: bool,
) -> Result<Option<Value>> {
    let matches_extension = if compressed {
        has_mp4_extension(target)
    } else {
        has_extension(target)
    };
    if target != "-" && !matches_extension {
        return Err(if compressed {
            "MP4 output requires an .mp4 filename or -"
        } else {
            "QuickTime output requires a .mov filename or -"
        }
        .into());
    }
    let quality = quality.unwrap_or(JPEG_DEFAULT_QUALITY);
    let include_audio = include_audio.unwrap_or(true);
    if target == "-" {
        if compressed {
            let (bytes, _) = liris::CodecTools::discover()?.render_mp4(
                &snapshot.document,
                options,
                quality,
                include_audio,
                burn_captions,
                || false,
            )?;
            return write_binary_stdout(&bytes);
        }
        let bytes = match burn_captions {
            Some(track) => snapshot.document.render_mov_with_captions_cancellable(
                options,
                quality,
                include_audio,
                track,
                || false,
            )?,
            None => snapshot
                .document
                .render_mov(options, quality, include_audio)?,
        };
        return write_binary_stdout(&bytes);
    }
    let audio_track = snapshot
        .document
        .mov_audio_track(options.from, options.to, include_audio)?;
    let path = Path::new(target);
    let report = if compressed {
        snapshot.write_mp4(path, options, quality, include_audio, burn_captions)
    } else {
        snapshot.write_mov_with_captions(path, options, quality, include_audio, burn_captions)
    }
    .map_err(|error| error.to_string())?;
    let mut result = json!(report);
    result["revision"] = json!(snapshot.revision);
    result["output"] = json!(target);
    result["format"] = json!(if compressed { "mp4" } else { "mov" });
    result["scale"] = json!(options.scale);
    result["quality"] = json!(quality);
    result["audio"] = json!(if include_audio { "auto" } else { "none" });
    result["audio_track"] = if compressed {
        audio_track.map_or(Value::Null, |audio| json!({"codec":"aac","channels":audio.channels,"sample_rate":audio.sample_rate,"sample_frames":audio.sample_frames}))
    } else {
        json!(audio_track)
    };
    if compressed {
        result["video_codec"] = json!("h264");
    }
    if let Some(track) = burn_captions {
        result["burn_captions"] = json!(track);
    }
    if let Some(board) = options.board {
        result["board"] = json!(board);
    }
    Ok(Some(result))
}
