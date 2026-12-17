//! Bounded import of self-contained QuickTime JPEG and PCM footage.

mod atom;
mod local_container;
pub(crate) use local_container::check_local_codec_container;
mod placement;
pub(crate) use placement::MovPlacement;
mod samples;

use std::ops::Range;

use atom::{Atom, atoms, one, only, optional, u16_at, u32_at};
use samples::{Samples, sample_ranges};

use crate::{
    Document, MAX_FILE_BYTES, SEQUENCE_MAX_FRAMES, WAV_IMPORT_MAX_BYTES, raster::SequencePlacement,
    timeline::Timeline,
};

/// Maximum input bytes for a Motion JPEG QuickTime movie.
pub const MOV_IMPORT_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Codec {
    Jpeg(u32, u32),
    Pcm16(u32),
}

struct Track {
    id: u32,
    movie_ticks: u32,
    scale: u32,
    ticks_per_sample: u32,
    samples: Samples,
    codec: Codec,
}

impl Document {
    /// Imports a fixed-rate Motion JPEG movie with an optional stereo PCM16 soundtrack.
    pub fn from_mov(bytes: &[u8], id: &str) -> Result<Self, String> {
        Self::read_mov(bytes, id, true)
    }

    fn read_mov(bytes: &[u8], id: &str, include_audio: bool) -> Result<Self, String> {
        Self::decode_mov(bytes, id, true, include_audio, true, |_, _, _, _, _| Ok(()))
    }

    pub(crate) fn read_otio_mov(
        bytes: &[u8],
        picture: bool,
        audio: bool,
        check: impl FnOnce(u32, u32, u32, f64, Option<u32>) -> Result<(), String>,
    ) -> Result<Self, String> {
        Self::decode_mov(bytes, "source", picture, audio, false, check)
    }

    fn decode_mov(
        bytes: &[u8],
        id: &str,
        include_picture: bool,
        include_audio: bool,
        auto_link: bool,
        check: impl FnOnce(u32, u32, u32, f64, Option<u32>) -> Result<(), String>,
    ) -> Result<Self, String> {
        if bytes.len() > MOV_IMPORT_MAX_BYTES {
            return Err("MOV input exceeds 32 MiB".into());
        }
        let top = atoms(bytes, 0)?;
        only(
            &top,
            &[*b"ftyp", *b"moov", *b"mdat", *b"wide", *b"free", *b"skip"],
        )?;
        if let Some(brand) = optional(&top, b"ftyp")?
            && (brand.bytes.len() < 8
                || !brand.bytes.len().is_multiple_of(4)
                || (&brand.bytes[..4] != b"qt  "
                    && !brand.bytes[8..].chunks_exact(4).any(|part| part == b"qt  ")))
        {
            return Err("unsupported MOV file type; expected QuickTime".into());
        }
        let media = top
            .iter()
            .filter(|atom| &atom.kind == b"mdat")
            .map(Atom::range)
            .collect::<Vec<_>>();
        if media.is_empty() || media.len() > 16 {
            return Err("MOV requires 1 to 16 local media data atoms".into());
        }

        let moov = one(&top, b"moov")?;
        let children = atoms(moov.bytes, moov.payload_at)?;
        only(
            &children,
            &[*b"mvhd", *b"trak", *b"udta", *b"free", *b"skip"],
        )?;
        let (movie_scale, movie_ticks) = movie_header(one(&children, b"mvhd")?.bytes)?;
        let entries = children
            .iter()
            .filter(|atom| &atom.kind == b"trak")
            .collect::<Vec<_>>();
        if !(1..=2).contains(&entries.len()) {
            return Err("MOV requires one video track and at most one audio track".into());
        }
        let mut video = None;
        let mut audio = None;
        for entry in entries {
            let track = read_track(*entry, &media, movie_scale)?;
            let target = match track.codec {
                Codec::Jpeg(..) => &mut video,
                Codec::Pcm16(_) => &mut audio,
            };
            if target.replace(track).is_some() {
                return Err("MOV contains multiple tracks of the same media type".into());
            }
        }
        let video = video.ok_or("MOV lacks a supported JPEG video track")?;
        if let Some(audio) = &audio
            && audio.id == video.id
        {
            return Err("MOV contains duplicate track IDs".into());
        }
        let duration = audio.as_ref().map_or(video.movie_ticks, |audio| {
            audio.movie_ticks.max(video.movie_ticks)
        });
        if movie_ticks.abs_diff(duration) > 1 {
            return Err("MOV header duration does not match its tracks".into());
        }
        let mut ranges = video.samples.chunks.clone();
        if let Some(audio) = &audio {
            ranges.extend_from_slice(&audio.samples.chunks);
        }
        ranges.sort_unstable_by_key(|range| range.start);
        if ranges.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return Err("overlapping MOV media chunks".into());
        }

