use std::{
    fs::{self, File},
    process::Stdio,
};

use serde::Deserialize;

use super::{
    CodecTools,
    process::{Scratch, io_error},
};
use crate::recordings::{RecordingAudio, RecordingRational};

pub(crate) struct Metadata {
    pub duration_us: u64,
    pub start_time_us: i64,
    pub width: u32,
    pub height: u32,
    pub rotation: i16,
    pub time_base: RecordingRational,
    pub fps: RecordingRational,
    pub video_stream_index: u32,
    pub video_pts_bounds: Option<(i64, i64)>,
    pub audio: Option<RecordingAudio>,
    /// The declared end of the audio stream on the absolute 48 kHz clock.
    pub audio_end_sample: Option<i64>,
    pub color: RecordingColor,
    /// Whether the pictures have transparent parts, as in ProRes 4444 with alpha.
    pub alpha: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordingColor {
    pub aspect_ratio: Option<String>,
    pub matrix: Option<String>,
    /// Whether the pictures are stored as red, green and blue, or as gray. Then they need no
    /// matrix, also if the file does not say so.
    pub direct: bool,
    pub range: Option<String>,
    pub primaries: Option<String>,
    pub transfer: Option<String>,
}

impl RecordingColor {
    /// Whether the recording does not say how its values become light. Browsers and many
    /// screen recorders write such files.
    pub(crate) fn untagged(&self) -> bool {
        absent(&self.primaries) || absent(&self.transfer)
    }

    /// Whether the recording needs a color matrix and does not say which.
    pub(crate) fn no_matrix(&self) -> bool {
        absent(&self.matrix) && !self.direct
    }

    /// The same color, with BT.709 in place of a tag that the recording does not have.
    pub(crate) fn or_bt709(&self) -> Self {
        let mut color = self.clone();
        for tag in [&mut color.primaries, &mut color.transfer] {
            if absent(tag) {
                *tag = Some("bt709".into());
            }
        }
        color
    }

    /// The first value that a dissolve between two recordings cannot use: its name, what the
    /// recording has and what is necessary. The matrix and the range can differ, because
    /// each picture is converted to BT.709 limited range before the dissolve.
    pub(crate) fn dissolve_problem(&self) -> Option<(&'static str, &str, &'static str)> {
        let known = |tag: &'static str, value, allowed: &[&str], need| {
            let value = Option::as_deref(value).filter(|value| *value != "unknown")?;
            (!allowed.contains(&value)).then_some((tag, value, need))
        };
        known(
            "pixel aspect ratio",
            &self.aspect_ratio,
            &["1:1", "0:1"],
            "1:1",
        )
        .or_else(|| known("color primaries", &self.primaries, &["bt709"], "bt709"))
        .or_else(|| {
            known(
                "color transfer",
                &self.transfer,
                &["bt709", "iec61966-2-1"],
                "bt709 or iec61966-2-1 (sRGB)",
            )
        })
        .or_else(|| {
            known(
                "color matrix",
                &self.matrix,
                &["bt709", "smpte170m", "bt470bg", "gbr"],
                "bt709, smpte170m, bt470bg or gbr",
            )
        })
    }

    pub(crate) fn normalized_tags(&self) -> Result<(u16, u16), String> {
        let primaries = match self.primaries.as_deref() {
            None | Some("unknown") => 2,
            Some("bt709") => 1,
            Some("bt470m") => 4,
            Some("bt470bg") => 5,
            Some("smpte170m") => 6,
            Some("smpte240m") => 7,
            Some("film") => 8,
            Some("bt2020") => 9,
            Some("smpte428") => 10,
            Some("smpte431") => 11,
            Some("smpte432") => 12,
            Some("jedec-p22" | "ebu3213") => 22,
            _ => return Err("Dissolve cannot preserve the source color primaries".into()),
        };
        let transfer = match self.transfer.as_deref() {
            None | Some("unknown") => 2,
            Some("bt709") => 1,
            Some("gamma22" | "bt470m") => 4,
            Some("gamma28" | "bt470bg") => 5,
            Some("smpte170m") => 6,
            Some("smpte240m") => 7,
            Some("linear") => 8,
            Some("log100") => 9,
            Some("log316") => 10,
            Some("iec61966-2-4") => 11,
            Some("bt1361e") => 12,
            Some("iec61966-2-1") => 13,
            Some("bt2020-10") => 14,
            Some("bt2020-12") => 15,
            Some("smpte2084") => 16,
            Some("smpte428") => 17,
            Some("arib-std-b67") => 18,
            _ => return Err("Dissolve cannot preserve the source color transfer".into()),
        };
        Ok((primaries, transfer))
    }
}

fn absent(tag: &Option<String>) -> bool {
    matches!(tag.as_deref(), None | Some("unknown"))
}

#[derive(Deserialize)]
struct Probe {
    format: Format,
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Format {
    duration: String,
    start_time: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    index: u32,
    codec_type: String,
    start_pts: Option<i64>,
    duration_ts: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
    time_base: String,
    avg_frame_rate: String,
    sample_aspect_ratio: Option<String>,
    pix_fmt: Option<String>,
    color_space: Option<String>,
    color_range: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
    disposition: Option<Disposition>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Deserialize)]
