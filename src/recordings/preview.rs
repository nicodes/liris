use std::{
    fs::{File, Metadata},
    str::FromStr,
};

use serde::Serialize;

use super::{
    RecordingRational, RecordingRoot, RecordingSource, local_error, proxy::VerifiedProxy, root,
};
use crate::CodecTools;

pub const RECORDING_PREVIEW_MAX_MS: u32 = 2_000;
pub const RECORDING_PREVIEW_RATE: u32 = 48_000;
const MICROS: i128 = 1_000_000;

/// Exact nonnegative time in seconds, measured from the recording's container origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RecordingTime {
    numerator: u64,
    denominator: u32,
}

impl RecordingTime {
    pub fn new(numerator: u64, denominator: u32) -> Result<Self, String> {
        if denominator == 0 {
            return Err("Recording time requires a positive denominator".into());
        }
        let divisor = gcd(numerator, u64::from(denominator));
        Ok(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor as u32,
        })
    }

    /// Converts a zero-based frame using the document's saved rational movie clock.
    pub fn from_project_frame(document: &crate::Document, frame: u32) -> Result<Self, String> {
        let timeline = document.require_timeline()?;
        if frame >= timeline.frames {
            return Err(format!(
                "Project frame must be between 0 and {}",
                timeline.frames - 1
            ));
        }
        let (fps, seconds) = crate::animation_export::frame_rate(timeline.fps);
        Self::new(u64::from(frame) * u64::from(seconds), fps)
    }
}

impl FromStr for RecordingTime {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid =
            || "Recording time must be nonnegative decimal seconds or a fraction".to_owned();
        let digits =
            |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        if text.len() > 32 {
            return Err(invalid());
        }
        if let Some((numerator, denominator)) = text.split_once('/') {
            if !digits(numerator) || !digits(denominator) {
                return Err(invalid());
            }
            return Self::new(
                numerator.parse().map_err(|_| invalid())?,
                denominator.parse().map_err(|_| invalid())?,
            );
        }
        let (seconds, fraction) = text
            .split_once('.')
            .map_or((text, None), |(a, b)| (a, Some(b)));
        if !digits(seconds) || fraction.is_some_and(|part| part.len() > 9 || !digits(part)) {
            return Err(invalid());
        }
        let denominator = 10u32.pow(fraction.map_or(0, |part| part.len() as u32));
        let seconds = seconds.parse::<u64>().map_err(|_| invalid())?;
        let fraction = fraction
            .map_or(Ok(0), str::parse::<u64>)
            .map_err(|_| invalid())?;
        let numerator = seconds
            .checked_mul(u64::from(denominator))
            .and_then(|whole| whole.checked_add(fraction))
            .ok_or_else(invalid)?;
        Self::new(numerator, denominator)
    }
}

/// One picture and its original presentation timestamp in stream ticks.
pub struct RecordingPicture {
    pub png: Vec<u8>,
    pub timestamp: i64,
    pub time_base: RecordingRational,
    pub width: u32,
    pub height: u32,
}

/// A bounded stereo PCM16 preview on the container's 48 kHz clock.
pub struct RecordingSound {
    pub wav: Vec<u8>,
    pub start_sample: i64,
    pub sample_count: u32,
    pub warning: Option<String>,
}

impl RecordingSound {
    /// Reads the PCM from the canonical stereo WAV emitted by the recording reader.
    pub fn pcm16_stereo(&self) -> Result<Vec<[i16; 2]>, String> {
        let pcm = self.wav.get(44..).ok_or("Invalid recording preview WAV")?;
        if pcm.len() as u64 != u64::from(self.sample_count) * 4 {
            return Err("Invalid recording preview WAV length".into());
        }
        Ok(pcm
            .chunks_exact(4)
            .map(|frame| {
                [
                    i16::from_le_bytes([frame[0], frame[1]]),
                    i16::from_le_bytes([frame[2], frame[3]]),
                ]
            })
            .collect())
    }
}

/// An open, verified source. A reader can serve successive seeks without rehashing
/// the full file. Each decode checks that the same handle has remained unchanged.
pub struct RecordingReader {
    source: RecordingSource,
    file: File,
    identity: Metadata,
    tools: CodecTools,
    origin: i64,
    source_origin: i64,
    source_time_base: RecordingRational,
    audio_end_sample: Option<i64>,
}