        let Codec::Jpeg(width, height) = video.codec else {
            return Err("MOV lacks a supported JPEG video track".into());
        };
        let frame_count = video.samples.count;
        let fps = f64::from(video.scale) / f64::from(video.ticks_per_sample);
        let sample_rate = audio.as_ref().and_then(|track| match track.codec {
            Codec::Pcm16(rate) => Some(rate),
            Codec::Jpeg(..) => None,
        });
        check(width, height, frame_count, fps, sample_rate)?;
        let mut doc = Self::new(width, height)?;
        doc.set_timeline(Timeline {
            fps,
            frames: frame_count,
        })?;
        if include_picture {
            let frames = video
                .samples
                .frames
                .iter()
                .map(|frame| &bytes[frame.clone()])
                .collect::<Vec<_>>();
            doc.apply_sequence(SequencePlacement::from_mov(&frames, id, (width, height))?)?;
        }
        if let Some(audio) = audio.filter(|_| include_audio) {
            let Codec::Pcm16(rate) = audio.codec else {
                return Err("invalid MOV audio track".into());
            };
            doc.import_mov_soundtrack(
                rate,
                audio.samples.count,
                audio.samples.chunks.into_iter().map(|range| &bytes[range]),
            )?;
            if auto_link && frame_count > 1 {
                // Imports keep independent sound when it does not align with the whole picture.
                doc.link_mov_soundtrack_if_aligned(id, frame_count)?;
            }
        }
        let metadata = serde_json::to_vec(&doc.view(false)).map_err(|error| error.to_string())?;
        if metadata.len() + doc.assets.field_bytes() + doc.audio_assets.field_bytes() + 256
            > MAX_FILE_BYTES as usize
        {
            return Err("normalized MOV exceeds the native project size limit".into());
        }
        doc.validate()?;
        Ok(doc)
    }
}

#[derive(Clone, Copy)]
struct TrackHeader {
    id: u32,
    ticks: u32,
    width: u32,
    height: u32,
    volume: u16,
}

fn movie_header(bytes: &[u8]) -> Result<(u32, u32), String> {
    if bytes.len() != 100
        || u32_at(bytes, 0)? != 0
        || u32_at(bytes, 20)? != 1 << 16
        || u16_at(bytes, 24)? != 1 << 8
    {
        return Err("unsupported MOV movie header or playback settings".into());
    }
    identity_matrix(&bytes[36..72])?;
    Ok((positive(u32_at(bytes, 12)?)?, positive(u32_at(bytes, 16)?)?))
}

fn track_header(bytes: &[u8]) -> Result<TrackHeader, String> {
    if bytes.len() != 84 || !matches!(u32_at(bytes, 0)?, 3 | 7) || bytes[32..36] != [0; 4] {
        return Err("unsupported MOV track header, layer or alternate group".into());
    }
    identity_matrix(&bytes[40..76])?;
    Ok(TrackHeader {
        id: positive(u32_at(bytes, 12)?)?,
        ticks: positive(u32_at(bytes, 20)?)?,
        width: u32_at(bytes, 76)?,
        height: u32_at(bytes, 80)?,
        volume: u16_at(bytes, 36)?,
    })
}

