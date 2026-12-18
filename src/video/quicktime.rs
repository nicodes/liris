use std::path::Path;

use liris::{
    AnimationOptions, JPEG_DEFAULT_QUALITY, MOV_MAX_BYTES, ProResOptions, ProResProfile, Snapshot,
};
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
        "maximum_frames":liris::MOVIE_MAX_FRAMES,"maximum_total_pixels":liris::ANIMATION_MAX_PIXELS,
        "audio":{"values":AUDIO_MODES,"default":"auto"},"quality":jpeg_cli::quality_info()})
}

pub(crate) fn prores_help() -> Value {
    let availability = match liris::CodecTools::discover() {
        Ok(_) => json!({"available":true,"encoder":"prores_ks","checked":"executables only"}),
        Err(reason) => json!({"available":false,"reason":reason}),
    };
    json!({
        "format":"prores","extension":"mov","media_type":"video/quicktime",
        "profiles":ProResProfile::VALUES,"default_profile":"hq",
        "alpha_profiles":["4444","4444xq"],"default_alpha":false,
        "color":"SDR Rec. 709 with limited-range Y′CbCr",
        "audio":{"values":AUDIO_MODES,"default":"auto","codec":"pcm_s24le","channels":2},
        "limits":{"bytes":MOV_MAX_BYTES,"frames":liris::MOVIE_MAX_FRAMES,"total_pixels":liris::ANIMATION_MAX_PIXELS},
        "behavior":"Use --format prores and a .mov filename or -. Saved ranges use inclusive picture frames and exact audio sample boundaries. Requires local FFmpeg with prores_ks and FFprobe.",
        "availability":availability
    })
}

pub(crate) fn render_prores(
    snapshot: &Snapshot,
    target: &str,
    options: AnimationOptions<'_>,
    export: ProResOptions,
    captions: Option<&str>,
) -> Result<Option<Value>> {
    if target != "-" && !has_extension(target) {
        return Err("ProRes output requires a .mov filename or -".into());
    }
    export.validate(options.background)?;
    if target == "-" {
        let (bytes, _) = liris::CodecTools::discover()?.render_prores(
            &snapshot.document,
            options,
            export,
            captions,
            || false,
        )?;
        return write_binary_stdout(&bytes);
    }
    let audio =
        snapshot
            .document
            .mov_audio_track(options.from, options.to, export.include_audio)?;
    let report = snapshot
        .write_prores(Path::new(target), options, export, captions)
        .map_err(|error| error.to_string())?;
    let mut result = json!(report);
    result["revision"] = json!(snapshot.revision);
    result["output"] = json!(target);
    result["format"] = json!("prores");
    result["video_codec"] = json!("prores");
    result["profile"] = json!(export.profile);
    result["alpha"] = json!(export.alpha);
    result["scale"] = json!(options.scale);
    result["audio_track"] = audio.map_or(Value::Null, |track| {
        json!({
            "codec":"pcm_s24le","bit_depth":24,"channels":track.channels,
            "sample_rate":track.sample_rate,"sample_frames":track.sample_frames
        })
    });
    if let Some(board) = options.board {
        result["board"] = json!(board);
    }
    if let Some(track) = captions {
        result["burn_captions"] = json!(track);
    }
    Ok(Some(result))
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
        "maximum_frames":liris::MOVIE_MAX_FRAMES,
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
