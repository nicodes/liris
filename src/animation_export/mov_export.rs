use std::{cell::RefCell, io::Write};

use serde::Serialize;

use super::{
    AnimationExport, AnimationOptions, AnimationPlan,
    draw::{Scene, draw_frames, stepped},
};
use crate::{
    Document, MAX_FILE_BYTES, VideoAudioRange, WavDepth, bounded_output::LimitedOutput,
    jpeg_render::encode_jpeg,
};

mod atoms;
use atoms::{AudioTrack, Sample, VideoTrack, movie_atom};

/// Maximum encoded size of a QuickTime MOV export, including audio.
pub const MOV_MAX_BYTES: u64 = MAX_FILE_BYTES;

/// The stereo PCM track that would be included in a MOV export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct MovAudioTrack {
    pub channels: u16,
    pub sample_rate: u32,
    pub sample_frames: u32,
    pub bit_depth: u16,
}

impl Document {
    /// Exports opaque Motion JPEG and optional stereo PCM16 in a QuickTime MOV.
    /// The background defaults to black and the frame range is inclusive.
    pub fn render_mov(
        &self,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
    ) -> Result<Vec<u8>, String> {
        self.mov_export(options, quality, include_audio)
            .map(|(bytes, _)| bytes)
    }

    /// Exports a MOV while polling for cancellation at frame and audio block boundaries.
    pub fn render_mov_cancellable(
        &self,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.encode_mov(options, quality, include_audio, None, None, is_cancelled)
            .map(|(bytes, _)| bytes)
    }

    pub(crate) fn mov_export(
        &self,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        self.mov_export_with_captions(options, quality, include_audio, None)
    }

    /// Exports Motion JPEG from the selected caption track and the saved frame content.
    pub fn render_mov_with_captions_cancellable(
        &self,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        track: &str,
        is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        self.encode_mov(
            options,
            quality,
            include_audio,
            None,
            Some(track),
            is_cancelled,
        )
        .map(|(bytes, _)| bytes)
    }

    pub(crate) fn mov_export_with_captions(
        &self,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        track: Option<&str>,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        self.encode_mov(options, quality, include_audio, None, track, || false)
    }

    /// Reports the PCM16 track selected for an inclusive MOV frame range.
    pub fn mov_audio_track(
        &self,
        from: Option<u32>,
        to: Option<u32>,
        include_audio: bool,
    ) -> Result<Option<MovAudioTrack>, String> {
        self.mov_audio_range(from, to, include_audio).map(|range| {
            range.map(|range| MovAudioTrack {
                channels: 2,
                sample_rate: range.sample_rate,
                sample_frames: range.end - range.start,
                bit_depth: 16,
            })
        })
    }

