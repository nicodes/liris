use std::{
    fs::{self, File},
    io::{Cursor, Seek},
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
        self.recording_picture_range(file, source, seek_us, (None, stop), None, cancelled)
    }

    pub(crate) fn recording_native_picture(
        &self,
        file: &mut File,
        source: &RecordingSource,
        seek_us: Option<i64>,
        timestamp: i64,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<RecordingPicture>, String> {
        let stop = timestamp
            .checked_add(1)
            .ok_or("Recording timestamp exceeds the picture range")?;
        let range = (Some(timestamp), stop);
        let Some(picture) =
            self.recording_picture_range(file, source, seek_us, range, None, cancelled)?
        else {
            return Ok(None);
        };
        if photo_color(&picture.png)? != NativeColor::ConvertSdr {
            return Ok(Some(picture));
        }

        // Decode this same presentation timestamp with the source frame's
        // YUV range, matrix, primaries and transfer feeding a real SDR conversion.
        // Stream-level ffprobe tags can omit primaries and transfer present here.
        let dimensions = (picture.width, picture.height);
        let converted = self
            .recording_picture_range(file, source, seek_us, range, Some(dimensions), cancelled)?
            .ok_or("The selected recording frame could not be converted to sRGB")?;
        if (converted.width, converted.height) != dimensions
            || photo_color(&converted.png)? != NativeColor::Srgb
        {
            return Err(
                "Recording color conversion did not produce the expected native sRGB picture"
                    .into(),
            );
        }
        Ok(Some(converted))
    }

    fn recording_picture_range(
        &self,
        file: &mut File,
        source: &RecordingSource,
        seek_us: Option<i64>,
        (native_timestamp, stop): (Option<i64>, i64),
        srgb_size: Option<(u32, u32)>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<RecordingPicture>, String> {
        let scratch = Scratch::new()?;
        let png = scratch.path("picture.png");
        let timestamps = scratch.path("timestamps.txt");
        let mut command = self.recording_decoder(seek_us);
        command
            .arg("-map")
            .arg(format!("0:{}", source.video_stream_index));
        let output_limit = if let Some(start) = native_timestamp {
            // Decode the exact picture already located on the stream clock.
            // Compress only that picture at native resolution.
            let mut filter = format!("trim=start_pts={start}:end_pts={stop}");
            if let Some((width, height)) = srgb_size {
                // colorspace processes an even scratch image. Pad only beyond
                // the right/bottom edges and restore the original display extent.
                filter.push_str(&format!(
                    ",format=yuv444p12le,pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0,colorspace=space=bt709:range=pc:primaries=bt709:trc=srgb:format=yuv444p12,crop={width}:{height}:0:0,scale=in_color_matrix=bt709:in_range=pc:out_range=pc:flags=accurate_rnd+full_chroma_int,format=rgb24"
                ));
                command.args([
                    "-color_primaries",
                    "bt709",
                    "-color_trc",
                    "iec61966-2-1",
                    "-colorspace",
                    "rgb",
                    "-color_range",
                    "pc",
                ]);
            }
            command.arg("-vf").arg(filter).args(["-frames:v", "1"]);
            crate::PNG_IMPORT_MAX_BYTES as u64
        } else {
            // Retain only the last eligible image in the bounded preview.
            command.arg("-vf").arg(format!(
                "trim=end_pts={stop},scale=w=min({WIDTH}\\,iw):h=min({HEIGHT}\\,ih):force_original_aspect_ratio=decrease:reset_sar=1"
            ));
            PICTURE_LIMIT
        };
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
            Some((&png, output_limit)),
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
            if base != clock
                || pts >= stop
                || native_timestamp.is_some_and(|target| pts != target)
                || presented.is_some_and(|last| pts < last)
            {
                return Err("Recording picture timestamps differ from the source clock".into());
            }
            presented = Some(pts);
        }
        let Some(timestamp) = presented else {
            return Ok(None);
        };
        let png = fs::read(png).map_err(io_error)?;
        let (width, height) =
            image_size(&png, native_timestamp.is_some()).ok_or("Invalid recording preview PNG")?;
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

#[derive(Debug, Eq, PartialEq)]
enum NativeColor {
    Untagged,
    Srgb,
    ConvertSdr,
}

/// Inspect only a PNG emitted by our local recording decoder. This does not
/// grant input PNGs any exemption from Photo's profile validation.
fn photo_color(bytes: &[u8]) -> Result<NativeColor, String> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: crate::PNG_IMPORT_MAX_BYTES,
        },
    );
    decoder.set_ignore_text_chunk(true);
    let reader = decoder
        .read_info()
        .map_err(|error| format!("Invalid native picture PNG: {error}"))?;
    let info = reader.info();
    if info.icc_profile.is_some()
        || info.mastering_display_color_volume.is_some()
        || info.content_light_level.is_some()
    {
        return Err(
            "This native recording picture has a color profile outside the supported SDR scope"
                .into(),
        );
    }
    match info.coding_independent_code_points {
        None if info.srgb.is_some() => Ok(NativeColor::Srgb),
        None => Ok(NativeColor::Untagged),
        Some(color)
            if info.srgb.is_none()
                && matches!(color.color_primaries, 1 | 5 | 6)
                && matches!(color.transfer_function, 1 | 6 | 13)
                && color.matrix_coefficients == 0
                && color.is_video_full_range_image =>
        {
            Ok(NativeColor::ConvertSdr)
        }
        Some(_) => Err(
            "This native recording picture has color tags outside the supported SDR scope".into(),
        ),
    }
}