impl RecordingRoot {
    /// Reads an exact original display frame at native resolution within Photo's asset limits.
    pub fn native_picture_at(
        &self,
        source: &RecordingSource,
        time: RecordingTime,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(RecordingPicture, i64), String> {
        if u64::from(source.width) * u64::from(source.height) > crate::PNG_MAX_PIXELS {
            return Err("The native picture exceeds the editable Photo pixel limit".into());
        }
        let mut reader = self.preview_reader(source)?;
        let selected = reader.picture_at(time, cancelled)?;
        let scale = i128::from(selected.time_base.numerator) * MICROS;
        let at = bounded(
            (i128::from(selected.timestamp) * scale)
                .div_euclid(i128::from(selected.time_base.denominator)),
        )?;
        let mut previous = None;
        for preroll in [500_000, 4_000_000, 16_000_000] {
            let seek = reader.seek_before(at, preroll);
            if previous == Some(seek) {
                break;
            }
            previous = Some(seek);
            let picture = reader.tools.recording_native_picture(
                &mut reader.file,
                &reader.source,
                seek,
                selected.timestamp,
                cancelled,
            )?;
            reader.check()?;
            if let Some(picture) = picture {
                if u64::from(picture.width) * u64::from(picture.height) > crate::PNG_MAX_PIXELS {
                    return Err(
                        "The rotated native picture exceeds the editable Photo pixel limit".into(),
                    );
                }
                return Ok((picture, reader.origin));
            }
        }
        Err("The exact native-resolution original picture could not be decoded".into())
    }

    /// Verifies source bytes once, then holds the verified file open for bounded decoding.
    pub fn preview_reader(&self, source: &RecordingSource) -> Result<RecordingReader, String> {
        let file = self.open_verified(source)?;
        let identity = file.metadata().map_err(local_error)?;
        let tools = CodecTools::discover()?;
        let probed = tools.probe_recording(&file)?;
        if probed.video_stream_index != source.video_stream_index
            || probed.time_base != source.time_base
            || probed.duration_us != source.duration_us
            || probed.width != source.width
            || probed.height != source.height
            || probed.audio != source.audio
        {
            return Err("Linked recording stream metadata differs from the saved source".into());
        }
        let reader = RecordingReader {
            source: source.clone(),
            file,
            identity,
            tools,
            origin: probed.start_time_us,
            source_origin: probed.start_time_us,
            source_time_base: source.time_base,
            audio_end_sample: probed.audio_end_sample,
        };
        reader.check()?;
        Ok(reader)
    }
}

impl RecordingReader {
    /// Opens a scoped preview reader from an already-verified cached proxy.
    /// No access to the original recording root is needed.
    pub fn from_proxy(source: &RecordingSource, proxy: VerifiedProxy) -> Result<Self, String> {
        let (file, identity, proxy) = proxy.into_recording(source)?;
        let representation = RecordingSource {
            id: source.id.clone(),
            path: source.path.clone(),
            sha256: proxy.sha256,
            byte_length: proxy.byte_length,
            duration_us: source.duration_us,
            width: proxy.width,
            height: proxy.height,
            rotation: proxy.rotation,
            time_base: proxy.time_base,
            fps: proxy.fps,
            video_stream_index: proxy.video_stream_index,
            // A proxy keeps the coded values of the recording.
            matrix: source.matrix,
            audio: proxy.audio,
            transcript: None,
            speaker_aliases: Default::default(),
            slate: source.slate.clone(),
        };
        let reader = Self {
            source: representation,
            file,
            identity,
            tools: CodecTools::discover()?,
            origin: proxy.origin_us,
            source_origin: proxy.source_origin_us,
            source_time_base: source.time_base,
            audio_end_sample: proxy.audio_end_sample,
        };
        reader.check()?;
        Ok(reader)
    }

    /// The original recording's reference clock, also available during offline preview.
    pub fn source_clock(&self) -> (i64, RecordingRational) {
        (self.source_origin, self.source_time_base)
    }

    /// The first original-clock 48 kHz sample at or after the requested relative time.
    pub fn source_sample_at(&self, time: RecordingTime) -> Result<i64, String> {
        let denominator = i128::from(time.denominator);
        let source_time =
            i128::from(time.numerator) * MICROS + i128::from(self.source_origin) * denominator;
        bounded(ceil(
            source_time * i128::from(RECORDING_PREVIEW_RATE),
            MICROS * denominator,
        ))
    }

    pub fn origin_us(&self) -> i64 {
        self.origin
    }

    fn check(&self) -> Result<(), String> {
        if !root::same_file(&self.identity, &self.file.metadata().map_err(local_error)?) {
            return Err("Linked recording changed during preview".into());
        }
        Ok(())
    }

    // Returns the requested absolute presentation time as a fraction of a second.
    fn absolute(&self, time: RecordingTime) -> Result<(i128, i128), String> {
        let relative = i128::from(time.numerator) * MICROS;
        let denominator = i128::from(time.denominator);
        if relative >= i128::from(self.source.duration_us) * denominator {
            return Err("Recording time is outside the source duration".into());
        }
        Ok((
            relative + i128::from(self.origin) * denominator,
            MICROS * denominator,
        ))
    }

