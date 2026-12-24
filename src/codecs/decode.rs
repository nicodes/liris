use std::{
    fs::{self, File},
    io::{BufReader, Read},
    path::Path,
    process::Stdio,
};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    CODEC_INPUT_MAX_BYTES, CodecAudio, CodecMovie, CodecTools,
    process::{Scratch, io_error},
};
use crate::{
    Document, MAX_FILE_BYTES, PNG_MAX_DIMENSION, PNG_MAX_PIXELS, SEQUENCE_MAX_FRAMES,
    WAV_IMPORT_MAX_BYTES, mov_import::check_local_codec_container, raster::SequencePlacement,
    timeline::Timeline,
};

const INPUT: &[&str] = &[
    "-protocol_whitelist",
    "file",
    "-f",
    "mov",
    "-enable_drefs",
    "0",
    "-use_absolute_path",
    "0",
    "-threads",
    "1",
    "-max_pixels",
    "12000000",
];
const AAC_PACKET: u32 = 1024;

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    codec_type: String,
    codec_name: String,
    profile: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    avg_frame_rate: Option<String>,
    sample_aspect_ratio: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
    time_base: String,
    start_pts: i64,
    duration_ts: u64,
    color_space: Option<String>,
    color_range: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    #[serde(default)]
    side_data_list: Vec<Value>,
}

#[derive(Clone, Copy)]
struct AudioInfo {
    rate: u32,
    channels: u16,
    frames: u32,
}

#[derive(Deserialize)]
struct PictureFrames {
    frames: Vec<PictureFrame>,
}

#[derive(Deserialize)]
struct PictureFrame {
    best_effort_timestamp: u64,
    width: u32,
    height: u32,
}

impl CodecTools {
    /// Decodes a local H.264 MOV or MP4 with optional AAC into embedded editable media.
    pub fn read_movie(
        &self,
        bytes: &[u8],
        id: &str,
        include_audio: bool,
    ) -> Result<CodecMovie, String> {
        self.read_movie_cancellable(bytes, id, include_audio, || false)
    }

