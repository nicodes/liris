use std::{
    fs::{self, File, Metadata},
    io::{Seek, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    episode::{
        EPISODE_SAMPLE_RATE, EpisodeTransition, ResolvedEpisodeClip, check_dissolve_handles,
        picture_source_phase,
    },
    recordings::{RecordingRational, RecordingRoot, RecordingSource, same_recording_file},
};

use super::{
    CodecTools,
    process::{Scratch, io_error},
    recording::{RecordingColor, missing_recording_audio},
};

mod dissolve;
pub(crate) use dissolve::{
    DissolveChunk, check_dissolve, dissolve_chunk_limit, validate_dissolve_pair,
};

pub(crate) const MAX_CHUNK_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_MASTER_BYTES: u64 = 128 * 1024 * 1024 * 1024;
pub(crate) const EPISODE_VIDEO_POLICY: &str = "accurate-color-v1";
const EPISODE_COLOR_SCALE: &str =
    "flags=bicubic+accurate_rnd+full_chroma_int:out_color_matrix=bt709:out_range=tv";
const MICROSECONDS: i128 = 1_000_000;
const LONG_TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60);

pub(crate) struct EpisodeSource {
    file: File,
    saved: RecordingSource,
    identity: Metadata,
    origin_us: i64,
    picture: DissolvePicture,
    audio_end_sample: Option<i64>,
}

/// What a dissolve needs to know of the pictures of a recording.
#[derive(Clone)]
pub(crate) struct DissolvePicture {
    path: String,
    origin_us: i64,
    time_base: RecordingRational,
    color: RecordingColor,
    pts_bounds: Option<(i64, i64)>,
}

impl DissolvePicture {
    fn new(source: &RecordingSource, mut probed: super::recording::Metadata) -> Self {
        // The choice of the user wins over the tag.
        if let Some(matrix) = source.matrix {
            probed.color.matrix = Some(matrix.tag().into());
        }
        Self {
            path: source.path.clone(),
            origin_us: probed.start_time_us,
            time_base: probed.time_base,
            color: probed.color,
            pts_bounds: probed.video_pts_bounds,
        }
    }

    /// Reads the file without a comparison of its bytes: a render does this later.
    pub(crate) fn read(root: &RecordingRoot, source: &RecordingSource) -> Result<Self, String> {
        let file = root.open_linked(source)?;
        let probed = CodecTools::discover()?.probe_recording(&file)?;
        Ok(Self::new(source, probed))
    }

    /// Whether the recording needs a color matrix and does not say which.
    pub(crate) fn no_matrix(&self) -> bool {
        self.color.no_matrix()
    }

    /// Checks that the recording has a picture for each frame of the dissolve.
    fn check_handles(
        &self,
        clip: &ResolvedEpisodeClip,
        clock: RecordingRational,
        frames: Range<u32>,
    ) -> Result<(), String> {
        let (start, end) = self
            .pts_bounds
            .ok_or("Dissolve requires verified source video start and duration")?;
        let denominator = i128::from(self.time_base.denominator);
        let time = |pts: i64| {
            let us = i128::from(pts) * MICROSECONDS * i128::from(self.time_base.numerator)
                - i128::from(self.origin_us) * denominator;
            (us, denominator)
        };
        check_dissolve_handles(clip, clock, frames, [time(start), time(end)])
    }
}