fn image_size(png: &[u8], native: bool) -> Option<(u32, u32)> {
    if png.get(..16)? != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR" {
        return None;
    }
    let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    let valid = if native {
        width <= crate::PNG_MAX_DIMENSION
            && height <= crate::PNG_MAX_DIMENSION
            && u64::from(width) * u64::from(height) <= crate::PNG_MAX_PIXELS
    } else {
        width <= WIDTH && height <= HEIGHT
    };
    (valid && width > 0 && height > 0).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::{NativeColor, image_size, photo_color};

    fn header(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png
    }

    fn colored_sample(cicp: Option<[u8; 4]>) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 3, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        if let Some(data) = cicp {
            writer
                .write_chunk(png::chunk::ChunkType(*b"cICP"), &data)
                .unwrap();
        }
        writer
            .write_image_data(&[41, 86, 135, 124, 142, 161, 204, 180, 133])
            .unwrap();
        writer.finish().unwrap();
        bytes
    }

    #[test]
    fn recording_only_conversion_gate_preserves_generic_png_restrictions() {
        let legacy = colored_sample(None);
        assert_eq!(photo_color(&legacy).unwrap(), NativeColor::Untagged);
        let tagged = colored_sample(Some([6, 1, 0, 1]));
        assert_eq!(photo_color(&tagged).unwrap(), NativeColor::ConvertSdr);
        assert!(crate::raster::normalized_png(&tagged).is_err());
        for tags in [[9, 16, 0, 1], [9, 18, 0, 1], [6, 1, 0, 0], [6, 2, 0, 1]] {
            assert!(photo_color(&colored_sample(Some(tags))).is_err());
        }
    }

    #[test]
    fn regular_and_native_picture_headers_have_independent_limits() {
        assert_eq!(image_size(&header(640, 360), false), Some((640, 360)));
        assert_eq!(image_size(&header(1280, 720), false), None);
        assert_eq!(image_size(&header(1280, 720), true), Some((1280, 720)));
        assert_eq!(image_size(&header(3840, 2160), true), Some((3840, 2160)));
        assert_eq!(image_size(&header(640, 0), true), None);
        assert_eq!(image_size(&header(9000, 9000), true), None);
        assert_eq!(image_size(&header(10, 10)[..20], true), None);
    }
}