    /// Decodes a movie while watching the caller's cancellation signal.
    pub fn read_movie_cancellable(
        &self,
        bytes: &[u8],
        id: &str,
        include_audio: bool,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<CodecMovie, String> {
        let (scratch, input, probe) = self.probe(bytes, true, &mut cancelled)?;
        let mut streams = probe.streams.iter();
        let video = streams
            .find(|s| s.codec_type == "video")
            .ok_or("expected one H.264 picture track")?;
        let audio = probe.streams.iter().find(|s| s.codec_type == "audio");
        if video.codec_name != "h264" || probe.streams.len() != usize::from(audio.is_some()) + 1 {
            return Err(
                "compressed movie requires one H.264 picture track with optional AAC sound".into(),
            );
        }
        let width = video.width.ok_or("missing H.264 frame width")?;
        let height = video.height.ok_or("missing H.264 frame height")?;
        let mut document = Document::new(width, height)?;
        if video.pix_fmt.as_deref() != Some("yuv420p")
            && video.pix_fmt.as_deref() != Some("yuvj420p")
        {
            return Err("compressed movie requires 8-bit 4:2:0 H.264 picture".into());
        }
        if video
            .sample_aspect_ratio
            .as_deref()
            .is_some_and(|value| !matches!(value, "1:1" | "N/A"))
            || video
                .side_data_list
                .iter()
                .any(|item| item["side_data_type"] == "Display Matrix")
            || video
                .color_transfer
                .as_deref()
                .is_some_and(|value| matches!(value, "smpte2084" | "arib-std-b67"))
        {
            return Err(
                "compressed movie requires square pixels, native orientation and SDR color".into(),
            );
        }
        let fps = rational(
            video
                .avg_frame_rate
                .as_deref()
                .ok_or("missing H.264 frame rate")?,
        )?;
        let time_base = rational(&video.time_base)?;
        let frames = units(video.duration_ts, time_base, fps, "picture")?;
        let (num, den) = fps;
        let fps_value = f64::from(num) / f64::from(den);
        document.set_timeline(Timeline {
            fps: fps_value,
            frames,
        })?;
        let frame_pixels = u64::from(width) * u64::from(height);
        if video.start_pts != 0
            || !(1..=PNG_MAX_DIMENSION).contains(&width)
            || !(1..=PNG_MAX_DIMENSION).contains(&height)
            || frame_pixels > PNG_MAX_PIXELS
            || !(1..=SEQUENCE_MAX_FRAMES as u32).contains(&frames)
        {
            return Err(format!(
                "compressed movie must start at zero and fit the PNG dimensions, and {SEQUENCE_MAX_FRAMES}-frame input limits. To use a longer film, link it with liris video place-recording"
            ));
        }
        crate::raster::check_sequence_pixels((width, height), frames as usize)?;
        let pixels = frame_pixels * u64::from(frames);
        self.check_picture_timestamps(
            &scratch,
            &input,
            (time_base, fps),
            (width, height, frames),
            &mut cancelled,
        )?;
        let info = audio.map(audio_info).transpose()?;
        if include_audio && info.is_some_and(|audio| audio.channels != 2) {
            return Err("movie AAC sound requires stereo; use silent placement to omit it".into());
        }
        let raw = scratch.path("picture.rgba");
        let mut command = self.ffmpeg();
        command
            .arg("-xerror")
            .args(INPUT)
            .args(["-noautorotate", "-i"])
            .arg(&input)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-fps_mode",
                "passthrough",
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "-threads",
                "1",
                "-frames:v",
            ])
            .arg((frames + 1).to_string())
            .arg("pipe:1");
        scratch.run(&mut command, Some((&raw, pixels * 4)), None, &mut cancelled)?;
        if raw.metadata().map_err(io_error)?.len() != pixels * 4 {
            return Err("decoded picture length differs from its declared frame count".into());
        }
        let mut reader = BufReader::new(File::open(raw).map_err(io_error)?);
        document.apply_sequence(SequencePlacement::from_decoded_movie(
            &mut reader,
            id,
            (width, height),
            frames,
            &mut cancelled,
        )?)?;
        let mut padding = 0;
        if let Some(info) = info.filter(|_| include_audio) {
            let picture_samples =
                (u64::from(frames) * u64::from(info.rate) * u64::from(den) / u64::from(num)) as u32;
            // Some muxers declare the final complete AAC packet, including
            // its padding. Keep the picture clock for a terminal packet tail.
            if info.frames.is_multiple_of(AAC_PACKET)
                && info.frames >= picture_samples
                && info.frames - picture_samples < AAC_PACKET
            {
                padding = info.frames - picture_samples;
            }
            let sound_frames = info.frames - padding;
            let pcm = self.decode_audio(&scratch, &input, info, sound_frames, &mut cancelled)?;
            document.import_mov_soundtrack(
                info.rate,
                sound_frames,
                std::iter::once(pcm.as_slice()),
            )?;
            if frames > 1 {
                document.link_mov_soundtrack_if_aligned(id, frames)?;
            }
        }
        let metadata =
            serde_json::to_vec(&document.view(false)).map_err(|error| error.to_string())?;
        if metadata.len()
            + document.assets.field_bytes()
            + document.audio_assets.field_bytes()
            + 256
            > MAX_FILE_BYTES as usize
        {
            return Err("normalized compressed movie exceeds the native project size limit".into());
        }
        document.validate()?;
        let audio = info.map(|audio| json!({"codec":"aac","sample_rate":audio.rate,"channels":audio.channels,
            "declared_samples":audio.frames,"imported_samples":if include_audio {audio.frames-padding} else {0},"trimmed_tail_samples":padding}));
        let report = json!({"format":"mp4","video_codec":"h264","profile":video.profile,"width":width,"height":height,"frames":frames,
            "fps":{"numerator":num,"denominator":den},"color":{"matrix":video.color_space,"range":video.color_range,"primaries":video.color_primaries,"transfer":video.color_transfer},"audio":audio});
        Ok(CodecMovie { document, report })
    }

    /// Decodes a self-contained M4A with the AAC edit list applied and padding clipped to its declared duration.
    pub fn read_aac(&self, bytes: &[u8]) -> Result<CodecAudio, String> {
        self.read_aac_cancellable(bytes, || false)
    }

    /// Decodes AAC while watching the caller's cancellation signal.
    pub fn read_aac_cancellable(
        &self,
        bytes: &[u8],
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<CodecAudio, String> {
        let (scratch, input, mut probe) = self.probe(bytes, false, &mut cancelled)?;
        let stream = probe.streams.pop().ok_or("expected one AAC recording")?;
        if !probe.streams.is_empty() || stream.codec_type != "audio" {
            return Err("M4A requires one AAC recording".into());
        }
        let info = audio_info(&stream)?;
        let pcm = self.decode_audio(&scratch, &input, info, info.frames, &mut cancelled)?;
        let wav = crate::audio::recording_pcm16_wav(info.rate, info.channels, info.frames, &pcm)?;
        let report = json!({"format":"m4a","audio_codec":"aac","sample_rate":info.rate,"channels":info.channels,"sample_frames":info.frames});
        Ok(CodecAudio { wav, report })
    }

    fn probe(
        &self,
        bytes: &[u8],
        video: bool,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(Scratch, std::path::PathBuf, Probe), String> {
        if bytes.is_empty() || bytes.len() > CODEC_INPUT_MAX_BYTES {
            return Err("compressed media must be nonempty and at most 32 MiB".into());
        }
        check_local_codec_container(bytes, video)?;
        let scratch = Scratch::new()?;
        let input = scratch.write("input.mp4", bytes)?;
        let probe = self.probe_path(&scratch, &input, cancelled)?;
        Ok((scratch, input, probe))
    }

    fn probe_path(
        &self,
        scratch: &Scratch,
        input: &Path,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Probe, String> {
        let data = scratch.path("probe.json");
        let mut command = self.ffprobe();
        command
            .args(INPUT)
            .args(["-show_streams", "-of", "json", "-i"])
            .arg(input);
        scratch.probe(&mut command, (&data, 1_048_576), Stdio::null(), cancelled)?;
        serde_json::from_slice(&fs::read(data).map_err(io_error)?)
            .map_err(|error| format!("cannot read compressed media metadata: {error}"))
    }

    pub(super) fn check_encoded_duration(
        &self,
        scratch: &Scratch,
        frames: u32,
        rate: (u32, u32),
        audio: Option<(u32, u32)>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let probe = self.probe_path(scratch, &scratch.path("output.mp4"), cancelled)?;
        let mut found_video = 0;
        let mut found_audio = None;
        for stream in probe.streams {
            match stream.codec_type.as_str() {
                "video" if stream.start_pts == 0 && stream.codec_name == "h264" => {
                    found_video = units(
                        stream.duration_ts,
                        rational(&stream.time_base)?,
                        rate,
                        "output picture",
                    )?;
                }
                "audio" => {
                    let info = audio_info(&stream)?;
                    found_audio = Some((info.frames, info.rate));
                }
                _ => return Err("encoded media has an unexpected stream".into()),
            }
        }
        if found_video != frames || found_audio != audio {
            return Err(format!(
                "encoded media timing differs from its requested range (picture {found_video}/{frames} frames, audio {found_audio:?}/{audio:?})"
            ));
        }
        Ok(())
    }

    fn check_picture_timestamps(
        &self,
        scratch: &Scratch,
        input: &Path,
        (base, fps): ((u32, u32), (u32, u32)),
        (width, height, frames): (u32, u32, u32),
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let target = scratch.path("frames.json");
        let mut command = self.ffprobe();
        command
            .args(INPUT)
            .args([
                "-select_streams",
                "v:0",
                "-show_entries",
                "frame=best_effort_timestamp,width,height",
                "-of",
                "json",
                "-i",
            ])
            .arg(input);
        // FFprobe emits a short JSON object for each timestamp, including
        // formatting whitespace. Keep the same independent byte bound per frame.
        let timing_bytes = 4096 + u64::from(frames) * 256;
        scratch.probe(
            &mut command,
            (&target, timing_bytes),
            Stdio::null(),
            cancelled,
        )?;
        let decoded: PictureFrames =
            serde_json::from_slice(&fs::read(target).map_err(io_error)?)
                .map_err(|error| format!("cannot read H.264 picture timing: {error}"))?;
        if decoded.frames.len() != frames as usize {
            return Err(
                "compressed movie timestamps disagree with the declared frame count".into(),
            );
        }
        for (index, frame) in decoded.frames.iter().enumerate() {
            if units(frame.best_effort_timestamp, base, fps, "picture timestamp")? as usize != index
            {
                return Err(
                    "compressed movie requires a continuous fixed-frame-rate picture".into(),
                );
            }
            if (frame.width, frame.height) != (width, height) {
                return Err("compressed movie picture dimensions change during playback".into());
            }
        }
        Ok(())
    }

    fn decode_audio(
        &self,
        scratch: &Scratch,
        input: &Path,
        info: AudioInfo,
        frames: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let target = scratch.path("sound.pcm");
        let width = u64::from(info.channels) * 2;
        let mut command = self.ffmpeg();
        command
            .arg("-xerror")
            .args(INPUT)
            .arg("-i")
            .arg(input)
            .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af"])
            .arg(format!("atrim=end_sample={frames}"))
            .args(["-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"]);
        let expected = u64::from(frames) * width;
        scratch.run(&mut command, Some((&target, expected)), None, cancelled)?;
        let mut bytes = Vec::new();
        File::open(target)
            .map_err(io_error)?
            .take(expected + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        if bytes.len() as u64 != expected {
            return Err(
                "decoded AAC sample count differs from its declared audible duration".into(),
            );
        }
        Ok(bytes)
    }
}

fn audio_info(stream: &Stream) -> Result<AudioInfo, String> {
    if stream.codec_name != "aac"
        || stream.profile.as_deref() != Some("LC")
        || stream.start_pts != 0
    {
        return Err("compressed sound requires zero-origin AAC-LC audio".into());
    }
    let rate = stream
        .sample_rate
        .as_deref()
        .and_then(|rate| rate.parse::<u32>().ok())
        .filter(|rate| matches!(rate, 44_100 | 48_000))
        .ok_or("AAC sample rate must be 44100 or 48000 Hz")?;
    let channels = stream
        .channels
        .filter(|c| matches!(c, 1 | 2))
        .ok_or("AAC audio requires one or two channels")?;
    let frames = units(
        stream.duration_ts,
        rational(&stream.time_base)?,
        (rate, 1),
        "audio",
    )?;
    if frames == 0 || u64::from(frames) * u64::from(channels) * 2 + 44 > WAV_IMPORT_MAX_BYTES as u64
    {
        return Err("decoded AAC exceeds the native audio asset limit".into());
    }
    Ok(AudioInfo {
        rate,
        channels,
        frames,
    })
}

pub(super) fn rational(value: &str) -> Result<(u32, u32), String> {
    let read = || {
        let (num, den) = value.split_once('/')?;
        let num: u32 = num.parse().ok()?;
        let den: u32 = den.parse().ok()?;
        (num != 0 && den != 0).then_some((num, den))
    };
    read().ok_or_else(|| "invalid compressed media time base or frame rate".into())
}

pub(super) fn units(
    value: u64,
    (scale_num, scale_den): (u32, u32),
    (unit_num, unit_den): (u32, u32),
    name: &str,
) -> Result<u32, String> {
    let num = u128::from(value) * u128::from(scale_num) * u128::from(unit_num);
    let den = u128::from(scale_den) * u128::from(unit_den);
    if !num.is_multiple_of(den) {
        return Err(format!(
            "compressed media {name} requires whole clock units"
        ));
    }
    u32::try_from(num / den).map_err(|_| format!("compressed media {name} timing exceeds limits"))
}