impl EpisodeSource {
    pub(crate) fn open(
        root: &RecordingRoot,
        source: &RecordingSource,
        tools: &CodecTools,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, String> {
        let (file, identity) = root.open_verified_with_stamp(source, &mut *cancelled)?;
        let probed = tools.probe_recording_cancellable(&file, cancelled)?;
        if probed.time_base != source.time_base
            || probed.video_stream_index != source.video_stream_index
            || probed.duration_us != source.duration_us
            || probed.audio != source.audio
            || probed.width != source.width
            || probed.height != source.height
            || probed.rotation != source.rotation
        {
            return Err("Recording metadata changed after the episode was saved".into());
        }
        let source = Self {
            file,
            saved: source.clone(),
            identity,
            origin_us: probed.start_time_us,
            audio_end_sample: probed.audio_end_sample,
            picture: DissolvePicture::new(source, probed),
        };
        source.check()?;
        Ok(source)
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if !same_recording_file(&self.identity, &self.file.metadata().map_err(io_error)?) {
            return Err(format!(
                "Episode source {:?} changed during rendering",
                self.saved.id
            ));
        }
        Ok(())
    }

    /// The same recording for another thread. Two threads cannot share the file,
    /// because they would share its reading position.
    pub(crate) fn again(&self, root: &RecordingRoot) -> Result<Self, String> {
        Ok(Self {
            file: root.open_again(&self.saved, &self.identity)?,
            saved: self.saved.clone(),
            identity: self.identity.clone(),
            origin_us: self.origin_us,
            picture: self.picture.clone(),
            audio_end_sample: self.audio_end_sample,
        })
    }

    fn input(&mut self) -> Result<Stdio, String> {
        self.check()?;
        self.file.rewind().map_err(io_error)?;
        Ok(Stdio::from(self.file.try_clone().map_err(io_error)?))
    }

    fn seek(&self, desired_us: i128) -> Result<Option<i64>, String> {
        let seek = desired_us - 500_000;
        if seek <= i128::from(self.origin_us) {
            Ok(None)
        } else {
            Ok(Some(i64::try_from(seek).map_err(
                |_| "Episode source time exceeds the decoder range",
            )?))
        }
    }
}

pub(crate) struct VideoChunk<'a> {
    pub clip: &'a ResolvedEpisodeClip,
    pub previous: Option<&'a EpisodeTransition>,
    pub final_clip: bool,
    pub clock: RecordingRational,
    pub frames: Range<u32>,
    pub size: [u32; 2],
    pub draft: bool,
}

/// Straight RGBA pictures that lie over a part of a movie.
pub(crate) struct OverlayPictures {
    path: PathBuf,
    file: File,
    at: [u32; 2],
    size: [u32; 2],
    /// The frame where each picture starts. It stays until the next one.
    starts: Vec<u32>,
    _scratch: Scratch,
}

impl OverlayPictures {
    pub(crate) fn new(at: [u32; 2], size: [u32; 2]) -> Result<Self, String> {
        let scratch = Scratch::new()?;
        let path = scratch.path("overlay.rgba");
        Ok(Self {
            file: File::create_new(&path).map_err(io_error)?,
            path,
            at,
            size,
            starts: Vec::new(),
            _scratch: scratch,
        })
    }

    pub(crate) fn push(&mut self, start: u32, rgba: &[u8]) -> Result<(), String> {
        self.starts.push(start);
        self.file.write_all(rgba).map_err(io_error)
    }

    /// The input options and the filters that lay `input` over `[picture]`.
    fn add_to(&self, command: &mut Command, input: u32, clock: RecordingRational) -> String {
        let [width, height] = self.size;
        command
            .args(["-protocol_whitelist", "file", "-f", "rawvideo"])
            .args(["-pixel_format", "rgba", "-video_size"])
            .arg(format!("{width}x{height}"))
            .arg("-framerate")
            .arg(format!("{}/{}", clock.numerator, clock.denominator))
            .arg("-i")
            .arg(&self.path);
        let times = overlay_times(&self.starts);
        let [x, y] = self.at;
        format!(
            "[{input}:v:0]setpts='{times}',scale={EPISODE_COLOR_SCALE},format=yuva420p,setparams=range=limited:colorspace=bt709[graphics];[picture][graphics]overlay=x={x}:y={y}:format=yuv420:alpha=straight:eof_action=repeat"
        )
    }
}

/// The frame of picture `N`, as an expression of FFmpeg.
fn overlay_times(starts: &[u32]) -> String {
    let mut times = format!("N+{}", starts.first().copied().unwrap_or(0));
    for (index, pair) in (1..).zip(starts.windows(2)) {
        let skipped = pair[1] - pair[0] - 1;
        if skipped != 0 {
            times.push_str(&format!("+gte(N,{index})*{skipped}"));
        }
    }
    times
}