struct Disposition {
    attached_pic: u8,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<i16>,
}

impl Stream {
    fn end_pts(&self) -> Option<i64> {
        let duration = self.duration_ts?.try_into().ok()?;
        self.start_pts?.checked_add_unsigned(duration)
    }

    fn audio_end_sample(&self) -> Option<i64> {
        let base = rational(&self.time_base).ok()?;
        if base.numerator == 0 || base.denominator == 0 {
            return None;
        }
        let ticks = i128::from(self.end_pts()?)
            * i128::from(base.numerator)
            * i128::from(crate::recordings::RECORDING_PREVIEW_RATE);
        let denominator = i128::from(base.denominator);
        i64::try_from(
            ticks.div_euclid(denominator) + i128::from(ticks.rem_euclid(denominator) != 0),
        )
        .ok()
    }
}

impl CodecTools {
    pub(crate) fn transcription_wav(
        &self,
        scratch: &Scratch,
        file: &File,
        stream: u32,
        start_us: u64,
        length_us: u64,
    ) -> Result<std::path::PathBuf, String> {
        let timestamp = |us| format!("{}.{:06}", us / 1_000_000, us % 1_000_000);
        let output = scratch.path("speech.wav");
        let input = Stdio::from(file.try_clone().map_err(io_error)?);
        let mut command = self.ffmpeg();
        command
            .args([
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
                "-ss",
                &timestamp(start_us),
                "-i",
                "fd:",
                "-map",
                &format!("0:{stream}"),
                "-t",
                &timestamp(length_us),
                "-vn",
                "-sn",
                "-dn",
                "-ac",
                "1",
                "-af",
                "aresample=16000:async=1:first_pts=0",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
                "-f",
                "wav",
                "-y",
            ])
            .arg(&output);
        let limit = (length_us / 1_000 + 1) * 32 + 8192;
        scratch.run_with_input(
            &mut command,
            None,
            Some((&output, limit)),
            input,
            &mut || false,
        )?;
        if fs::metadata(&output).map_err(io_error)?.len() < 80 {
            return Err("Recording chunk has no decodable audio".into());
        }
        Ok(output)
    }

    pub(crate) fn probe_recording(&self, file: &File) -> Result<Metadata, String> {
        self.probe_recording_cancellable(file, &mut || false)
    }

