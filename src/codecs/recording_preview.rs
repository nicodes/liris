use std::{
    fs::{self, File},
    io::Seek,
    ops::Range,
    process::{Command, Stdio},
};

use crate::recordings::{
    RECORDING_PREVIEW_RATE, RecordingPicture, RecordingSound, RecordingSource,
};

use super::{
    CodecTools,
    process::{Scratch, io_error},
};

const PICTURE_LIMIT: u64 = 2 * 1024 * 1024;
const TIMESTAMP_LIMIT: u64 = 128 * 1024;
const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

impl CodecTools {
    pub(super) fn recording_decoder(&self, seek_us: Option<i64>) -> Command {
        let mut command = self.ffmpeg();
        command.args(["-copyts", "-xerror"]);
        if let Some(seek_us) = seek_us {
            // FFmpeg accepts signed integer microseconds. Seek to an absolute
            // container timestamp and keep every decoded frame in the preroll.
            command
                .args(["-seek_timestamp", "1", "-noaccurate_seek", "-ss"])
                .arg(format!("{seek_us}us"));
        }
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
            "-probesize",
            "5000000",
            "-analyzeduration",
            "5000000",
            "-i",
            "fd:",
        ]);
        command
    }

    pub(crate) fn recording_picture(
        &self,
        file: &mut File,
        source: &RecordingSource,
        seek_us: Option<i64>,
        stop: i64,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<RecordingPicture>, String> {
        let scratch = Scratch::new()?;
        let png = scratch.path("picture.png");
        let timestamps = scratch.path("timestamps.txt");
        let mut command = self.recording_decoder(seek_us);
        command
            .arg("-map")
            .arg(format!("0:{}", source.video_stream_index));
        // Overwrite the same private output for each eligible frame, retaining
        // only the last one. trim closes the stream at the first later frame.
        command.arg("-vf").arg(format!(
            "trim=end_pts={stop},scale=w=min({WIDTH}\\,iw):h=min({HEIGHT}\\,ih):force_original_aspect_ratio=decrease:reset_sar=1"
        ));
        command
            .args([
                "-enc_time_base",
                "demux",
                "-fps_mode",
                "passthrough",
                "-stats_enc_pre",
                "pipe:1",
                "-stats_enc_pre_fmt",
                "{pts} {tb}",
                "-c:v",
                "png",
                "-pix_fmt",
                "rgb24",
                "-threads:v",
                "1",
                "-f",
                "image2",
                "-update",
                "1",
            ])
            .arg(&png);
        file.rewind().map_err(io_error)?;
        scratch.run_with_input(
            &mut command,
            Some((&timestamps, TIMESTAMP_LIMIT)),
            Some((&png, PICTURE_LIMIT)),
            Stdio::from(file.try_clone().map_err(io_error)?),
            cancelled,
        )?;
        let stats = fs::read_to_string(timestamps).map_err(io_error)?;
        let mut presented = None;
        let clock = format!(
            "{}/{}",
            source.time_base.numerator, source.time_base.denominator
        );
        for line in stats.lines() {
            let Some((pts, base)) = line.split_once(' ') else {
                return Err("Invalid preview frame timestamp".into());
            };
            let pts = pts
                .parse::<i64>()
                .map_err(|_| "Invalid preview frame timestamp")?;
            if base != clock || pts >= stop || presented.is_some_and(|last| pts < last) {
                return Err("Recording picture timestamps differ from the source clock".into());
            }
            presented = Some(pts);
        }
        let Some(timestamp) = presented else {
            return Ok(None);
        };
        let png = fs::read(png).map_err(io_error)?;
        let (width, height) = image_size(&png).ok_or("Invalid recording preview PNG")?;
        Ok(Some(RecordingPicture {
            png,
            timestamp,
            time_base: source.time_base,
            width,
            height,
        }))
    }

    pub(crate) fn recording_sound(
        &self,
        file: &mut File,
        stream: u32,
        seek_us: Option<i64>,
        [input_anchor, output_anchor]: [i64; 2],
        samples: Range<i64>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<RecordingSound, String> {
        let scratch = Scratch::new()?;
        let pcm = scratch.path("sound.pcm");
        let count = u32::try_from(samples.end - samples.start)
            .map_err(|_| "Invalid audio preview length")?;
        let byte_count = u64::from(count) * 4;
        let mut command = self.recording_decoder(seek_us);
        command.arg("-map").arg(format!("0:{stream}"));
        command.arg("-af").arg(format!(
            "asettb=1/sr,atrim=start_pts={input_anchor},asetpts=PTS-({input_anchor}),aresample={RECORDING_PREVIEW_RATE}:ochl=stereo:async=1:min_hard_comp=0.000021:first_pts=0,asetpts=PTS+({output_anchor}),atrim=start_pts={}:end_pts={},asetpts=PTS-STARTPTS",
            samples.start, samples.end
        ));
        command.args([
            "-c:a",
            "pcm_s16le",
            "-threads:a",
            "1",
            "-f",
            "s16le",
            "pipe:1",
        ]);
        file.rewind().map_err(io_error)?;
        scratch.run_with_input(
            &mut command,
            Some((&pcm, byte_count)),
            None,
            Stdio::from(file.try_clone().map_err(io_error)?),
            cancelled,
        )?;
        let mut pcm = fs::read(pcm).map_err(io_error)?;
        if !pcm.len().is_multiple_of(4) || pcm.len() as u64 > byte_count {
            return Err("Invalid preview audio sample count".into());
        }
        // A track can finish before the picture. Preserve the requested clock,
        // including the silent remainder of its container interval.
        pcm.resize(byte_count as usize, 0);
        Ok(RecordingSound {
            wav: crate::audio::recording_pcm16_wav(RECORDING_PREVIEW_RATE, 2, count, &pcm)?,
            start_sample: samples.start,
            sample_count: count,
        })
    }
}

fn image_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.get(..16)? != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR" {
        return None;
    }
    let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    (width > 0 && width <= WIDTH && height > 0 && height <= HEIGHT).then_some((width, height))
}