/// The part of a program that a movie file holds.
#[derive(Clone, Copy)]
pub(crate) struct MovieLength {
    pub clock: RecordingRational,
    pub frames: u32,
    pub samples: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EpisodeMediaInspection {
    pub video_codec: String,
    pub audio_codec: String,
    pub width: u32,
    pub height: u32,
    pub clock: RecordingRational,
    pub frames: u32,
    pub sample_rate: u32,
    pub audio_channels: u16,
    pub samples: u64,
}

impl CodecTools {
    pub(crate) fn render_episode_video(
        &self,
        source: &mut EpisodeSource,
        chunk: VideoChunk<'_>,
        overlay: Option<&OverlayPictures>,
        output: &Path,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let VideoChunk {
            clip,
            previous,
            final_clip,
            clock,
            frames,
            size: [width, height],
            draft,
        } = chunk;
        let relative = frames.start - clip.start_frame;
        let length = frames.end - frames.start;
        let (seek, mut filters) =
            episode_picture_filters(source, clip, clock, frames.start, length, [width, height])?;
        let incoming = match previous {
            Some(EpisodeTransition::DipToBlack { duration_us }) => duration_us / 2,
            _ => 0,
        };
        if incoming != 0 || matches!(clip.clip.transition, EpisodeTransition::DipToBlack { .. }) {
            // Apply both fades on the clip clock, including after a resumed chunk.
            filters.push_str(&format!(",setpts=PTS+{relative}"));
            if incoming != 0 {
                filters.push_str(&format!(",fade=t=in:st=0:d={incoming}us"));
            }
            if let EpisodeTransition::DipToBlack { duration_us } = clip.clip.transition {
                let outgoing = if final_clip {
                    duration_us
                } else {
                    duration_us.div_ceil(2)
                };
                let clip_frames = u64::from(clip.end_frame - clip.start_frame);
                let clip_us = clip_frames * 1_000_000 * u64::from(clock.denominator)
                    / u64::from(clock.numerator);
                let start = clip_us.saturating_sub(outgoing);
                filters.push_str(&format!(",fade=t=out:st={start}us:d={outgoing}us"));
            }
            filters.push_str(",setpts=PTS-STARTPTS");
        }
        let mut command = self.recording_decoder(seek);
        if let Some(overlay) = overlay {
            let over = overlay.add_to(&mut command, 1, clock);
            command
                .args(["-filter_complex_threads", "1", "-filter_complex"])
                .arg(format!(
                    "[0:{}]{filters}[picture];{over}[episode]",
                    source.saved.video_stream_index
                ))
                .args(["-map", "[episode]"]);
        } else {
            command
                .arg("-map")
                .arg(format!("0:{}", source.saved.video_stream_index))
                .arg("-vf")
                .arg(filters);
        }
        episode_video_output(&mut command, length, clock, draft, output);
        let scratch = Scratch::new()?;
        scratch.run_with_input(
            &mut command,
            None,
            Some((output, MAX_CHUNK_BYTES)),
            source.input()?,
            cancelled,
        )?;
        source.check()?;
        if draft {
            return Ok(());
        }
        self.verify_video_chunk(output, length, [width, height])
    }

    /// Decodes one picture of the movie through the filters of the movie itself.
    pub(crate) fn preview_episode_picture(
        &self,
        source: &mut EpisodeSource,
        clip: &ResolvedEpisodeClip,
        clock: RecordingRational,
        frame: u32,
        size: [u32; 2],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let (seek, filters) = episode_picture_filters(source, clip, clock, frame, 1, size)?;
        let scratch = Scratch::new()?;
        let output = scratch.path("picture.png");
        let mut command = self.recording_decoder(seek);
        command
            .arg("-map")
            .arg(format!("0:{}", source.saved.video_stream_index))
            .args([
                "-vf",
                &filters,
                "-frames:v",
                "1",
                "-c:v",
                "png",
                "-pix_fmt",
                "rgb24",
            ])
            .args(["-threads:v", "1"])
            .arg(&output);
        scratch.run_with_input(
            &mut command,
            None,
            Some((&output, crate::PNG_IMPORT_MAX_BYTES as u64)),
            source.input()?,
            cancelled,
        )?;
        source.check()?;
        movie_pixels(&fs::read(output).map_err(io_error)?)
    }