fn read_track(
    atom: Atom<'_>,
    known_media: &[Range<usize>],
    movie_scale: u32,
) -> Result<Track, String> {
    let track = atoms(atom.bytes, atom.payload_at)?;
    only(&track, &[*b"tkhd", *b"mdia", *b"udta", *b"free", *b"skip"])?;
    let header = track_header(one(&track, b"tkhd")?.bytes)?;
    let mdia = one(&track, b"mdia")?;
    let mdia = atoms(mdia.bytes, mdia.payload_at)?;
    only(&mdia, &[*b"mdhd", *b"hdlr", *b"minf", *b"free", *b"skip"])?;
    let mdhd = one(&mdia, b"mdhd")?.bytes;
    if mdhd.len() != 24 || u32_at(mdhd, 0)? != 0 {
        return Err("unsupported MOV media header".into());
    }
    let scale = positive(u32_at(mdhd, 12)?)?;
    let media_ticks = positive(u32_at(mdhd, 16)?)?;
    // Legacy MOV writers round or floor tkhd durations to movie ticks.
    let target = u64::from(media_ticks) * u64::from(movie_scale);
    let actual = u64::from(header.ticks) * u64::from(scale);
    if target.abs_diff(actual) > u64::from(scale) {
        return Err("MOV track duration does not match its media duration".into());
    }

    let handler = one(&mdia, b"hdlr")?.bytes;
    if handler.len() < 24
        || u32_at(handler, 0)? != 0
        || !matches!(&handler[4..8], b"mhlr" | b"\0\0\0\0")
    {
        return Err("unsupported MOV media handler".into());
    }
    let minf = one(&mdia, b"minf")?;
    let minf = atoms(minf.bytes, minf.payload_at)?;
    only(
        &minf,
        &[
            *b"vmhd", *b"smhd", *b"hdlr", *b"dinf", *b"stbl", *b"free", *b"skip",
        ],
    )?;
    let dinf = one(&minf, b"dinf")?;
    check_data_reference(dinf)?;
    let stbl = one(&minf, b"stbl")?;
    let tables = atoms(stbl.bytes, stbl.payload_at)?;
    only(
        &tables,
        &[
            *b"stsd", *b"stts", *b"stsz", *b"stsc", *b"stco", *b"co64", *b"stss", *b"free",
            *b"skip",
        ],
    )?;
    let codec = sample_description(one(&tables, b"stsd")?.bytes, &handler[8..12], header)?;
    let limits = match codec {
        Codec::Jpeg(..) => {
            if one(&minf, b"vmhd")?.bytes != [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]
                || optional(&minf, b"smhd")?.is_some()
            {
                return Err("unsupported MOV video graphics mode".into());
            }
            SEQUENCE_MAX_FRAMES
        }
        Codec::Pcm16(rate) => {
            if one(&minf, b"smhd")?.bytes != [0; 8]
                || optional(&minf, b"vmhd")?.is_some()
                || rate != scale
            {
                return Err("unsupported MOV sound balance or sample rate".into());
            }
            (WAV_IMPORT_MAX_BYTES - 44) / 4
        }
    };
    let (samples, ticks_per_sample) = sample_ranges(&tables, codec, known_media, limits)?;
    if u64::from(samples.count) * u64::from(ticks_per_sample) != u64::from(media_ticks) {
        return Err("MOV sample timing does not match media duration".into());
    }
    Ok(Track {
        id: header.id,
        movie_ticks: header.ticks,
        scale,
        ticks_per_sample,
        samples,
        codec,
    })
}

fn check_data_reference(atom: Atom<'_>) -> Result<(), String> {
    let children = atoms(atom.bytes, atom.payload_at)?;
    only(&children, &[*b"dref"])?;
    let dref = one(&children, b"dref")?.bytes;
    if u32_at(dref, 0)? != 0 || u32_at(dref, 4)? != 1 {
        return Err("MOV requires one self-contained data reference".into());
    }
    let references = atoms(&dref[8..], 0)?;
    if references.len() != 1
        || !matches!(&references[0].kind, b"url " | b"alis")
        || references[0].bytes != [0, 0, 0, 1]
    {
        return Err("MOV external or nonstandard data reference is unsupported".into());
    }
    Ok(())
}