    pub(crate) fn probe_recording_cancellable(
        &self,
        file: &File,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Metadata, String> {
        let scratch = Scratch::new()?;
        let report = scratch.path("recording.json");
        let mut command = self.ffprobe();
        command.args([
            "-protocol_whitelist", "fd",
            "-f", "mov",
            "-enable_drefs", "0",
            "-use_absolute_path", "0",
            "-threads", "1",
            "-max_pixels", "100000000",
            "-probesize", "5000000",
            "-analyzeduration", "5000000",
            "-show_format", "-show_streams",
            "-show_entries",
            "format=duration,start_time:stream=index,codec_type,width,height,time_base,start_pts,duration_ts,avg_frame_rate,sample_aspect_ratio,pix_fmt,color_space,color_range,color_primaries,color_transfer,sample_rate,channels:stream_disposition=attached_pic:stream_side_data=rotation",
            "-of", "json",
            "-i", "fd:",
        ]);
        let input = Stdio::from(file.try_clone().map_err(io_error)?);
        scratch
            .probe(&mut command, (&report, 128 * 1024), input, cancelled)
            .map_err(|error| format!("Cannot probe local recording with ffprobe: {error}"))?;
        let parsed: Probe = serde_json::from_slice(&fs::read(report).map_err(io_error)?)
            .map_err(|_| "Missing or invalid ffprobe recording metadata")?;
        let video = parsed
            .streams
            .iter()
            .find(|stream| {
                stream.codec_type == "video"
                    && stream
                        .disposition
                        .as_ref()
                        .is_none_or(|flags| flags.attached_pic == 0)
            })
            .ok_or("Recording has no video stream")?;
        let audio_stream = parsed
            .streams
            .iter()
            .find(|stream| stream.codec_type == "audio");
        let audio = audio_stream
            .map(|stream| -> Result<RecordingAudio, String> {
                Ok(RecordingAudio {
                    stream_index: stream.index,
                    sample_rate: stream
                        .sample_rate
                        .as_deref()
                        .and_then(|rate| rate.parse().ok())
                        .ok_or("Missing recording audio sample rate")?,
                    channels: stream
                        .channels
                        .ok_or("Missing recording audio channel count")?,
                })
            })
            .transpose()?;
        Ok(Metadata {
            duration_us: duration_us(&parsed.format.duration)
                .ok_or("Invalid recording duration")?,
            start_time_us: parsed
                .format
                .start_time
                .as_deref()
                .map_or(Some(0), signed_us)
                .ok_or("Invalid recording start time")?,
            width: video.width.ok_or("Missing recording width")?,
            height: video.height.ok_or("Missing recording height")?,
            rotation: video
                .side_data_list
                .iter()
                .find_map(|data| data.rotation)
                .unwrap_or(0),
            time_base: rational(&video.time_base)?,
            fps: rational(&video.avg_frame_rate)?,
            video_stream_index: video.index,
            video_pts_bounds: video.start_pts.zip(video.duration_ts).and_then(
                |(start, duration)| {
                    start
                        .checked_add(duration)
                        .filter(|end| *end > start)
                        .map(|end| (start, end))
                },
            ),
            audio,
            audio_end_sample: audio_stream.and_then(Stream::audio_end_sample),
            alpha: video.pix_fmt.as_deref().is_some_and(has_alpha),
            color: RecordingColor {
                aspect_ratio: video.sample_aspect_ratio.clone(),
                matrix: video.color_space.clone(),
                direct: video.pix_fmt.as_deref().is_some_and(is_direct),
                range: video.color_range.clone(),
                primaries: video.color_primaries.clone(),
                transfer: video.color_transfer.clone(),
            },
        })
    }
}

pub(crate) fn missing_recording_audio(
    requested: std::ops::Range<i128>,
    declared_end: Option<i64>,
    decoded_samples: u64,
) -> u64 {
    let Some(declared_end) = declared_end else {
        return 0;
    };
    let expected_end = requested.end.min(i128::from(declared_end));
    let actual_end = requested.start + i128::from(decoded_samples);
    let missing = expected_end.saturating_sub(actual_end);
    // Ignore at most 1 ms of trim and resampling drift.
    if missing <= i128::from(crate::recordings::RECORDING_PREVIEW_RATE / 1000) {
        0
    } else {
        u64::try_from(missing).unwrap_or(u64::MAX)
    }
}

pub(crate) fn recording_audio_warning(path: &str, samples: u64) -> String {
    let seconds = samples as f64 / f64::from(crate::recordings::RECORDING_PREVIEW_RATE);
    format!(
        "Recording {path:?} is missing {seconds:.3} seconds of audio declared by the file. Added silence."
    )
}

/// FFmpeg names each pixel format with alpha after its planes.
fn has_alpha(format: &str) -> bool {
    [
        "yuva", "ayuv", "gbrap", "rgba", "bgra", "argb", "abgr", "ya8", "ya16",
    ]
    .iter()
    .any(|start| format.starts_with(start))
}

/// Whether the pixels of this format are red, green and blue, or gray.
fn is_direct(format: &str) -> bool {
    ["rgb", "bgr", "gbr", "pal8", "gray", "mono", "ya8", "ya16"]
        .iter()
        .any(|part| format.contains(part))
}

fn signed_us(decimal: &str) -> Option<i64> {
    let magnitude =
        i64::try_from(duration_us(decimal.strip_prefix('-').unwrap_or(decimal))?).ok()?;
    Some(if decimal.starts_with('-') {
        -magnitude
    } else {
        magnitude
    })
}

fn duration_us(decimal: &str) -> Option<u64> {
    let (seconds, fraction) = decimal.split_once('.').unwrap_or((decimal, ""));
    if !fraction.bytes().all(|digit| digit.is_ascii_digit()) || fraction.len() > 6 {
        return None;
    }
    let seconds = seconds.parse::<u64>().ok()?;
    let micros = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().ok()? * 10u64.pow(6 - fraction.len() as u32)
    };
    seconds.checked_mul(1_000_000)?.checked_add(micros)
}

fn rational(ratio: &str) -> Result<RecordingRational, String> {
    let invalid = "Missing or invalid recording frame rate or time base";
    let (numerator, denominator) = ratio.split_once('/').ok_or(invalid)?;
    Ok(RecordingRational {
        numerator: numerator.parse().map_err(|_| invalid)?,
        denominator: denominator.parse().map_err(|_| invalid)?,
    })
}

#[cfg(test)]
mod audio_duration_tests {
    use super::{Stream, missing_recording_audio};

    #[test]
    fn cli_diagnostic_uses_the_declared_end_on_the_output_clock() {
        let mut stream: Stream = serde_json::from_str(
            r#"{"index":0,"codec_type":"audio","start_pts":22050,"duration_ts":44100,
                "time_base":"1/44100","avg_frame_rate":"0/0"}"#,
        )
        .unwrap();
        assert_eq!(stream.audio_end_sample(), Some(72_000));
        stream.time_base = "0/0".into();
        assert_eq!(stream.audio_end_sample(), None);
    }

    #[test]
    fn cli_diagnostic_only_warns_for_missing_declared_samples() {
        assert_eq!(missing_recording_audio(0..96_000, Some(48_000), 48_000), 0);
        assert_eq!(missing_recording_audio(48_000..96_000, Some(48_000), 0), 0);
        assert_eq!(missing_recording_audio(0..96_000, None, 0), 0);
        assert_eq!(missing_recording_audio(0..96_000, Some(48_000), 47_999), 0);
        assert_eq!(
            missing_recording_audio(-24_000..72_000, Some(48_000), 48_000),
            24_000
        );
        assert_eq!(
            missing_recording_audio(0..48_000, Some(96_000), 12_000),
            36_000
        );
    }
}
