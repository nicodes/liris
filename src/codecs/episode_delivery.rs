mod meter;

pub use meter::{DeliveryAudioMeter, DeliveryAudioWarning};

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Seek},
    process::{Command, Stdio},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    episode::{EPISODE_SAMPLE_RATE, EpisodeResolution, audio::MixSettings},
    recordings::RecordingRational,
};

use super::{
    CodecTools,
    process::{Scratch, io_error},
};

#[derive(Debug, Default, Serialize)]
pub struct DeliveryDecode {
    pub major_brand: Option<String>,
    pub video_codec: Option<String>,
    pub field_order: Option<String>,
    pub pixel_format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_profile: Option<String>,
    pub audio_rate: Option<u32>,
    pub channels: Option<u16>,
    pub declared_frames: Option<u32>,
    pub declared_samples: Option<u64>,
    pub decoded_frames: u32,
    pub decoded_samples_with_padding: u64,
    pub checks: Vec<DeliveryCheck>,
}

#[derive(Debug, Serialize)]
pub struct DeliveryCheck {
    pub id: &'static str,
    pub passed: bool,
    pub detail: String,
}

impl DeliveryCheck {
    pub(crate) fn new(id: &'static str, passed: bool, detail: impl Into<String>) -> Self {
        Self {
            id,
            passed,
            detail: detail.into(),
        }
    }
}

#[derive(Deserialize)]
struct Header {
    streams: Vec<Stream>,
    format: Format,
}

#[derive(Deserialize)]
struct Format {
    format_name: String,
    tags: Option<Tags>,
}

#[derive(Deserialize)]
struct Tags {
    major_brand: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    index: u32,
    codec_type: String,
    codec_name: String,
    profile: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    field_order: Option<String>,
    avg_frame_rate: String,
    time_base: String,
    start_pts: Option<i64>,
    duration_ts: Option<u64>,
    nb_frames: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
}

#[derive(Default)]
struct Counts {
    picture: u32,
    audio: u64,
    picture_timing: bool,
    audio_timing: bool,
    progressive: bool,
    dimensions: bool,
}

