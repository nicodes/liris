use std::{
    fs::File,
    io::{Read, Seek},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

use super::{CodecTools, process::io_error};
use crate::recordings::RecordingSource;

const SIZE_LIMIT_ERROR: &str = "Proxy encoding exceeded the cache byte limit";

impl CodecTools {
    /// Encodes a local recording directly between the verified and private cache descriptors.
    pub(crate) fn encode_recording_proxy(
        &self,
        source: &RecordingSource,
        input: &mut File,
        output: &File,
        byte_limit: u64,
        mut poll: impl FnMut(u64, u64) -> Result<(), String>,
    ) -> Result<(), String> {
        input.rewind().map_err(io_error)?;
        let mut command = self.ffmpeg();
        command.args([
            "-nostats",
            "-progress",
            "pipe:2",
            "-copyts",
            "-start_at_zero",
            "-protocol_whitelist",
            "fd",
            "-f",
            "mov",
            "-enable_drefs",
            "0",
            "-use_absolute_path",
            "0",
            "-threads",
            "1",
            "-max_pixels",
            "100000000",
            "-i",
            "fd:",
            "-map",
            &format!("0:{}", source.video_stream_index),
        ]);
        if let Some(audio) = &source.audio {
            command.args([
                "-map",
                &format!("0:{}", audio.stream_index),
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-ar",
                "48000",
                "-ac",
                "2",
            ]);
        } else {
            command.arg("-an");
        }
        command.args([
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-vf",
            &format!(
                "scale={},setsar=1",
                super::fit_scale("min(960\\,iw)", "min(540\\,ih)", 2)
            ),
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "24",
            "-pix_fmt",
            "yuv420p",
            "-threads:v",
            "1",
            "-fps_mode:v",
            "passthrough",
            "-enc_time_base:v",
            "demux",
            "-video_track_timescale",
            &source.time_base.denominator.to_string(),
            "-avoid_negative_ts",
            "disabled",
            "-fs",
            &byte_limit.to_string(),
            "-f",
            "mp4",
            "-protocol_whitelist",
            "fd",
            "fd:",
        ]);
        let mut child = command
            .stdin(Stdio::from(input.try_clone().map_err(io_error)?))
            .stdout(Stdio::from(output.try_clone().map_err(io_error)?))
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io_error)?;
        let stderr = child.stderr.take().expect("proxy encoder progress pipe");
        let position = AtomicU64::new(0);
        thread::scope(|scope| {
            let reader = scope.spawn(|| read_progress(stderr, &position));
            let result = loop {
                let result = (|| {
                    let size = output.metadata().map_err(io_error)?.len();
                    if size >= byte_limit {
                        return Err(SIZE_LIMIT_ERROR.to_owned());
                    }
                    poll(position.load(Ordering::Relaxed), size)?;
                    child.try_wait().map_err(io_error)
                })();
                match result {
                    Ok(Some(status)) => break Ok(status),
                    Ok(None) => thread::sleep(Duration::from_millis(50)),
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(error);
                    }
                }
            };
            let diagnostic = reader.join().unwrap_or_default();
            if !result?.success() {
                return Err(format!(
                    "Local FFmpeg could not encode a recording proxy{diagnostic}"
                ));
            }
            Ok(())
        })
    }
}

fn read_progress(mut input: impl Read, position: &AtomicU64) -> String {
    let mut buffer = [0; 4096];
    let mut line = Vec::with_capacity(256);
    let mut diagnostic = String::new();
    let mut line_limit = false;
    while let Ok(n) = input.read(&mut buffer) {
        if n == 0 {
            break;
        }
        for &byte in &buffer[..n] {
            if byte == b'\n' {
                if !line_limit && let Ok(line) = std::str::from_utf8(&line) {
                    if let Some(time) = line
                        .strip_prefix("out_time_us=")
                        .and_then(|time| time.parse().ok())
                    {
                        position.store(time, Ordering::Relaxed);
                    } else if line.starts_with('[') || line.starts_with("Error") {
                        diagnostic = format!(" ({})", line.trim());
                    }
                }
                line.clear();
                line_limit = false;
            } else if line.len() < 1024 {
                line.push(byte);
            } else {
                line_limit = true;
            }
        }
    }
    diagnostic
}