    fn mov_audio_range(
        &self,
        from: Option<u32>,
        to: Option<u32>,
        include_audio: bool,
    ) -> Result<Option<VideoAudioRange>, String> {
        if include_audio && self.audio.is_some() {
            self.video_audio_range(from, to).map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn render_mov_with_full_audio(
        &self,
        quality: u8,
        rate: u32,
        pcm: &[u8],
        is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if pcm.is_empty()
            || !pcm.len().is_multiple_of(4)
            || pcm.len() as u64 > MOV_MAX_BYTES
            || !matches!(rate, 44_100 | 48_000)
        {
            return Err("invalid full-source stereo PCM16 MOV soundtrack".into());
        }
        self.encode_mov(
            AnimationOptions::default(),
            quality,
            false,
            Some((rate, pcm)),
            None,
            is_cancelled,
        )
        .map(|(bytes, _)| bytes)
    }

    fn encode_mov(
        &self,
        options: AnimationOptions<'_>,
        quality: u8,
        include_audio: bool,
        full_audio: Option<(u32, &[u8])>,
        caption_track: Option<&str>,
        is_cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, AnimationExport), String> {
        if !(1..=100).contains(&quality) {
            return Err("JPEG quality must be an integer from 1 to 100".into());
        }
        let is_cancelled = RefCell::new(is_cancelled);
        let check = || {
            if (*is_cancelled.borrow_mut())() {
                Err("MOV export cancelled".to_owned())
            } else {
                Ok(())
            }
        };
        check()?;
        let options = AnimationOptions {
            background: Some(options.background.unwrap_or("#000000")),
            ..options
        };
        let mut summary = AnimationPlan::for_movie(self, options)?.summary;
        let rate = frame_rate(summary.fps);
        summary.fps = f64::from(rate.0) / f64::from(rate.1);
        let mut video = VideoTrack {
            width: summary.width as u16,
            height: summary.height as u16,
            timescale: rate.0,
            frame_ticks: rate.1,
            samples: vec![Sample::default(); summary.frames as usize],
        };
        let range = self.mov_audio_range(Some(summary.from), Some(summary.to), include_audio)?;
        let mut audio = range.map(|range| AudioTrack {
            rate: range.sample_rate,
            frames: range.end - range.start,
            offset: 0,
        });
        if let Some((rate, pcm)) = full_audio {
            audio = Some(AudioTrack {
                rate,
                frames: (pcm.len() / 4) as u32,
                offset: 0,
            });
        }
        let audio_bytes = audio.map_or(0, |track| u64::from(track.frames) * 4);
        // Sample sizes and offsets use fixed-size fields, so metadata size is exact
        // before any media is encoded. Keep that space and the PCM bytes available.
        let metadata_bytes = movie_atom(&video, audio).len() as u64;
        let mut output = LimitedOutput::new(MOV_MAX_BYTES, "MOV");
        output
            .write_all(b"\0\0\0\x14ftypqt  \0\0\0\0qt  ")
            .map_err(output_error)?;
        let mdat = output.bytes.len();
        output.write_all(b"\0\0\0\0mdat").map_err(output_error)?;
        let video_limit = MOV_MAX_BYTES
            .checked_sub(audio_bytes + metadata_bytes)
            .filter(|limit| *limit > output.bytes.len() as u64)
            .ok_or("The sound alone fills the 32 MiB of a Motion JPEG movie. Use an .mp4 file or --format prores, which have no limit")?;
        let too_large = || {
            "The Motion JPEG movie is larger than 32 MiB. Use an .mp4 file or --format prores, which have no limit"
                .to_owned()
        };
        let frames = stepped(summary.from, summary.to, options.step);
        draw_frames(
            Scene {
                document: self,
                options,
                plan: AnimationPlan::for_movie,
                captions: caption_track,
            },
            &frames,
            &|pixels| {
                encode_jpeg(
                    summary.width,
                    summary.height,
                    pixels,
                    quality,
                    MOV_MAX_BYTES,
                )
            },
            &check,
            &mut |frame, jpeg| {
                let first = (frame.number - summary.from) as usize;
                let offset = output.bytes.len() as u64;
                if offset + jpeg.len() as u64 > video_limit {
                    return Err(too_large());
                }
                // A held frame is stored once. All its samples point to it.
                video.samples[first..first + frame.hold as usize].fill(Sample {
                    offset: offset as u32,
                    size: jpeg.len() as u32,
                });
                output.write_all(&jpeg).map_err(output_error)
            },
        )?;
        check()?;
        if let Some(track) = &mut audio {
            let mix;
            let payload = if let Some((_, pcm)) = full_audio {
                pcm
            } else {
                let range = range.ok_or("missing range for MOV soundtrack")?;
                mix = self.bounce_wav_checked(
                    Some(range.start),
                    Some(range.end),
                    WavDepth::Pcm16,
                    check,
                )?;
                mix.get(44..)
                    .filter(|payload| {
                        payload.len() as u64 == audio_bytes && &mix[36..40] == b"data"
                    })
                    .ok_or("unexpected PCM16 mix header or size")?
            };
            check()?;
            track.offset = output.bytes.len() as u32;
            output.write_all(payload).map_err(output_error)?;
        }
        let mdat_size = (output.bytes.len() - mdat) as u32;
        output.bytes[mdat..mdat + 4].copy_from_slice(&mdat_size.to_be_bytes());
        output
            .write_all(&movie_atom(&video, audio))
            .map_err(output_error)?;
        check()?;
        summary.bytes = output.bytes.len() as u64;
        Ok((output.bytes, summary))
    }
}

fn output_error(error: std::io::Error) -> String {
    format!("cannot write MOV: {error}")
}

// Continued-fraction approximation bounded to a million ticks per video
// frame. The resulting numerator is at most 240 million for a valid timeline.
pub(crate) fn frame_rate(fps: f64) -> (u32, u32) {
    const MAX_DEN: u64 = 1_000_000;
    let mut older = (0_u64, 1_u64);
    let mut current = (1_u64, 0_u64);
    let mut value = fps;
    let error = |num, den| (num as f64 / den as f64 - fps).abs();
    loop {
        let whole = value.floor() as u64;
        if current.1 > 0 {
            let max_whole = (MAX_DEN - older.1) / current.1;
            if whole > max_whole {
                let boundary = (
                    older.0 + max_whole * current.0,
                    older.1 + max_whole * current.1,
                );
                if error(boundary.0, boundary.1) < error(current.0, current.1) {
                    current = boundary;
                }
                break;
            }
        }
        (older, current) = (
            current,
            (older.0 + whole * current.0, older.1 + whole * current.1),
        );
        if error(current.0, current.1) <= fps * f64::EPSILON || value == value.floor() {
            break;
        }
        value = 1.0 / value.fract();
    }
    (current.0 as u32, current.1 as u32)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{JPEG_DEFAULT_QUALITY, audio::WavPlacement};

    fn read_u32(data: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap())
    }

    fn boxes(mut bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
        std::iter::from_fn(move || {
            if bytes.is_empty() {
                return None;
            };
            let length = read_u32(bytes, 0) as usize;
            assert!(length >= 8 && length <= bytes.len());
            let (atom, rest) = bytes.split_at(length);
            bytes = rest;
            Some((&atom[4..8], &atom[8..]))
        })
    }

    fn find<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
        boxes(bytes).find(|(name, _)| *name == tag).unwrap().1
    }

