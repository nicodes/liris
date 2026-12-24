use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::{
    CodecTools,
    decode::{rational, units},
    encode::{ENCODER_THREADS, check_cancelled, movie_timescale, picture_input, publish},
    process::{Scratch, io_error},
};
use crate::{
    AnimationExport, AnimationOptions, Document, MOV_MAX_BYTES, WavDepth,
    animation_export::{
        AnimationPlan,
        draw::{Scene, default_render_jobs, draw_frames, in_order, stepped},
        frame_rate,
    },
    png_render::parse_background,
    raster::depth::{linear_to_srgb, srgb_to_linear},
};

/// ProRes picture profile for QuickTime output.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProResProfile {
    Proxy,
    Lt,
    Standard,
    #[default]
    Hq,
    #[serde(rename = "4444")]
    FourFourFourFour,
    #[serde(rename = "4444xq")]
    FourFourFourFourXq,
}

impl ProResProfile {
    /// Accepted CLI and HTTP profile names.
    pub const VALUES: &[&str] = &["proxy", "lt", "standard", "hq", "4444", "4444xq"];

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "proxy" => Ok(Self::Proxy),
            "lt" => Ok(Self::Lt),
            "standard" => Ok(Self::Standard),
            "hq" => Ok(Self::Hq),
            "4444" => Ok(Self::FourFourFourFour),
            "4444xq" => Ok(Self::FourFourFourFourXq),
            _ => Err("ProRes profile must be proxy, lt, standard, hq, 4444, or 4444xq".into()),
        }
    }

    pub fn supports_alpha(self) -> bool {
        matches!(self, Self::FourFourFourFour | Self::FourFourFourFourXq)
    }

    fn number(self) -> &'static str {
        match self {
            Self::Proxy => "0",
            Self::Lt => "1",
            Self::Standard => "2",
            Self::Hq => "3",
            Self::FourFourFourFour => "4",
            Self::FourFourFourFourXq => "5",
        }
    }

    fn codec_tag(self) -> &'static str {
        match self {
            Self::Proxy => "apco",
            Self::Lt => "apcs",
            Self::Standard => "apcn",
            Self::Hq => "apch",
            Self::FourFourFourFour => "ap4h",
            Self::FourFourFourFourXq => "ap4x",
        }
    }
}

/// Encoding choices for a ProRes QuickTime export from a saved project.
#[derive(Clone, Copy, Debug)]
pub struct ProResOptions {
    pub profile: ProResProfile,
    pub alpha: bool,
    pub include_audio: bool,
}

impl ProResOptions {
    pub fn validate(self, background: Option<&str>) -> Result<(), String> {
        if self.alpha && !self.profile.supports_alpha() {
            return Err("ProRes alpha requires the 4444 or 4444xq profile".into());
        }
        if self.alpha && background.is_some() {
            return Err("ProRes alpha requires a transparent background".into());
        }
        Ok(())
    }

    fn pixel_format(self) -> &'static str {
        match (self.profile.supports_alpha(), self.alpha) {
            (false, _) => "yuv422p10le",
            (true, false) => "yuv444p10le",
            (true, true) => "yuva444p10le",
        }
    }

    fn has_expected_chroma(self, actual: &str) -> bool {
        match (self.profile.supports_alpha(), self.alpha) {
            (false, _) => actual == "yuv422p10le",
            (true, false) => matches!(actual, "yuv444p10le" | "yuv444p12le"),
            (true, true) => matches!(actual, "yuva444p10le" | "yuva444p12le"),
        }
    }
}

/// The saved mix of a movie, as a WAV file.
struct Sound {
    file: PathBuf,
    frames: u32,
    rate: u32,
}

impl CodecTools {
    /// Encodes ProRes and optional stereo 24-bit PCM in memory.
    pub fn render_prores(
        &self,
        document: &Document,
        options: AnimationOptions<'_>,
        export: ProResOptions,
        captions: Option<&str>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        let scratch = Scratch::new()?;
        let (output, summary) = self.encode_prores(
            &scratch,
            document,
            options,
            export,
            captions,
            Some(MOV_MAX_BYTES),
            cancelled,
        )?;
        Ok((fs::read(output).map_err(io_error)?, summary))
    }