    /// Decodes the last presented frame at or before `time`.
    pub fn picture_at(
        &mut self,
        time: RecordingTime,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<RecordingPicture, String> {
        self.check()?;
        let (target, denominator) = self.absolute(time)?;
        let rate = self.source.time_base;
        let at_us = bounded((target * MICROS).div_euclid(denominator))?;
        let ticks = (target * i128::from(rate.denominator))
            .div_euclid(denominator * i128::from(rate.numerator));
        let stop = bounded(ticks + 1)?;
        if u64::from(self.source.width) * u64::from(self.source.height) > 33_554_432 {
            return Err("Recording picture exceeds the 33 megapixel preview limit".into());
        }
        // Starting before the requested point allows reordered frames at a GOP boundary.
        let mut previous = None;
        for preroll in [500_000, 4_000_000, 16_000_000] {
            let seek = self.seek_before(at_us, preroll);
            if previous == Some(seek) {
                break;
            }
            previous = Some(seek);
            let result = self.tools.recording_picture(
                &mut self.file,
                &self.source,
                seek,
                stop,
                cancelled,
            )?;
            self.check()?;
            if let Some(picture) = result {
                return Ok(picture);
            }
        }
        Err("Recording has no decodable picture at or before this time".into())
    }

    /// Decodes a short interval beginning on the first 48 kHz sample at or after
    /// `time`. The interval is clipped at the recording's end.
    pub fn sound_at(
        &mut self,
        time: RecordingTime,
        duration_ms: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<RecordingSound>, String> {
        self.check()?;
        if !(1..=RECORDING_PREVIEW_MAX_MS).contains(&duration_ms) {
            return Err(format!(
                "Recording preview duration must be 1–{RECORDING_PREVIEW_MAX_MS} ms"
            ));
        }
        let (target, denominator) = self.absolute(time)?;
        let Some(audio) = &self.source.audio else {
            return Ok(None);
        };
        if !(8_000..=192_000).contains(&audio.sample_rate) || audio.channels > 8 {
            return Err(
                "Recording preview supports 8–192 kHz audio with up to eight channels".into(),
            );
        }
        let rate = i128::from(RECORDING_PREVIEW_RATE);
        let begin = bounded(ceil(target * rate, denominator))?;
        let length = i64::from(duration_ms) * i64::from(RECORDING_PREVIEW_RATE / 1_000);
        let eof = bounded(ceil(
            (i128::from(self.origin) + i128::from(self.source.duration_us)) * rate,
            MICROS,
        ))?;
        let end = begin
            .checked_add(length)
            .ok_or("Recording sample time exceeds the preview range")?
            .min(eof);
        if end <= begin {
            return Err("There are no 48 kHz samples in this interval".into());
        }
        let at_us = bounded((target * MICROS).div_euclid(denominator))?;
        let warm_up = at_us.saturating_sub(1_000_000).max(self.origin);
        // Start resampling at a point present on both sample clocks. Restarting
        // at an arbitrary decoded packet changes the fractional resampling phase.
        let input_rate = i128::from(audio.sample_rate);
        let common_rate = i128::from(gcd(
            u64::from(audio.sample_rate),
            u64::from(RECORDING_PREVIEW_RATE),
        ));
        let anchor = (i128::from(warm_up) * common_rate).div_euclid(MICROS);
        let seek = self.seek_before(bounded((anchor * MICROS).div_euclid(common_rate))?, 500_000);
        let preroll = [
            bounded(anchor * (input_rate / common_rate))?,
            bounded(anchor * (rate / common_rate))?,
        ];
        let (mut sound, decoded_samples) = self.tools.recording_sound(
            &mut self.file,
            audio.stream_index,
            seek,
            preroll,
            begin..end,
            cancelled,
        )?;
        self.check()?;
        let missing = crate::codecs::missing_recording_audio(
            i128::from(begin)..i128::from(end),
            self.audio_end_sample,
            u64::from(decoded_samples),
        );
        sound.warning = (missing > 0)
            .then(|| crate::codecs::recording_audio_warning(&self.source.path, missing));
        Ok(Some(sound))
    }

    fn seek_before(&self, time_us: i64, preroll_us: i64) -> Option<i64> {
        let seek = time_us.saturating_sub(preroll_us);
        (seek > self.origin).then_some(seek)
    }
}

fn bounded(value: i128) -> Result<i64, String> {
    i64::try_from(value).map_err(|_| "Recording time exceeds the preview range".into())
}

fn ceil(value: i128, denominator: i128) -> i128 {
    value.div_euclid(denominator) + i128::from(value.rem_euclid(denominator) != 0)
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