fn sample_description(bytes: &[u8], handler: &[u8], header: TrackHeader) -> Result<Codec, String> {
    if u32_at(bytes, 0)? != 0 || u32_at(bytes, 4)? != 1 {
        return Err("MOV requires one fixed sample description per track".into());
    }
    let description = atoms(&bytes[8..], 0)?;
    if description.len() != 1 {
        return Err("invalid MOV track sample description".into());
    }
    let entry = description[0];
    let data = entry.bytes;
    if data.get(..8) != Some(&[0, 0, 0, 0, 0, 0, 0, 1]) || u16_at(data, 8)? != 0 {
        return Err("unsupported MOV sample entry version or data reference".into());
    }
    match (handler, &entry.kind) {
        (b"vide", b"jpeg") => {
            if data.len() != 78
                || u16_at(data, 40)? != 1
                || u16_at(data, 74)? != 24
                || u16_at(data, 76)? != u16::MAX
            {
                return Err("unsupported MOV JPEG sample entry".into());
            }
            let width = positive(u32::from(u16_at(data, 24)?))?;
            let height = positive(u32::from(u16_at(data, 26)?))?;
            if header.width != width << 16 || header.height != height << 16 || header.volume != 0 {
                return Err(
                    "MOV video dimensions or track settings disagree with the sample entry".into(),
                );
            }
            Ok(Codec::Jpeg(width, height))
        }
        (b"soun", b"sowt") => {
            if data.len() != 28
                || u16_at(data, 16)? != 2
                || u16_at(data, 18)? != 16
                || u32_at(data, 20)? != 0
                || header.width != 0
                || header.height != 0
                || header.volume != 256
            {
                return Err("unsupported MOV PCM16 track settings".into());
            }
            match u32_at(data, 24)? {
                value if value == 44_100 << 16 => Ok(Codec::Pcm16(44_100)),
                value if value == 48_000 << 16 => Ok(Codec::Pcm16(48_000)),
                _ => Err("MOV PCM16 must be stereo at 44100 or 48000 Hz".into()),
            }
        }
        _ => Err("unsupported MOV track codec; expected JPEG video or sowt PCM16 audio".into()),
    }
}

fn identity_matrix(bytes: &[u8]) -> Result<(), String> {
    for (index, value) in [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30]
        .into_iter()
        .enumerate()
    {
        if u32_at(bytes, 4 * index)? != value {
            return Err("unsupported MOV display transform".into());
        }
    }
    Ok(())
}

