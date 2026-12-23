use std::{
    cell::RefCell,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use super::{
    CodecTools,
    process::{Scratch, io_error},
};
use crate::{
    AnimationExport, AnimationOptions, Document, MOV_MAX_BYTES, WavDepth,
    animation_export::{
        AnimationPlan,
        draw::{Scene, draw_frames, stepped},
        frame_rate,
    },
    mov_import::check_local_codec_container,
};

/// Threads of the picture encoder. The number is fixed, because the encoded
/// bytes depend on it. They must be the same on each machine.
pub(super) const ENCODER_THREADS: &str = "8";

/// Options of an H.264 MP4 export.
#[derive(Clone, Copy, Debug)]
pub struct Mp4Options<'a> {
    pub quality: u8,
    pub include_audio: bool,
    pub captions: Option<&'a str>,
}

impl CodecTools {
    /// Encodes the saved timeline as H.264 MP4 with its mix as AAC, in memory.
    pub fn render_mp4(
        &self,
        document: &Document,
        options: AnimationOptions<'_>,
        export: Mp4Options<'_>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        let scratch = Scratch::new()?;
        let (output, summary) = self.encode_mp4(
            &scratch,
            document,
            options,
            export,
            Some(MOV_MAX_BYTES),
            cancelled,
        )?;
        let bytes = fs::read(output).map_err(io_error)?;
        check_local_codec_container(&bytes, true)?;
        Ok((bytes, summary))
    }

    /// Encodes an H.264 MP4 of any length into a new file.
    pub fn write_mp4(
        &self,
        path: &Path,
        document: &Document,
        options: AnimationOptions<'_>,
        export: Mp4Options<'_>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<AnimationExport, String> {
        let scratch = Scratch::beside(path)?;
        let (output, summary) =
            self.encode_mp4(&scratch, document, options, export, None, cancelled)?;
        publish(&output, path)?;
        Ok(summary)
    }