    fn verify_video_chunk(
        &self,
        output: &Path,
        length: u32,
        [width, height]: [u32; 2],
    ) -> Result<(), String> {
        let metadata = self.episode_streams(output)?;
        let video = metadata
            .streams
            .first()
            .ok_or("An episode video chunk produced no picture")?;
        if video.codec_name != "h264"
            || video
                .nb_frames
                .as_deref()
                .and_then(|number| number.parse().ok())
                != Some(length)
            || video.width != Some(width)
            || video.height != Some(height)
        {
            return Err(
                "Episode video chunk differs from the requested frame range or dimensions".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn render_episode_audio(
        &self,
        source: &mut EpisodeSource,
        clip: &ResolvedEpisodeClip,
        output: &Path,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<Range<u64>>, String> {
        let count = clip.end_sample - clip.start_sample;
        let max_bytes = count
            .checked_mul(4)
            .filter(|&size| size <= MAX_MASTER_BYTES)
            .ok_or("Episode audio exceeds the render byte limit")?;
        let Some(audio) = &source.saved.audio else {
            return File::options()
                .write(true)
                .create_new(true)
                .open(output)
                .and_then(|file| file.set_len(max_bytes))
                .map(|()| None)
                .map_err(io_error);
        };
        if !(8_000..=192_000).contains(&audio.sample_rate) || audio.channels > 8 {
            return Err(
                "Episode rendering supports 8–192 kHz audio with up to eight channels".into(),
            );
        }
        let stream_index = audio.stream_index;
        let reference = &clip.clip.source;
        let start_us = i128::from(source.origin_us) + i128::from(reference.start_us);
        let end_us = i128::from(source.origin_us) + i128::from(reference.end_us);
        let warm_up = (start_us - MICROSECONDS).max(i128::from(source.origin_us));
        let rate = i128::from(EPISODE_SAMPLE_RATE);
        let divisor = i128::from(gcd(audio.sample_rate, EPISODE_SAMPLE_RATE));
        let anchor = (warm_up * divisor).div_euclid(MICROSECONDS);
        let seek = source.seek((anchor * MICROSECONDS).div_euclid(divisor))?;
        let input = anchor * i128::from(audio.sample_rate) / divisor;
        let aligned = anchor * rate / divisor;
        let start = ceil(start_us * rate, MICROSECONDS);
        let end = ceil(end_us * rate, MICROSECONDS);
        let mut filters = format!(
            "asettb=1/sr,atrim=start_pts={input},asetpts=PTS-({input}),aresample={EPISODE_SAMPLE_RATE}:ochl=stereo:async=1:min_hard_comp=0.000021:first_pts=0,asetpts=PTS+({aligned}),atrim=start_pts={start}:end_pts={end},asetpts=PTS-STARTPTS",
        );
        let speed = speed(clip);
        let retimed = speed.numerator != speed.denominator;
        let measure_source = retimed
            && source
                .audio_end_sample
                .is_some_and(|end| i128::from(end) > start);
        if retimed {
            if measure_source {
                // Count samples before atempo, which can shorten even a complete decode.
                filters
                    .push_str(",astats=measure_perchannel=none:measure_overall=Number_of_samples");
            }
            let mut tempo = f64::from(speed.numerator) / f64::from(speed.denominator);
            while tempo > 2.0 {
                filters.push_str(",atempo=2");
                tempo /= 2.0;
            }
            while tempo < 0.5 {
                filters.push_str(",atempo=0.5");
                tempo *= 2.0;
            }
            filters.push_str(&format!(",atempo={tempo:.16}"));
        }
        filters.push_str(&format!(",atrim=end_sample={count}"));
        let scratch = Scratch::with_timeout(LONG_TIMEOUT)?;
        let mut command = self.recording_decoder(seek);
        if measure_source {
            command.args(["-v", "info", "-nostats"]);
        }
        command
            .arg("-map")
            .arg(format!("0:{stream_index}"))
            .arg("-af")
            .arg(filters)
            .args([
                "-c:a",
                "pcm_s16le",
                "-threads:a",
                "1",
                "-f",
                "s16le",
                "pipe:1",
            ]);
        scratch.run_with_input(
            &mut command,
            Some((output, max_bytes)),
            None,
            source.input()?,
            cancelled,
        )?;
        source.check()?;
        let pcm = File::options().write(true).open(output).map_err(io_error)?;
        let bytes = pcm.metadata().map_err(io_error)?.len();
        if !bytes.is_multiple_of(4) {
            return Err("Episode audio produced a partial stereo sample".into());
        }
        let decoded = bytes / 4;
        let missing = if decoded == count {
            None
        } else {
            let source_decoded = if measure_source {
                let log = fs::read(scratch.path("stderr.log")).map_err(io_error)?;
                String::from_utf8_lossy(&log)
                    .lines()
                    .rev()
                    .find_map(|line| {
                        let (prefix, value) = line.split_once("Number of samples: ")?;
                        if prefix.starts_with("[Parsed_astats_") {
                            value.trim().parse().ok()
                        } else {
                            None
                        }
                    })
            } else {
                Some(decoded)
            };
            source_decoded.and_then(|samples| {
                let missing = missing_recording_audio(start..end, source.audio_end_sample, samples);
                let output_missing = (i128::from(missing) * i128::from(speed.denominator)
                    / i128::from(speed.numerator)) as u64;
                let missing = output_missing.min(count - decoded);
                (missing > 0).then(|| {
                    let first = clip.start_sample + decoded;
                    first..first + missing
                })
            })
        };
        pcm.set_len(max_bytes).map_err(io_error)?;
        Ok(missing)
    }

    pub(crate) fn mux_episode(
        &self,
        length: MovieLength,
        playlist: &Path,
        wave: &Path,
        output: &Path,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<EpisodeMediaInspection, String> {
        let scratch = Scratch::with_timeout(LONG_TIMEOUT)?;
        let mut command = self.ffmpeg();
        // FFmpeg cannot find the files of a playlist with a verbatim Windows path,
        // such as `\\?\C:\film`. So it starts in the folder of the playlist.
        let (Some(folder), Some(playlist)) = (playlist.parent(), playlist.file_name()) else {
            return Err("Episode playlist needs a folder and a name".into());
        };
        command.current_dir(folder);
        let clock = length.clock;
        let n = clock.numerator;
        let d = clock.denominator;
        command
            .args([
                "-f",
                "concat",
                "-safe",
                "1",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(playlist)
            .args([
                "-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "pipe:0", "-map", "0:v", "-map",
                "1:a", "-c:v", "copy", "-bsf:v",
            ])
            .arg(format!(
                "setts=pts=N*{d}:dts=N*{d}:duration={d}:time_base=1/{n}"
            ))
            .args(["-video_track_timescale"])
            .arg(n.to_string())
            .args([
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-movie_timescale",
                "48000",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
            ])
            .arg(output);
        scratch.run_with_input(
            &mut command,
            None,
            Some((output, MAX_MASTER_BYTES)),
            File::open(wave).map(Stdio::from).map_err(io_error)?,
            cancelled,
        )?;
        let probe = self.episode_streams(output)?;
        let [video, audio] = probe.streams.as_slice() else {
            return Err("Episode master needs one picture and one sound stream".into());
        };
        let expected_rate = format!("{n}/{d}");
        let dimensions = video
            .width
            .zip(video.height)
            .ok_or("Episode master has no dimensions")?;
        let frames = video
            .nb_frames
            .as_deref()
            .and_then(|value| value.parse().ok());
        let samples = audio
            .duration_ts
            .and_then(|value| u64::try_from(value).ok());
        if video.codec_name != "h264"
            || audio.codec_name != "aac"
            || video.avg_frame_rate.as_deref() != Some(expected_rate.as_str())
            || video.start_pts != Some(0)
            || audio.start_pts != Some(0)
            || frames != Some(length.frames)
            || audio.time_base.as_deref() != Some("1/48000")
            || audio.sample_rate.as_deref() != Some("48000")
            || audio.channels != Some(2)
            || samples != Some(length.samples)
        {
            return Err(
                "Episode master does not match its approved frame and sample clocks".into(),
            );
        }
        Ok(EpisodeMediaInspection {
            video_codec: video.codec_name.clone(),
            audio_codec: audio.codec_name.clone(),
            width: dimensions.0,
            height: dimensions.1,
            clock,
            frames: length.frames,
            sample_rate: EPISODE_SAMPLE_RATE,
            audio_channels: 2,
            samples: length.samples,
        })
    }

    fn episode_streams(&self, file: &Path) -> Result<Streams, String> {
        let scratch = Scratch::new()?;
        let report = scratch.path("streams.json");
        let mut command = self.ffprobe();
        command.args(["-protocol_whitelist", "fd", "-f", "mov", "-enable_drefs", "0",
            "-use_absolute_path", "0", "-threads", "1", "-show_streams", "-show_entries",
            "stream=codec_name,width,height,time_base,avg_frame_rate,start_pts,duration_ts,nb_frames,sample_rate,channels",
            "-of", "json", "-i", "fd:"]);
        scratch.probe(
            &mut command,
            (&report, 128 * 1024),
            File::open(file).map(Stdio::from).map_err(io_error)?,
            &mut || false,
        )?;
        serde_json::from_slice(&fs::read(report).map_err(io_error)?)
            .map_err(|_| "Invalid episode render inspection".into())
    }
}

#[derive(Deserialize)]
struct Streams {
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    codec_name: String,
    width: Option<u32>,
    height: Option<u32>,
    time_base: Option<String>,
    avg_frame_rate: Option<String>,
    start_pts: Option<i64>,
    duration_ts: Option<i64>,
    nb_frames: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
}

fn episode_video_output(
    command: &mut Command,
    length: u32,
    clock: RecordingRational,
    draft: bool,
    output: &Path,
) {
    let [preset, quality] = if draft {
        ["ultrafast", "26"]
    } else {
        ["veryfast", "18"]
    };
    command.arg("-frames:v").arg(length.to_string());
    command
        .args([
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            preset,
            "-crf",
            quality,
            "-bf",
            "0",
            "-g",
            "120",
            // The parts of a movie are made side by side.
            "-threads:v",
            "1",
            "-fps_mode",
            "passthrough",
            "-video_track_timescale",
        ])
        .arg(clock.numerator.to_string())
        .args(["-f", "mp4"])
        .arg(output);
}
fn speed(clip: &ResolvedEpisodeClip) -> RecordingRational {
    clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    })
}

// Preserve every original tick, then snap its retimed presentation to the
// first eligible output frame. Microsecond filter timestamps would round
// fractional-rate source frames to opposite sides of their own boundaries.
fn video_phase(
    source: RecordingRational,
    clock: RecordingRational,
    speed: RecordingRational,
    target_us: i128,
    target_base: i128,
) -> Result<String, String> {
    let common = i128::from(source.denominator / gcd(source.denominator, clock.numerator))
        * i128::from(clock.numerator);
    if common > i128::from(i32::MAX) {
        return Err("Source and project frame clocks have no supported common tick rate".into());
    }
    let divisor = MICROSECONDS * target_base;
    let remainder = target_us.rem_euclid(divisor) * common;
    let tick = target_us.div_euclid(divisor) * common + remainder.div_euclid(divisor);
    let fraction = remainder.rem_euclid(divisor);
    let fraction_gcd = gcd_wide(fraction, divisor);
    let mut slope_n = i128::from(clock.numerator) * i128::from(speed.denominator);
    let mut slope_d = common * i128::from(clock.denominator) * i128::from(speed.numerator);
    let slope_gcd = gcd_wide(slope_n, slope_d);
    slope_n /= slope_gcd;
    slope_d /= slope_gcd;
    let fraction_n = fraction / fraction_gcd;
    let fraction_d = divisor / fraction_gcd;
    let exact = |value: Option<i128>| {
        value
            .filter(|&value| value.abs() < (1i128 << 53))
            .ok_or("Episode time exceeds the codec's exact frame phase range")
    };
    exact(Some(tick))?;
    let coefficient = exact(fraction_d.checked_mul(slope_n))?;
    let bias = exact(fraction_n.checked_mul(slope_n))?;
    let denominator = exact(fraction_d.checked_mul(slope_d))?;
    let step = common / i128::from(clock.numerator) * i128::from(clock.denominator);
    Ok(format!(
        "settb=1/{common},setpts=ceil(((PTS-({tick}))*{coefficient}-{bias})/{denominator})*{step}"
    ))
}

fn episode_picture_filters(
    source: &EpisodeSource,
    clip: &ResolvedEpisodeClip,
    clock: RecordingRational,
    frame: u32,
    length: u32,
    size: [u32; 2],
) -> Result<(Option<i64>, String), String> {
    let absolute_end = i128::from(source.origin_us) + i128::from(clip.clip.source.end_us);
    let picture_frame = clip.picture_frame(frame);
    let (target, base) = picture_source_phase(clip, clock, picture_frame, source.origin_us)?;
    let seek = source.seek(target.div_euclid(base))?;
    let time_base = source.saved.time_base;
    let stop_pts = ceil(
        absolute_end * i128::from(time_base.denominator),
        MICROSECONDS * i128::from(time_base.numerator),
    );
    let phase = video_phase(time_base, clock, speed(clip), target, base)?;
    let hold = if clip.has_held_picture(frame) {
        ",trim=end_frame=1"
    } else {
        ""
    };
    // Repeat the exact first picture after normal phase sampling. Keep the continuing
    // program clock after this point for fades, overlay frames and the output stream.
    let picture_filter = episode_picture_filter(&source.saved, size[0], size[1]);
    let filter = format!(
        "trim=end_pts={stop_pts},{phase},fps=fps={}/{}:start_time=0:round=near{hold},tpad=stop_mode=clone:stop={length},{picture_filter}",
        clock.numerator, clock.denominator,
    );
    Ok((seek, filter))
}

fn episode_picture_filter(recording: &RecordingSource, width: u32, height: u32) -> String {
    let size = super::fit_scale(&width.to_string(), &height.to_string(), 2);
    format!(
        "{}scale={size}:{EPISODE_COLOR_SCALE},setsar=1,format=yuv420p,pad=w={width}:h={height}:x=(ow-iw)/2:y=(oh-ih)/2:color=black,setparams=range=limited:colorspace=bt709",
        recording.matrix_filter()
    )
}

/// Drops the color tags that FFmpeg copies from the recording to a preview PNG.
///
/// The movie puts sRGB graphics over the recording without a transfer change.
/// The untagged pixel values are the ones that a viewer of the movie sees, and
/// graphics keep the same relation to the picture.
pub(super) fn movie_pixels(png: &[u8]) -> Result<Vec<u8>, String> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let invalid = || "FFmpeg returned an invalid preview PNG".to_string();
    let mut chunks = png.strip_prefix(SIGNATURE).ok_or_else(invalid)?;
    let mut untagged = SIGNATURE.to_vec();
    while !chunks.is_empty() {
        let length = chunks.first_chunk().ok_or_else(invalid)?;
        let end = usize::try_from(u32::from_be_bytes(*length))
            .ok()
            .and_then(|length| length.checked_add(12))
            .filter(|end| *end <= chunks.len())
            .ok_or_else(invalid)?;
        let (chunk, rest) = chunks.split_at(end);
        if !matches!(
            &chunk[4..8],
            b"cICP" | b"cHRM" | b"gAMA" | b"sRGB" | b"iCCP"
        ) {
            untagged.extend_from_slice(chunk);
        }
        chunks = rest;
    }
    Ok(untagged)
}

fn ceil(numerator: i128, denominator: i128) -> i128 {
    numerator.div_euclid(denominator) + i128::from(numerator.rem_euclid(denominator) != 0)
}

fn gcd_wide(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::{episode_picture_filter, overlay_times};
    use std::process::Command;

    #[test]
    fn overlay_pictures_stay_until_the_next_one() {
        assert_eq!(overlay_times(&[0]), "N+0");
        assert_eq!(overlay_times(&[0, 1, 2]), "N+0");
        // Pictures 0, 1, 2 and 3 start at frames 0, 1, 40 and 90.
        assert_eq!(
            overlay_times(&[0, 1, 40, 90]),
            "N+0+gte(N,2)*38+gte(N,3)*49"
        );
    }

    #[test]
    fn preview_pictures_keep_pixels_and_lose_color_tags() {
        let mut tagged = Vec::new();
        let mut encoder = png::Encoder::new(&mut tagged, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_chunk(png::chunk::ChunkType(*b"cICP"), &[1, 1, 0, 1])
            .unwrap();
        writer
            .write_chunk(png::chunk::ChunkType(*b"gAMA"), &51_000_u32.to_be_bytes())
            .unwrap();
        writer
            .write_image_data(&[41, 86, 135, 204, 180, 133])
            .unwrap();
        writer.finish().unwrap();

        let plain = super::movie_pixels(&tagged).unwrap();
        crate::raster::check_chunks(&plain, true).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(&plain))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(pixels, [41, 86, 135, 204, 180, 133]);
        assert!(super::movie_pixels(&tagged[..tagged.len() - 3]).is_err());
        assert!(super::movie_pixels(b"text").is_err());
    }

    #[test]
    fn normalization_keeps_untagged_preview_color_without_darkening() {
        let Some(ffmpeg) = crate::test_ffmpeg::ffmpeg() else {
            return;
        };
        let recording: crate::recordings::RecordingSource = serde_json::from_value(serde_json::json!({
            "id":"take","path":"take.mp4","sha256":"0","byte_length":1,"duration_us":1,"width":96,"height":48,
            "rotation":0,"time_base":{"numerator":1,"denominator":24},"fps":{"numerator":24,"denominator":1},"video_stream_index":0
        }))
        .unwrap();
        let source = "nullsrc=s=96x48:r=24,geq=lum='if(lt(X,24),29,if(lt(X,48),225,if(lt(X,72),94,141)))':cb='if(lt(X,24),128,if(lt(X,36),99,155))':cr='if(lt(X,24),128,if(lt(X,36),182,74))'";
        let render = |filter: &str| {
            let output = Command::new(&ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-filter_threads",
                    "1",
                    "-f",
                    "lavfi",
                    "-i",
                    source,
                    "-vf",
                    filter,
                    "-frames:v",
                    "1",
                    "-threads:v",
                    "1",
                    "-pix_fmt",
                    "rgb24",
                    "-f",
                    "rawvideo",
                    "-",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout.len(), 96 * 48 * 3);
            output.stdout
        };
        for range in ["limited", "full"] {
            let tag = format!("setparams=range={range}");
            let preview = render(&tag);
            let normalized = render(&format!(
                "{tag},{}",
                episode_picture_filter(&recording, 96, 48)
            ));
            for channel in 0..3 {
                let mut error = 0;
                for (x, y) in [(12, 24), (36, 24), (60, 24), (84, 24)] {
                    let offset = 3 * (96 * y + x) + channel;
                    error += i32::from(normalized[offset]) - i32::from(preview[offset]);
                }
                assert!(
                    error.abs() <= 5,
                    "{range}, RGB channel {channel}: {error}/4"
                );
            }
        }
    }
}