fn positive(count: u32) -> Result<u32, String> {
    if count == 0 {
        Err("MOV timescale, duration or dimensions cannot be zero".into())
    } else {
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{AnimationOptions, audio::WavPlacement};

    pub(super) fn source(frames: u32, audio: bool) -> Document {
        let mut doc = Document::new(16, 12).unwrap();
        let mut changes = vec![
            json!({"op":"create","id":"tile","kind":"rectangle","x":1,"y":1,"width":6,"height":6,"fill":"#df2814"}),
            json!({"op":"set_timeline","fps":30000.0/1001.0,"frames":frames}),
            json!({"op":"set_key","id":"tile","frame":0,"x":1}),
        ];
        if frames > 1 {
            changes.push(json!({"op":"set_key","id":"tile","frame":frames-1,"x":7}));
        }
        doc.edit(&changes).unwrap();
        if audio {
            let frames = 5000_u32;
            let mut wav = Vec::new();
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            for number in [16_u32, 0x20001, 44_100, 176_400, 0x100004] {
                wav.extend_from_slice(&number.to_le_bytes());
            }
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&(frames * 4).to_le_bytes());
            for frame in 0..frames {
                let volume = (frame % 256) as i16 * 100;
                wav.extend_from_slice(&volume.to_le_bytes());
                wav.extend_from_slice(&(-volume).to_le_bytes());
            }
            doc.apply_wav(WavPlacement::new(&wav, "tone", 0).unwrap())
                .unwrap();
        }
        doc
    }

    #[test]
    fn opens_native_mov_as_embedded_frames_and_exact_pcm_soundtrack() {
        let doc = source(3, true);
        let bytes = doc
            .render_mov(AnimationOptions::default(), 91, true)
            .unwrap();
        let reopened = Document::from_mov(&bytes, "footage").unwrap();
        let state = reopened.inspect();
        assert_eq!(state["timeline"], json!({"fps":30000.0/1001.0,"frames":3}));
        assert_eq!(state["selection"], "footage");
        assert_eq!(state["layers"][0]["span"], json!({"start":0,"end":3}));
        assert_eq!(
            state["layers"][0]["raster"]["sequence"]["frames"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(state["audio"]["clips"][0]["id"], "soundtrack");
        assert_eq!(state["audio"]["clips"][0]["linked_layer"], "footage");
        assert_eq!(state["audio"]["clips"][0]["start"], 0);
        let range = doc.video_audio_range(None, None).unwrap();
        assert_eq!(
            reopened.bounce_wav(None, None).unwrap(),
            doc.bounce_wav(Some(range.start), Some(range.end)).unwrap()
        );
        let mut results = Vec::new();
        for frame in 0..3 {
            let active = reopened
                .at_frame(frame)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap();
            let still = doc
                .at_frame(frame)
                .unwrap()
                .render_jpeg(None, 1, Some("#000000"), 91)
                .unwrap();
            let expected = Document::from_jpeg(&still, "expected")
                .unwrap()
                .render_png(None, 1, None)
                .unwrap();
            assert_eq!(active, expected);
            results.push(active);
        }
        assert_ne!(results[0], results[2]);
        let data = serde_json::to_vec(&reopened).unwrap();
        drop(bytes);
        let persisted: Document = serde_json::from_slice(&data).unwrap();
        assert_eq!(persisted.inspect(), state);
    }

    #[test]
    fn opens_one_still_frame_and_does_not_require_file_type_atom() {
        let mut mov = source(1, false)
            .render_mov(AnimationOptions::default(), 90, false)
            .unwrap();
        mov[4..8].copy_from_slice(b"free");
        let result = Document::from_mov(&mov, "still").unwrap().inspect();
        assert_eq!(result["timeline"]["frames"], 1);
        assert_eq!(result["layers"][0]["span"], json!({"start":0,"end":1}));
        assert!(result["layers"][0]["raster"].get("sequence").is_none());
        assert!(result.get("audio").is_none());
    }

    #[test]
    fn rejects_invalid_atoms_offsets_codecs_and_timing_without_decoding() {
        let bytes = source(3, true)
            .render_mov(AnimationOptions::default(), 90, true)
            .unwrap();
        let index = |name: &[u8; 4]| bytes.windows(4).position(|window| window == name).unwrap();
        let overwrite = |name: &[u8; 4], offset: usize, replacement: &[u8]| {
            let mut corrupt = bytes.clone();
            let start = index(name) + offset;
            corrupt[start..start + replacement.len()].copy_from_slice(replacement);
            corrupt
        };
        let mut external_reference = bytes.clone();
        let alis = bytes
            .windows(8)
            .position(|window| window == b"\0\0\0\x0calis")
            .unwrap();
        external_reference[alis + 8..alis + 12].fill(0);
        for (damaged, message) in [
            (bytes[..bytes.len() - 1].to_vec(), "outside"),
            (overwrite(b"jpeg", 0, b"avc1"), "codec"),
            (overwrite(b"stco", 12, &0_u32.to_be_bytes()), "outside"),
            (overwrite(b"stco", 16, &28_u32.to_be_bytes()), "overlapping"),
            (overwrite(b"stsz", 12, &129_u32.to_be_bytes()), "sample"),
            (overwrite(b"stts", 16, &0_u32.to_be_bytes()), "duration"),
            (overwrite(b"tkhd", 44, &0_u32.to_be_bytes()), "transform"),
            (external_reference, "reference"),
            (overwrite(b"mdia", 0, b"edts"), "edts"),
        ] {
            let Err(error) = Document::from_mov(&damaged, "valid") else {
                panic!("unexpected success for malformed MOV case {message}");
            };
            assert!(error.contains(message), "{error}");
        }
    }
}
