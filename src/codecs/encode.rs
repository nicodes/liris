use std::{
    fs::{self, File},
    io::{BufWriter, Write},
};

use super::{
    CodecTools,
    process::{Scratch, io_error},
};
use crate::{
    AnimationExport, AnimationOptions, Document, MOV_MAX_BYTES, WavDepth,
    animation_export::{AnimationPlan, frame_rate},
    mov_import::check_local_codec_container,
};

impl CodecTools {
    /// Encodes the saved timeline as H.264 MP4 and optionally encodes its mix as AAC.
    pub fn render_mp4(
        &self,
        document: &Document,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        captions: Option<&str>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        if !(1..=100).contains(&quality) {
            return Err("MP4 quality must be an integer from 1 to 100".into());
        }
        let options = AnimationOptions {
            background: Some(options.background.unwrap_or("#000000")),
            ..options
        };
        let mut plan = AnimationPlan::for_movie(document, options)?;
        let mut summary = plan.summary;
        if summary.width < 2
            || summary.height < 2
            || !summary.width.is_multiple_of(2)
            || !summary.height.is_multiple_of(2)
        {
            return Err(
                "H.264 MP4 requires even output width and height of at least two pixels".into(),
            );
        }
        let scratch = Scratch::new()?;
        let source = scratch.path("picture.rgba");
        let mut picture = BufWriter::new(File::create(&source).map_err(io_error)?);
        let mut captions = captions
            .map(|track| {
                crate::timeline::captions::CaptionOverlay::new(document, options.board, track)
            })
            .transpose()?;
        for frame in summary.from..=summary.to {
            check_cancelled(&mut cancelled)?;
            picture
                .write_all(&plan.frame_pixels_with_captions(document, frame, captions.as_mut())?)
                .map_err(io_error)?;
        }
        picture.flush().map_err(io_error)?;
        drop(picture);
        let audio_info = document.mov_audio_track(options.from, options.to, include_audio)?;
        let rate = frame_rate(summary.fps);
        summary.fps = f64::from(rate.0) / f64::from(rate.1);
        let mut command = self.ffmpeg();
        command
            .args([
                "-protocol_whitelist",
                "file",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
            ])
            .arg(format!("{}x{}", summary.width, summary.height))
            .arg("-framerate")
            .arg(format!("{}/{}", rate.0, rate.1))
            .arg("-i")
            .arg(source);
        if audio_info.is_some() {
            let range = document.video_audio_range(options.from, options.to)?;
            let wav = document.bounce_wav_checked(
                Some(range.start),
                Some(range.end),
                WavDepth::Pcm16,
                || check_cancelled(&mut cancelled),
            )?;
            command
                .args(["-protocol_whitelist", "file", "-f", "wav", "-i"])
                .arg(scratch.write("sound.wav", &wav)?);
        }
        let crf = 34 - (u32::from(quality) * 22 / 100);
        command
            .args([
                "-map", "0:v:0", "-c:v", "libx264", "-threads", "1", "-preset", "medium", "-crf",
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
        let bytes = encode_file(&scratch, &mut command, timescale, true, &mut cancelled)?;
        self.check_encoded_duration(
            &scratch,
            summary.frames,
            rate,
            audio_info.map(|audio| (audio.sample_frames, audio.sample_rate)),
            &mut cancelled,
        )?;
        summary.bytes = bytes.len() as u64;
        Ok((bytes, summary))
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
        let bytes = encode_file(&scratch, &mut command, rate, false, &mut cancelled)?;
        self.check_encoded_duration(&scratch, 0, (1, 1), Some((samples, rate)), &mut cancelled)?;
        Ok(bytes)
    }
}

fn encode_file(
    scratch: &Scratch,
    command: &mut std::process::Command,
    timescale: u32,
    video: bool,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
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
        .arg(timescale.to_string())
        .args(["-fs", &MOV_MAX_BYTES.to_string(), "-f", "mp4"])
        .arg(&output);
    scratch.run(command, None, Some((&output, MOV_MAX_BYTES)), cancelled)?;
    let bytes = fs::read(output).map_err(io_error)?;
    check_local_codec_container(&bytes, video)?;
    Ok(bytes)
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