impl CodecTools {
    pub(crate) fn verify_episode_delivery(
        &self,
        file: &mut File,
        program: &EpisodeResolution,
        size: [u32; 2],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<DeliveryDecode, String> {
        let scratch = Scratch::with_timeout(Duration::from_secs(4 * 60 * 60))?;
        let header = self.delivery_header(file, &scratch, cancelled)?;
        let video = header
            .streams
            .iter()
            .find(|stream| stream.codec_type == "video");
        let audio = header
            .streams
            .iter()
            .find(|stream| stream.codec_type == "audio");
        let brand = header.format.tags.and_then(|tags| tags.major_brand);
        let mp4 = header
            .format
            .format_name
            .split(',')
            .any(|value| value == "mp4")
            && brand
                .as_deref()
                .is_some_and(|value| matches!(value, "isom" | "iso2" | "mp41" | "mp42" | "avc1"));
        let mut report = DeliveryDecode {
            major_brand: brand,
            ..Default::default()
        };
        let mut checks = vec![
            DeliveryCheck::new("mp4", mp4, "The container must be an MP4 brand."),
            DeliveryCheck::new(
                "stream_layout",
                header.streams.len() == 2 && video.is_some() && audio.is_some(),
                "The master must contain one picture stream and one audio stream.",
            ),
        ];
        let (Some(video), Some(audio)) = (video, audio) else {
            report.checks = checks;
            return Ok(report);
        };
        report.video_codec = Some(video.codec_name.clone());
        report.field_order = video.field_order.clone();
        report.pixel_format = video.pix_fmt.clone();
        report.width = video.width;
        report.height = video.height;
        report.fps = Some(video.avg_frame_rate.clone());
        report.audio_codec = Some(audio.codec_name.clone());
        report.audio_profile = audio.profile.clone();
        report.audio_rate = audio
            .sample_rate
            .as_deref()
            .and_then(|value| value.parse().ok());
        report.channels = audio.channels;
        report.declared_frames = video
            .nb_frames
            .as_deref()
            .and_then(|value| value.parse().ok());
        let video_base = ratio(&video.time_base);
        let audio_base = ratio(&audio.time_base);
        report.declared_samples = audio_samples(audio, audio_base);
        let program_rate = format!("{}/{}", program.clock.numerator, program.clock.denominator);
        let picture_duration = video
            .duration_ts
            .zip(video_base)
            .is_some_and(|(pts, base)| frame_at(pts, base, program.clock, program.frame_count));
        checks.extend([
            DeliveryCheck::new(
                "picture_format",
                video.codec_name == "h264"
                    && video.pix_fmt.as_deref() == Some("yuv420p")
                    && video.field_order.as_deref() == Some("progressive"),
                "Expected progressive H.264 with 4:2:0 chroma.",
            ),
            DeliveryCheck::new(
                "picture_size",
                video.width == Some(size[0]) && video.height == Some(size[1]),
                format!("Approved picture size is {} × {}.", size[0], size[1]),
            ),
            DeliveryCheck::new(
                "picture_clock",
                video.avg_frame_rate == program_rate
                    && video.start_pts == Some(0)
                    && picture_duration
                    && report.declared_frames == Some(program.frame_count),
                format!(
                    "Expected {} zero-origin frames at {program_rate} fps.",
                    program.frame_count
                ),
            ),
            DeliveryCheck::new(
                "audio_format",
                audio.codec_name == "aac"
                    && audio.profile.as_deref() == Some("LC")
                    && report.audio_rate == Some(48_000)
                    && audio.channels == Some(2),
                "Expected stereo AAC-LC at 48 kHz.",
            ),
            DeliveryCheck::new(
                "audio_clock",
                audio.start_pts == Some(0) && report.declared_samples == Some(program.sample_count),
                format!(
                    "Expected {} zero-origin audible samples.",
                    program.sample_count
                ),
            ),
            DeliveryCheck::new(
                "end_sync",
                synced(
                    program.clock,
                    report.declared_frames,
                    report.declared_samples,
                ),
                "The stream endpoints must agree within their approved frame and sample rounding.",
            ),
        ]);
        let frames = scratch.path("frames.txt");
        let mut command = self.ffprobe();
        options(&mut command);
        command.args([
            "-show_frames","-show_entries",
            "frame=media_type,stream_index,best_effort_timestamp,width,height,interlaced_frame,repeat_pict,nb_samples",
            "-of","compact=p=0:nk=0","-i","fd:",
        ]);
        let limit = 1024 * 1024 + u64::from(program.frame_count) * 320 + program.sample_count / 2;
        let decoded = scratch
            .run_with_input(
                &mut command,
                Some((&frames, limit)),
                None,
                input(file)?,
                cancelled,
            )
            .and_then(|()| {
                if fs::metadata(scratch.path("stderr.log"))
                    .map_err(io_error)?
                    .len()
                    != 0
                {
                    return Err("The independent decoder reported errors".into());
                }
                count_frames(
                    &frames,
                    video,
                    audio,
                    video_base,
                    audio_base,
                    program.clock,
                    size,
                )
            });
        match decoded {
            Ok(counts) => {
                report.decoded_frames = counts.picture;
                report.decoded_samples_with_padding = counts.audio;
                checks.extend([
                    DeliveryCheck::new("decoded_picture", counts.picture==program.frame_count
                        && counts.picture_timing && counts.progressive && counts.dimensions,
                        "Decoded frames must be progressive and follow every approved picture timestamp and size."),
                    DeliveryCheck::new("decoded_audio", counts.audio_timing
                        && (program.sample_count..=program.sample_count+1023).contains(&counts.audio),
                        "Decoded audio must span the approved audible samples with at most one AAC packet of tail padding."),
                ]);
            }
            Err(error) => checks.push(DeliveryCheck::new("decode", false, error)),
        }
        report.checks = checks;
        Ok(report)
    }

    fn delivery_header(
        &self,
        file: &mut File,
        scratch: &Scratch,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Header, String> {
        let header_path = scratch.path("header.json");
        let mut command = self.ffprobe();
        options(&mut command);
        command.args([
            "-show_entries",
            "format=format_name:format_tags=major_brand:stream=index,codec_type,codec_name,profile,width,height,field_order,pix_fmt,avg_frame_rate,time_base,start_pts,duration_ts,nb_frames,sample_rate,channels",
            "-of", "json", "-i", "fd:",
        ]);
        scratch.run_with_input(
            &mut command,
            Some((&header_path, 128 * 1024)),
            None,
            input(file)?,
            cancelled,
        )?;
        serde_json::from_slice(&fs::read(header_path).map_err(io_error)?)
            .map_err(|_| "The finished MP4 has invalid stream metadata".into())
    }

    /// Meter a fingerprinted master. Verification can supply the independently
    /// decoded sample count. Preflight can use a fresh audio stream header without
    /// paying for a second full picture decode.
    pub(crate) fn measure_episode_delivery(
        &self,
        file: &mut File,
        approved: u64,
        verified: Option<&DeliveryDecode>,
        targets: Option<&MixSettings>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<DeliveryAudioMeter, String> {
        if approved == 0 || approved > super::episode::MAX_MASTER_BYTES / 4 {
            return Err("The approved audio length exceeds the delivery meter limit".into());
        }
        let scratch = Scratch::with_timeout(Duration::from_secs(4 * 60 * 60))?;
        let decoded = if let Some(verified) = verified {
            for required in [
                "stream_layout",
                "audio_format",
                "audio_clock",
                "decoded_audio",
            ] {
                if !verified
                    .checks
                    .iter()
                    .any(|check| check.id == required && check.passed)
                {
                    return Err("The encoded audio format, clock or decoded length did not pass verification".into());
                }
            }
            Some(verified.decoded_samples_with_padding)
        } else {
            let header = self.delivery_header(file, &scratch, cancelled)?;
            let mut streams = header
                .streams
                .iter()
                .filter(|stream| stream.codec_type == "audio");
            let stream = streams.next().ok_or("The master has no audio stream")?;
            if streams.next().is_some()
                || stream.codec_name != "aac"
                || stream.profile.as_deref() != Some("LC")
                || stream.sample_rate.as_deref() != Some("48000")
                || stream.channels != Some(2)
                || stream.start_pts != Some(0)
                || audio_samples(stream, ratio(&stream.time_base)) != Some(approved)
            {
                return Err(
                    "The encoded audio format or clock does not match the pinned master".into(),
                );
            }
            None
        };
        let mut command = self.ffmpeg();
        options(&mut command);
        command.args([
            "-xerror",
            "-i",
            "fd:",
            "-map",
            "0:a:0",
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
            "pipe:1",
        ]);
        scratch.read_stdout(&mut command, input(file)?, cancelled, move |pipe| {
            meter::measure_pcm(pipe, approved, decoded, targets)
        })
    }
}

fn options(command: &mut Command) {
    command.args([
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
        "33554432",
        "-err_detect",
        "explode",
    ]);
}

fn input(file: &mut File) -> Result<Stdio, String> {
    file.rewind().map_err(io_error)?;
    file.try_clone().map(Stdio::from).map_err(io_error)
}

fn count_frames(
    path: &std::path::Path,
    video: &Stream,
    audio: &Stream,
    video_base: Option<(u32, u32)>,
    audio_base: Option<(u32, u32)>,
    clock: RecordingRational,
    size: [u32; 2],
) -> Result<Counts, String> {
    let mut counts = Counts {
        picture_timing: true,
        audio_timing: true,
        progressive: true,
        dimensions: true,
        ..Default::default()
    };
    for line in BufReader::new(File::open(path).map_err(io_error)?).lines() {
        let line = line.map_err(io_error)?;
        let value = |key| {
            line.split('|').find_map(|field| {
                field
                    .split_once('=')
                    .filter(|(name, _)| *name == key)
                    .map(|(_, value)| value)
            })
        };
        let index = value("stream_index").and_then(|value| value.parse::<u32>().ok());
        let timestamp = value("best_effort_timestamp").and_then(|value| value.parse::<u64>().ok());
        if index == Some(video.index) {
            counts.picture_timing &= timestamp
                .zip(video_base)
                .is_some_and(|(pts, base)| frame_at(pts, base, clock, counts.picture));
            counts.progressive &=
                value("interlaced_frame") == Some("0") && value("repeat_pict") == Some("0");
            counts.dimensions &= value("width").and_then(|v| v.parse().ok()) == Some(size[0])
                && value("height").and_then(|v| v.parse().ok()) == Some(size[1]);
            counts.picture = counts
                .picture
                .checked_add(1)
                .ok_or("Decoded picture count overflows")?;
        } else if index == Some(audio.index) {
            counts.audio_timing &= timestamp.zip(audio_base).is_some_and(|(pts, (n, d))| {
                u128::from(pts) * u128::from(n) * u128::from(EPISODE_SAMPLE_RATE)
                    == u128::from(counts.audio) * u128::from(d)
            });
            let amount = value("nb_samples")
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|&length| length > 0)
                .ok_or("The decoder did not report its AAC sample count")?;
            counts.audio = counts
                .audio
                .checked_add(amount)
                .ok_or("Decoded audio sample count overflows")?;
        }
    }
    Ok(counts)
}

fn audio_samples(stream: &Stream, base: Option<(u32, u32)>) -> Option<u64> {
    let (pts, (n, d)) = stream.duration_ts.zip(base)?;
    let count = u128::from(pts) * u128::from(n) * u128::from(EPISODE_SAMPLE_RATE);
    (count.is_multiple_of(u128::from(d)))
        .then(|| count / u128::from(d))
        .and_then(|count| u64::try_from(count).ok())
}

fn ratio(value: &str) -> Option<(u32, u32)> {
    let (n, d) = value.split_once('/')?;
    let n = n.parse().ok()?;
    let d = d.parse().ok()?;
    (n != 0 && d != 0).then_some((n, d))
}

fn frame_at(pts: u64, (n, d): (u32, u32), clock: RecordingRational, frame: u32) -> bool {
    u128::from(pts) * u128::from(n) * u128::from(clock.numerator)
        == u128::from(frame) * u128::from(d) * u128::from(clock.denominator)
}

fn synced(clock: RecordingRational, frames: Option<u32>, samples: Option<u64>) -> bool {
    let (Some(frames), Some(samples)) = (frames, samples) else {
        return false;
    };
    let audio = u128::from(samples) * u128::from(clock.numerator);
    let picture_frame = u128::from(EPISODE_SAMPLE_RATE) * u128::from(clock.denominator);
    let picture = u128::from(frames) * picture_frame;
    2 * audio.abs_diff(picture) <= picture_frame + u128::from(clock.numerator)
}