    fn scene(fps: f64) -> Document {
        let mut doc = Document::new(40, 32).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"tile","kind":"rectangle","x":8,"y":8,"width":8,"height":8,"fill":"#dd3519"}),
            json!({"op":"set_timeline","fps":fps,"frames":8}),
            json!({"op":"set_key","id":"tile","frame":7,"x":22}),
            json!({"op":"set_key","id":"tile","frame":0,"x":8}),
            json!({"op":"add_board","id":"crop","name":"Crop","x":3,"y":4,"width":27,"height":19}),
        ]).unwrap();
        doc
    }

    fn add_audio(doc: &mut Document, rate: u32, frames: u32) {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        for index in 0..frames {
            let left = (index % 257) as i16 * 113;
            wav.extend_from_slice(&left.to_le_bytes());
            wav.extend_from_slice(&(-left).to_le_bytes());
        }
        doc.apply_wav(WavPlacement::new(&wav, "tone", 0).unwrap())
            .unwrap();
    }

    #[test]
    fn muxes_motion_jpeg_frames_with_crop_timing_and_black_background() {
        let doc = scene(30000.0 / 1001.0);
        let opts = AnimationOptions {
            board: Some("crop"),
            scale: 2.0,
            from: Some(2),
            to: Some(4),
            ..Default::default()
        };
        let bytes = doc.render_mov(opts, JPEG_DEFAULT_QUALITY, true).unwrap();
        assert_eq!(&bytes[4..12], b"ftypqt  ");
        assert_eq!(
            boxes(&bytes).map(|(kind, _)| kind).collect::<Vec<_>>(),
            [b"ftyp", b"mdat", b"moov"]
        );
        let media = find(find(find(&bytes, b"moov"), b"trak"), b"mdia");
        let mdhd = find(media, b"mdhd");
        assert_eq!((read_u32(mdhd, 12), read_u32(mdhd, 16)), (30000, 3003));
        let samples = find(find(media, b"minf"), b"stbl");
        assert_eq!(&find(samples, b"stsd")[12..16], b"jpeg");
        let offsets = find(samples, b"stco");
        let sizes = find(samples, b"stsz");
        assert_eq!(read_u32(offsets, 4), 3);
        assert_eq!(read_u32(sizes, 8), 3);
        assert!(
            doc.mov_audio_track(opts.from, opts.to, true)
                .unwrap()
                .is_none()
        );
        for index in 0..3 {
            let start = read_u32(offsets, 8 + 4 * index) as usize;
            let end = start + read_u32(sizes, 12 + 4 * index) as usize;
            let jpeg = &bytes[start..end];
            assert_eq!(
                start,
                if index == 0 {
                    28
                } else {
                    (read_u32(offsets, 4 + 4 * index) + read_u32(sizes, 8 + 4 * index)) as usize
                }
            );
            let frame = doc.at_frame(2 + index as u32).unwrap();
            assert_eq!(
                jpeg,
                frame
                    .render_jpeg(opts.board, 2, Some("#000000"), JPEG_DEFAULT_QUALITY)
                    .unwrap()
            );
            let decoded = Document::from_jpeg(jpeg, "frame").unwrap();
            assert_eq!(decoded.inspect()["width"], 54);
            assert_eq!(decoded.inspect()["height"], 38);
        }
        assert_eq!(
            bytes,
            doc.render_mov(opts, JPEG_DEFAULT_QUALITY, true).unwrap()
        );
    }

    #[test]
    fn muxes_exact_pcm16_samples_and_reports_both_supported_sample_rates() {
        for rate in [44_100, 48_000] {
            let mut doc = scene(29.97);
            add_audio(&mut doc, rate, 5_000);
            let opts = AnimationOptions {
                from: Some(1),
                to: Some(4),
                ..Default::default()
            };
            let baseline = doc.video_audio_range(opts.from, opts.to).unwrap();
            let wav = doc
                .bounce_wav(Some(baseline.start), Some(baseline.end))
                .unwrap();
            let (bytes, summary) = doc.mov_export(opts, 90, true).unwrap();
            assert_eq!(
                (summary.fps, summary.frames, summary.bytes),
                (29.97, 4, bytes.len() as u64)
            );
            let tracks = boxes(find(&bytes, b"moov"))
                .filter(|(kind, _)| *kind == b"trak")
                .map(|(_, track)| track)
                .collect::<Vec<_>>();
            assert_eq!(tracks.len(), 2);
            let audio = find(tracks[1], b"mdia");
            let mdhd = find(audio, b"mdhd");
            let frames = baseline.end - baseline.start;
            assert_eq!((read_u32(mdhd, 12), read_u32(mdhd, 16)), (rate, frames));
            let samples = find(find(audio, b"minf"), b"stbl");
            assert_eq!(&find(samples, b"stsd")[12..16], b"sowt");
            let sizes = find(samples, b"stsz");
            assert_eq!((read_u32(sizes, 4), read_u32(sizes, 8)), (4, frames));
            let offset = read_u32(find(samples, b"stco"), 8) as usize;
            assert_eq!(&bytes[offset..offset + frames as usize * 4], &wav[44..]);
            assert_eq!(
                doc.mov_audio_track(opts.from, opts.to, true).unwrap(),
                Some(MovAudioTrack {
                    channels: 2,
                    sample_rate: rate,
                    sample_frames: frames,
                    bit_depth: 16,
                })
            );
            assert!(
                doc.mov_audio_track(opts.from, opts.to, false)
                    .unwrap()
                    .is_none()
            );
            let silent = doc.render_mov(opts, 90, false).unwrap();
            assert_eq!(
                boxes(find(&silent, b"moov"))
                    .filter(|(kind, _)| *kind == b"trak")
                    .count(),
                1
            );
        }
    }

    #[test]
    fn keeps_standard_rates_distinct_and_bounds_fractional_frame_ticks() {
        for (fps, expected) in [
            (1.0, (1, 1)),
            (12.0, (12, 1)),
            (240.0, (240, 1)),
            (29.97, (2997, 100)),
            (30000.0 / 1001.0, (30000, 1001)),
            (24000.0 / 1001.0, (24000, 1001)),
            (59.94, (2997, 50)),
            (25.25, (101, 4)),
        ] {
            assert_eq!(frame_rate(fps), expected);
        }
        for fps in [
            1.00000000001,
            19.12345678901234,
            123.45678901234,
            239.999999999,
        ] {
            let (num, den) = frame_rate(fps);
            assert!(den <= 1_000_000 && num <= 240_000_000);
            assert!((f64::from(num) / f64::from(den) - fps).abs() < 1e-7);
        }
    }

    #[test]
    fn rejects_invalid_options_and_cancels_during_audio_mixing() {
        let mut doc = scene(12.0);
        add_audio(&mut doc, 48_000, 16_000);
        let opts = AnimationOptions {
            from: Some(0),
            to: Some(2),
            ..Default::default()
        };
        for quality in [0, 101] {
            assert!(
                doc.render_mov(opts, quality, true)
                    .unwrap_err()
                    .contains("quality")
            );
        }
        assert!(
            doc.render_mov(
                AnimationOptions {
                    background: Some("transparent"),
                    ..opts
                },
                90,
                true
            )
            .is_err()
        );
        assert!(
            doc.render_mov(
                AnimationOptions {
                    from: Some(99),
                    ..opts
                },
                90,
                true
            )
            .is_err()
        );
        assert!(
            doc.render_mov_cancellable(opts, 90, true, || true)
                .unwrap_err()
                .contains("cancelled")
        );
        let mut checks = 0;
        let error = doc
            .render_mov_cancellable(opts, 90, true, || {
                checks += 1;
                checks >= 10
            })
            .unwrap_err();
        assert_eq!(error, "MOV export cancelled");
        assert_eq!(checks, 10);
    }
}