    /// Encodes a ProRes QuickTime movie of any length into a new file.
    pub fn write_prores(
        &self,
        path: &Path,
        document: &Document,
        options: AnimationOptions<'_>,
        export: ProResOptions,
        captions: Option<&str>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<AnimationExport, String> {
        let scratch = Scratch::beside(path)?;
        let (output, summary) = self.encode_prores(
            &scratch, document, options, export, captions, None, cancelled,
        )?;
        publish(&output, path)?;
        Ok(summary)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_prores(
        &self,
        scratch: &Scratch,
        document: &Document,
        options: AnimationOptions<'_>,
        export: ProResOptions,
        captions: Option<&str>,
        limit: Option<u64>,
        cancelled: impl FnMut() -> bool,
    ) -> Result<(PathBuf, AnimationExport), String> {
        export.validate(options.background)?;
        let matte = if export.alpha {
            None
        } else {
            let color = parse_background(options.background.unwrap_or("#000000"))?;
            Some(matte_lookup([color.red(), color.green(), color.blue()]))
        };
        let options = AnimationOptions {
            background: None,
            ..options
        };
        let mut summary = AnimationPlan::for_video(document, options)?.summary;
        let cancelled = RefCell::new(cancelled);
        let cancelled = || (*cancelled.borrow_mut())();
        let check = || check_cancelled(&mut || cancelled());
        let rate = frame_rate(summary.fps);
        summary.fps = f64::from(rate.0) / f64::from(rate.1);
        let audio = document
            .mov_audio_track(options.from, options.to, export.include_audio)?
            .map(|track| -> Result<_, String> {
                let range = document.video_audio_range(options.from, options.to)?;
                let wav = document.bounce_wav_checked(
                    Some(range.start),
                    Some(range.end),
                    WavDepth::Pcm24,
                    check,
                )?;
                Ok(Sound {
                    file: scratch.write("sound.wav", &wav)?,
                    frames: track.sample_frames,
                    rate: track.sample_rate,
                })
            })
            .transpose()?;
        let frames = stepped(summary.from, summary.to, options.step);
        let finish = |mut rgba: Vec<u8>| {
            if let Some(matte) = &matte {
                apply_matte(&mut rgba, matte);
            }
            Ok(rgba)
        };
        let output = self.encode_pictures(
            scratch,
            &mut summary,
            export,
            audio,
            limit,
            &cancelled,
            |send| {
                draw_frames(
                    Scene {
                        document,
                        options,
                        plan: AnimationPlan::for_video,
                        captions,
                    },
                    &frames,
                    &finish,
                    &check,
                    &mut |frame, pixels| {
                        let pixels = Arc::new(pixels);
                        (0..frame.hold).try_for_each(|_| send(Arc::clone(&pixels)))
                    },
                )
            },
        )?;
        Ok((output, summary))
    }

    /// Writes a ProRes 4444 movie with alpha from pictures that `draw` makes
    /// for each frame number of the range, as straight RGBA.
    pub(crate) fn write_transparent_prores(
        &self,
        path: &Path,
        summary: &mut AnimationExport,
        draw: &(dyn Fn(u32) -> Result<Vec<u8>, String> + Sync),
    ) -> Result<(), String> {
        let scratch = Scratch::beside(path)?;
        let export = ProResOptions {
            profile: ProResProfile::FourFourFourFour,
            alpha: true,
            include_audio: false,
        };
        let from = summary.from;
        let count = summary.frames;
        let output =
            self.encode_pictures(&scratch, summary, export, None, None, &|| false, |send| {
                in_order(
                    count,
                    default_render_jobs(),
                    &|| Ok(()),
                    &|(), index| draw(from + index),
                    &|| Ok(()),
                    &mut |_, pixels| send(Arc::new(pixels)),
                )
            })?;
        publish(&output, path)
    }

    /// Encodes the pictures that `produce` sends, and checks the movie.
    #[allow(clippy::too_many_arguments)]
    fn encode_pictures(
        &self,
        scratch: &Scratch,
        summary: &mut AnimationExport,
        export: ProResOptions,
        audio: Option<Sound>,
        limit: Option<u64>,
        cancelled: &dyn Fn() -> bool,
        produce: impl FnOnce(&mut dyn FnMut(Arc<Vec<u8>>) -> Result<(), String>) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        let rate = frame_rate(summary.fps);
        let mut command = self.ffmpeg();
        picture_input(&mut command, summary, rate);
        if let Some(sound) = &audio {
            command
                .args(["-protocol_whitelist", "file", "-f", "wav", "-i"])
                .arg(&sound.file);
        }
        command
            .args([
                "-map",
                "0:v:0",
                "-c:v",
                "prores_ks",
                "-threads",
                ENCODER_THREADS,
                "-profile:v",
                export.profile.number(),
                "-tag:v",
                export.profile.codec_tag(),
                "-alpha_bits",
                if export.alpha { "16" } else { "0" },
                "-vf",
            ])
            .arg(format!(
                "scale=out_color_matrix=bt709:out_range=tv,format={},setparams=range=limited:color_primaries=bt709:color_trc=bt709:colorspace=bt709",
                export.pixel_format()
            ))
            .args([
                "-colorspace",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_range",
                "tv",
                "-video_track_timescale",
            ])
            .arg(rate.0.to_string());
        if audio.is_some() {
            command.args(["-map", "1:a:0", "-c:a", "pcm_s24le"]);
        }
        let timescale = audio
            .as_ref()
            .map_or(rate.0, |sound| movie_timescale(rate.0, sound.rate));
        let output = scratch.path("output.mov");
        command
            .args([
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
                "-movflags",
                "+faststart+write_colr",
                "-use_editlist",
                "0",
                "-movie_timescale",
            ])
            .arg(timescale.to_string());
        if let Some(limit) = limit {
            command.args(["-fs", &limit.to_string()]);
        }
        command.args(["-f", "mov"]).arg(&output);
        scratch
            .feed(
                &mut command,
                (&output, limit.unwrap_or(u64::MAX)),
                cancelled,
                produce,
            )
            .map_err(|error| {
                if error.contains("Unknown encoder") && error.contains("prores_ks") {
                    "ProRes export requires a local FFmpeg build with the prores_ks encoder.".into()
                } else {
                    error
                }
            })?;
        let probe = self.probe_prores(scratch, &output, &mut || cancelled())?;
        probe.validate(
            *summary,
            rate,
            export,
            audio.map(|sound| (sound.frames, sound.rate)),
        )?;
        summary.bytes = fs::metadata(&output).map_err(io_error)?.len();
        Ok(output)
    }

    fn probe_prores(
        &self,
        scratch: &Scratch,
        file: &Path,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Probe, String> {
        let report = scratch.path("prores.json");
        let mut command = self.ffprobe();
        command
            .args([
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
                "-show_streams",
                "-of",
                "json",
                "-i",
            ])
            .arg(file);
        scratch.probe(&mut command, (&report, 131_072), Stdio::null(), cancelled)?;
        serde_json::from_slice(&fs::read(report).map_err(io_error)?)
            .map_err(|error| format!("cannot read encoded ProRes streams: {error}"))
    }
}

fn matte_lookup(background: [f32; 3]) -> Vec<[u8; 3]> {
    let background = background.map(srgb_to_linear);
    let values: [f32; 256] = std::array::from_fn(|value| srgb_to_linear(value as f32 / 255.0));
    let mut lookup = Vec::with_capacity(256 * 256);
    for alpha in 0..=255 {
        let opacity = alpha as f32 / 255.0;
        for &value in &values {
            let foreground = value * opacity;
            lookup.push(background.map(|channel| {
                (linear_to_srgb(foreground + channel * (1.0 - opacity)) * 255.0).round() as u8
            }));
        }
    }
    lookup
}

fn apply_matte(rgba: &mut [u8], lookup: &[[u8; 3]]) {
    for pixel in rgba.chunks_exact_mut(4) {
        if pixel[3] != 255 {
            let offset = usize::from(pixel[3]) * 256;
            for channel in 0..3 {
                pixel[channel] = lookup[offset + usize::from(pixel[channel])][channel];
            }
            pixel[3] = 255;
        }
    }
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
}

#[derive(Debug, Deserialize)]
struct Stream {
    codec_type: String,
    codec_name: String,
    codec_tag_string: String,
    start_pts: i64,
    duration_ts: u64,
    time_base: String,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    nb_frames: Option<String>,
    r_frame_rate: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
    color_space: Option<String>,
    color_range: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
}

impl Probe {
    fn validate(
        &self,
        summary: AnimationExport,
        rate: (u32, u32),
        export: ProResOptions,
        audio: Option<(u32, u32)>,
    ) -> Result<(), String> {
        if self.streams.len() != 1 + usize::from(audio.is_some()) {
            return Err("ProRes output has an unexpected stream count".into());
        }
        let picture = &self.streams[0];
        let recorded_rate = rational(
            picture
                .r_frame_rate
                .as_deref()
                .ok_or("missing ProRes frame rate")?,
        )?;
        let expected_clock = u64::from(rate.0) * u64::from(recorded_rate.1)
            == u64::from(rate.1) * u64::from(recorded_rate.0);
        if picture.codec_type != "video"
            || picture.codec_name != "prores"
            || picture.codec_tag_string != export.profile.codec_tag()
            || picture.start_pts != 0
            || picture.width != Some(summary.width)
            || picture.height != Some(summary.height)
            || !picture
                .pix_fmt
                .as_deref()
                .is_some_and(|format| export.has_expected_chroma(format))
            || picture.color_space.as_deref() != Some("bt709")
            || picture.color_primaries.as_deref() != Some("bt709")
            || picture.color_transfer.as_deref() != Some("bt709")
            // ProRes is always limited range. FFmpeg 6 does not report it.
            || !matches!(picture.color_range.as_deref(), None | Some("tv"))
        {
            return Err(format!(
                "ProRes output does not match the requested profile, alpha, dimensions, or Rec. 709 tags. ffprobe reports {picture:?}"
            ));
        }
        let picture_frames = units(
            picture.duration_ts,
            rational(&picture.time_base)?,
            rate,
            "ProRes picture",
        )?;
        if !expected_clock
            || picture_frames != summary.frames
            || picture
                .nb_frames
                .as_deref()
                .and_then(|n| n.parse::<u32>().ok())
                != Some(summary.frames)
        {
            return Err("ProRes picture timing differs from its requested frame range".into());
        }
        if let Some((frames, sample_rate)) = audio {
            let sound = &self.streams[1];
            let samples = units(
                sound.duration_ts,
                rational(&sound.time_base)?,
                (sample_rate, 1),
                "ProRes PCM",
            )?;
            if sound.codec_type != "audio"
                || sound.codec_name != "pcm_s24le"
                || sound.start_pts != 0
                || sound.channels != Some(2)
                || sound
                    .sample_rate
                    .as_deref()
                    .and_then(|rate| rate.parse::<u32>().ok())
                    != Some(sample_rate)
                || samples != frames
            {
                return Err("ProRes output PCM timing or format differs from the saved mix".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prores_matte_flattens_srgb_samples_in_linear_light() {
        let lookup = matte_lookup([0.0, 0.0, 0.0]);
        let mut pixels = [255, 128, 0, 128, 255, 255, 255, 0, 76, 21, 23, 255];
        apply_matte(&mut pixels, &lookup);
        assert_eq!(pixels, [188, 93, 0, 255, 0, 0, 0, 255, 76, 21, 23, 255]);
    }

    #[test]
    fn prores_validates_fractional_picture_and_pcm_boundaries() {
        let mut probe: Probe = serde_json::from_value(serde_json::json!({"streams":[
            {"codec_type":"video","codec_name":"prores","codec_tag_string":"ap4h",
             "start_pts":0,"duration_ts":8008,"time_base":"1/30000","width":96,"height":64,
             "pix_fmt":"yuva444p12le","nb_frames":"8","r_frame_rate":"30000/1001",
             "color_space":"bt709","color_range":"tv","color_primaries":"bt709","color_transfer":"bt709"},
            {"codec_type":"audio","codec_name":"pcm_s24le","codec_tag_string":"in24",
             "start_pts":0,"duration_ts":12813,"time_base":"1/48000","sample_rate":"48000","channels":2}
        ]})).unwrap();
        let summary = AnimationExport {
            width: 96,
            height: 64,
            from: 2,
            to: 9,
            frames: 8,
            fps: 30_000.0 / 1001.0,
            bytes: 0,
        };
        let export = ProResOptions {
            profile: ProResProfile::FourFourFourFour,
            alpha: true,
            include_audio: true,
        };
        let validate = |probe: &Probe| {
            probe.validate(summary, (30_000, 1_001), export, Some((12_813, 48_000)))
        };
        validate(&probe).unwrap();
        probe.streams[1].duration_ts -= 1;
        assert!(validate(&probe).unwrap_err().contains("PCM timing"));
        probe.streams[1].duration_ts += 1;
        probe.streams[0].duration_ts -= 1;
        assert!(validate(&probe).unwrap_err().contains("ProRes picture"));
        probe.streams[0].duration_ts += 1;
        probe.streams[0].pix_fmt = Some("yuv444p12le".into());
        assert!(validate(&probe).unwrap_err().contains("alpha"));
        assert!(export.validate(Some("#ffffff")).is_err());
    }
}