    fn encode_mp4(
        &self,
        scratch: &Scratch,
        document: &Document,
        options: AnimationOptions<'_>,
        export: Mp4Options<'_>,
        limit: Option<u64>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(PathBuf, AnimationExport), String> {
        if !(1..=100).contains(&export.quality) {
            return Err("MP4 quality must be an integer from 1 to 100".into());
        }
        let options = AnimationOptions {
            background: Some(options.background.unwrap_or("#000000")),
            ..options
        };
        let mut summary = AnimationPlan::for_video(document, options)?.summary;
        if summary.width < 2
            || summary.height < 2
            || !summary.width.is_multiple_of(2)
            || !summary.height.is_multiple_of(2)
        {
            return Err(
                "H.264 MP4 requires even output width and height of at least two pixels".into(),
            );
        }
        let cancelled = RefCell::new(cancelled);
        let cancelled = || (*cancelled.borrow_mut())();
        let check = || check_cancelled(&mut || cancelled());
        let audio_info =
            document.mov_audio_track(options.from, options.to, export.include_audio)?;
        let rate = frame_rate(summary.fps);
        summary.fps = f64::from(rate.0) / f64::from(rate.1);
        let mut command = self.ffmpeg();
        picture_input(&mut command, &summary, rate);
        if audio_info.is_some() {
            let range = document.video_audio_range(options.from, options.to)?;
            let wav = document.bounce_wav_checked(
                Some(range.start),
                Some(range.end),
                WavDepth::Pcm16,
                check,
            )?;
            command
                .args(["-protocol_whitelist", "file", "-f", "wav", "-i"])
                .arg(scratch.write("sound.wav", &wav)?);
        }
        let crf = 34 - (u32::from(export.quality) * 22 / 100);
        command
            .args([
                "-map",
                "0:v:0",
                "-c:v",
                "libx264",
                "-threads",
                ENCODER_THREADS,
                "-preset",
                "medium",
                "-crf",
            ])
            .arg(crf.to_string())
            .args([
                "-vf",
                "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p,setparams=range=limited:color_primaries=bt709:color_trc=bt709:colorspace=bt709",
                "-video_track_timescale",
            ])
            .arg(rate.0.to_string());
        if audio_info.is_some() {
            command.args([
                "-map",
                "1:a:0",
                "-c:a",
                "aac",
                "-profile:a",
                "aac_low",
                "-b:a",
                "192k",
            ]);
        }
        let timescale =
            audio_info.map_or(rate.0, |audio| movie_timescale(rate.0, audio.sample_rate));
        let output = mp4_output(scratch, &mut command, timescale, limit);
        let frames = stepped(summary.from, summary.to, options.step);
        scratch.feed(
            &mut command,
            (&output, limit.unwrap_or(u64::MAX)),
            &cancelled,
            |send| {
                draw_frames(
                    Scene {
                        document,
                        options,
                        plan: AnimationPlan::for_video,
                        captions: export.captions,
                    },
                    &frames,
                    &Ok,
                    &check,
                    &mut |frame, pixels| {
                        let pixels = Arc::new(pixels);
                        (0..frame.hold).try_for_each(|_| send(Arc::clone(&pixels)))
                    },
                )
            },
        )?;
        self.check_encoded_duration(
            scratch,
            summary.frames,
            rate,
            audio_info.map(|audio| (audio.sample_frames, audio.sample_rate)),
            &mut || cancelled(),
        )?;
        summary.bytes = fs::metadata(&output).map_err(io_error)?.len();
        Ok((output, summary))
    }

    /// Encodes the saved stereo mix as AAC-LC in an M4A with an audible-sample edit list.
    pub fn render_aac(
        &self,
        document: &Document,
        start: Option<u32>,
        end: Option<u32>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let wav = document.bounce_wav_checked(start, end, WavDepth::Pcm16, || {
            check_cancelled(&mut cancelled)
        })?;
        self.encode_aac(&wav, cancelled)
    }

    /// Encodes a stereo PCM16 WAV bounce as AAC in an M4A.
    pub fn encode_aac(
        &self,
        wav: &[u8],
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let rate = u32::from_le_bytes(wav[24..28].try_into().expect("native WAV sample rate"));
        let samples = u32::from_le_bytes(wav[40..44].try_into().expect("native WAV data size")) / 4;
        if !matches!(rate, 44_100 | 48_000) {
            return Err("AAC export requires a 44100 or 48000 Hz mix".into());
        }
        let scratch = Scratch::new()?;
        let input = scratch.write("sound.wav", wav)?;
        let mut command = self.ffmpeg();
        command
            .args(["-protocol_whitelist", "file", "-f", "wav", "-i"])
            .arg(input)
            .args([
                "-map",
                "0:a:0",
                "-c:a",
                "aac",
                "-profile:a",
                "aac_low",
                "-b:a",
                "192k",
            ]);
        let output = mp4_output(&scratch, &mut command, rate, Some(MOV_MAX_BYTES));
        scratch.run(
            &mut command,
            None,
            Some((&output, MOV_MAX_BYTES)),
            &mut cancelled,
        )?;
        let bytes = fs::read(output).map_err(io_error)?;
        check_local_codec_container(&bytes, false)?;
        self.check_encoded_duration(&scratch, 0, (1, 1), Some((samples, rate)), &mut cancelled)?;
        Ok(bytes)
    }
}

/// Raw frames that arrive on standard input.
pub(super) fn picture_input(command: &mut Command, summary: &AnimationExport, rate: (u32, u32)) {
    command
        .args([
            "-protocol_whitelist",
            "pipe",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
        ])
        .arg(format!("{}x{}", summary.width, summary.height))
        .arg("-framerate")
        .arg(format!("{}/{}", rate.0, rate.1))
        .args(["-i", "pipe:0"]);
}

/// Gives the finished movie its name.
pub(super) fn publish(output: &Path, path: &Path) -> Result<(), String> {
    fs::File::open(output)
        .and_then(|file| file.sync_all())
        .and_then(|()| crate::export_file::publish(output, path))
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                crate::export_file::exists_message(path)
            } else {
                format!("cannot write {}: {error}", path.display())
            }
        })
}

fn mp4_output(
    scratch: &Scratch,
    command: &mut Command,
    timescale: u32,
    limit: Option<u64>,
) -> PathBuf {
    let output = scratch.path("output.mp4");
    command
        .args([
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-movflags",
            "+faststart+write_colr",
            "-use_editlist",
            "1",
            "-movie_timescale",
        ])
        .arg(timescale.to_string());
    if let Some(limit) = limit {
        command.args(["-fs", &limit.to_string()]);
    }
    command.args(["-f", "mp4"]).arg(&output);
    output
}

pub(super) fn movie_timescale(video: u32, audio: u32) -> u32 {
    let (mut a, mut b) = (video, audio);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (video / a)
        .checked_mul(audio)
        .filter(|scale| *scale <= i32::MAX as u32)
        .unwrap_or(1_000_000)
}

pub(super) fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        return Err("compressed media export cancelled".into());
    }
    Ok(())
}
