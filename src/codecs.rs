//! Optional local MP4, AAC and ProRes exchange. Native project files remain self-contained.
mod decode;
mod encode;
pub(crate) mod episode;
pub(crate) mod episode_delivery;
pub(crate) mod footage;
mod guard;
pub(crate) mod process;
mod prores;
mod proxy;
mod recording;
pub(crate) use recording::{missing_recording_audio, recording_audio_warning};
mod recording_preview;
pub use encode::Mp4Options;
pub use prores::{ProResOptions, ProResProfile};

pub use guard::guard_media_tools;

use std::{path::PathBuf, process::Command};

use serde_json::{Value, json};

use crate::{Document, MOV_IMPORT_MAX_BYTES};

/// Maximum encoded MP4 or QuickTime input size, in bytes.
pub const CODEC_INPUT_MAX_BYTES: usize = MOV_IMPORT_MAX_BYTES;

/// Options of the FFmpeg `scale` filter that fit a picture into a box and keep its shape,
/// also if its pixels are not square. `setsar=1` must follow the filter. FFmpeg 7.1 has the
/// option `reset_sar` for this, but many systems have an older version.
fn fit_scale(width: &str, height: &str, multiple: u32) -> String {
    let side = |own: &str, from_other: String| {
        format!("min(trunc({own}/{multiple})\\,round({from_other}/{multiple}))*{multiple}")
    };
    format!(
        "w={}:h={}",
        side(width, format!("({height})*dar")),
        side(height, format!("({width})/dar")),
    )
}

/// Paths to media tools selected from the host environment.
pub struct CodecTools {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl CodecTools {
    /// Identifies compatible local H.264 container structure without loading a codec.
    pub fn is_h264_container(bytes: &[u8]) -> bool {
        bytes.len() <= CODEC_INPUT_MAX_BYTES
            && crate::mov_import::check_local_codec_container(bytes, true).is_ok()
    }

    /// Resolves configured absolute paths, falling back to absolute PATH entries.
    pub fn discover() -> Result<Self, String> {
        let missing = "Compressed media requires local ffmpeg and ffprobe. Install them on PATH or set LIRIS_FFMPEG and LIRIS_FFPROBE to absolute executable paths.";
        Ok(Self {
            ffmpeg: process::executable("LIRIS_FFMPEG", "ffmpeg").ok_or(missing)?,
            ffprobe: process::executable("LIRIS_FFPROBE", "ffprobe").ok_or(missing)?,
        })
    }

    /// Describes executable discovery without invoking either tool.
    pub fn availability() -> Value {
        match Self::discover() {
            Ok(_) => json!({"available":true,"video_codec":"h264","audio_codec":"aac"}),
            Err(reason) => json!({"available":false,"reason":reason}),
        }
    }

    fn ffmpeg(&self) -> Command {
        let mut command = Command::new(&self.ffmpeg);
        command.env_remove("FFREPORT");
        command.args([
            "-hide_banner",
            "-v",
            "error",
            "-nostdin",
            "-max_alloc",
            "134217728",
            "-filter_threads",
            "1",
        ]);
        command
    }

    fn ffprobe(&self) -> Command {
        let mut command = Command::new(&self.ffprobe);
        command.env_remove("FFREPORT");
        command.args(["-hide_banner", "-v", "error", "-max_alloc", "134217728"]);
        command
    }
}

/// Prepared compressed movie, with the editable document and source timing report.
pub struct CodecMovie {
    pub document: Document,
    pub report: Value,
}

/// Prepared standalone AAC recording and its source report.
pub struct CodecAudio {
    pub wav: Vec<u8>,
    pub report: Value,
}

#[cfg(test)]
mod tests;
