//! Stereo WAV stems with a common sample-frame origin.

use std::io::Write;

use serde::Serialize;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    BounceContainer, Document, WavDepth,
    mastering::{LoudnessTarget, Master},
    sequence::Voice,
};
use crate::bounded_output::LimitedOutput;

/// Maximum encoded size of a stems ZIP.
pub const STEMS_MAX_BYTES: usize = 2 * 1024 * 1024 * 1024;
/// Maximum combined byte size of WAV stems before ZIP compression.
pub const STEMS_MAX_WAV_BYTES: usize = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StemsGroup {
    #[default]
    Voice,
    Track,
}

#[derive(Clone, Copy, Debug)]
pub struct StemsOptions {
    pub group: StemsGroup,
    pub depth: WavDepth,
    pub start: Option<u32>,
    pub end: Option<u32>,
    /// Gives each stem the gain that brings the complete mix to this loudness.
    pub target: LoudnessTarget,
}

impl Default for StemsOptions {
    fn default() -> Self {
        Self {
            group: StemsGroup::Voice,
            depth: WavDepth::Float32,
            start: None,
            end: None,
            target: LoudnessTarget::default(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum StemSource<'a> {
    Voice(Voice),
    Track(u32),
    Clip(&'a str),
    AudioTrack(&'a str),
}

#[derive(Serialize)]
struct Manifest<'a> {
    sample_rate: u32,
    channels: u8,
    bit_depth: WavDepth,
    start: u32,
    end: u32,
    frames: u32,
    group: StemsGroup,
    #[serde(skip_serializing_if = "Option::is_none")]
    mastering: Option<&'a serde_json::Value>,
    stems: Vec<Stem<'a>>,
}

#[derive(Serialize)]
struct Stem<'a> {
    file: String,
    #[serde(flatten)]
    kind: StemKind<'a>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum StemKind<'a> {
    Voice {
        voice: Voice,
    },
    Track {
        track: u32,
    },
    Clip {
        id: &'a str,
        muted: bool,
    },
    #[serde(rename = "audio_track")]
    AudioTrack {
        id: String,
        name: String,
    },
}

impl StemKind<'_> {
    fn source(&self) -> StemSource<'_> {
        match self {
            Self::Voice { voice } => StemSource::Voice(*voice),
            Self::Track { track } => StemSource::Track(*track),
            Self::Clip { id, .. } => StemSource::Clip(id),
            Self::AudioTrack { id, .. } => StemSource::AudioTrack(id),
        }
    }
}

impl Document {
    /// Exports stereo WAV stems and their common sample range in a ZIP.
    pub fn export_stems(&self, options: StemsOptions) -> Result<Vec<u8>, String> {
        self.export_stems_cancellable(options, || false)
    }

    /// Exports stems while checking cancellation during mixing and packaging.
    pub fn export_stems_cancellable(
        &self,
        options: StemsOptions,
        mut is_cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        check(&mut is_cancelled)?;
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let (start, end) = audio.bounce_range(options.start, options.end)?;
        let frames = end - start;
        let maximum = options.depth.max_frames();
        if frames > maximum {
            return Err(format!(
                "{}-bit WAV stem exceeds the {maximum} frame output limit",
                options.depth.as_str()
            ));
        }
        let mut stems = Vec::new();
        if let Some(sequence) = audio.sequence.as_ref() {
            let (voices, tracks) = sequence.stem_groups()?;
            match options.group {
                StemsGroup::Voice => stems.extend(voices.into_iter().map(|voice| Stem {
                    file: format!("voice-{}.wav", voice.name()),
                    kind: StemKind::Voice { voice },
                })),
                StemsGroup::Track => stems.extend(tracks.into_iter().map(|track| Stem {
                    file: format!("track-{:02}.wav", track + 1),
                    kind: StemKind::Track { track },
                })),
            }
        }
        if options.group == StemsGroup::Track && self.tracks.is_some() && !audio.mixer.is_default()
        {
            stems.extend(
                self.audio_mix_routes()?
                    .into_iter()
                    .enumerate()
                    .map(|(index, track)| Stem {
                        file: format!("audio-track-{:02}.wav", index + 1),
                        kind: StemKind::AudioTrack {
                            id: track.id,
                            name: track.name,
                        },
                    }),
            );
        } else {
            stems.extend(audio.clips.iter().enumerate().map(|(index, clip)| Stem {
                file: format!("clip-{:02}.wav", index + 1),
                kind: StemKind::Clip {
                    id: &clip.id,
                    muted: clip.muted,
                },
            }));
        }
        if stems.is_empty() {
            return Err("stems export has no pattern voices, tracks or audio clips".into());
        }
        let one_wav = options.depth.header_bytes() as u64
            + u64::from(frames) * 2 * options.depth.sample_bytes() as u64;
        if one_wav * stems.len() as u64 > STEMS_MAX_WAV_BYTES as u64 {
            return Err("stems export exceeds the 2 GiB aggregate WAV limit. Export fewer seconds with --start and --end".into());
        }
        let master = (!options.target.is_none())
            .then(|| self.master_audio(Some(start), Some(end), options.target))
            .transpose()?;
        check(&mut is_cancelled)?;
        let manifest = Manifest {
            sample_rate: audio.sample_rate,
            channels: 2,
            bit_depth: options.depth,
            start,
            end,
            frames,
            group: options.group,
            mastering: master.as_ref().map(Master::report),
            stems,
        };
        let buffer = LimitedOutput::new(STEMS_MAX_BYTES as u64, "stems ZIP");
        let mut zip = ZipWriter::new_stream(buffer);
        let config = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        zip.start_file("manifest.json", config).map_err(zip_error)?;
        let metadata = serde_json::to_vec(&manifest).map_err(|error| error.to_string())?;
        zip.write_all(&metadata).map_err(zip_error)?;
        for stem in &manifest.stems {
            check(&mut is_cancelled)?;
            let wav = self.bounce_audio_checked(
                Some(start),
                Some(end),
                options.depth,
                BounceContainer::Wav,
                Some(stem.kind.source()),
                master.as_ref(),
                || check(&mut is_cancelled),
            )?;
            zip.start_file(&stem.file, config).map_err(zip_error)?;
            for chunk in wav.chunks(65_536) {
                check(&mut is_cancelled)?;
                zip.write_all(chunk).map_err(zip_error)?;
            }
        }
        let bytes = zip.finish().map_err(zip_error)?.into_inner().bytes;
        check(&mut is_cancelled)?;
        Ok(bytes)
    }
}

fn check(cancelled: &mut impl FnMut() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("stems export cancelled".into())
    } else {
        Ok(())
    }
}

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("cannot write stems ZIP: {error}")
}

#[cfg(test)]
mod tests {
    use crate::audio::{WavPlacement, tests::tone};
    use serde_json::{Value, json};
    use std::io::{Cursor, Read};
    use zip::ZipArchive;

    use super::*;

    fn project() -> Document {
        let wav = tone(2, 48000, 96);
        let mut doc = Document::from_wav(&wav, "lead").unwrap();
        doc.apply_wav(WavPlacement::new(&wav, "quiet", 6000).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"set_clip","id":"lead","gain_db":-6}),
            json!({"op":"set_clip","id":"quiet","muted":true}),
            json!({"op":"add_pattern","id":"beat"}),
            json!({"op":"add_pattern","id":"extra"}),
            json!({"op":"add_note","pattern":"beat","id":"kick","voice":"kick","start":0}),
            json!({"op":"add_note","pattern":"beat","id":"keys","voice":"keys","start":0,"key":80}),
            json!({"op":"add_note","pattern":"extra","id":"hat","voice":"hat","start":0}),
            json!({"op":"place_pattern","id":"first","pattern":"beat","track":3,"start":0}),
            json!({"op":"place_pattern","id":"muted","pattern":"extra","track":6,"start":0,"muted":true}),
        ]).unwrap();
        doc
    }

    fn member(zip: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn float_stems_zip_recombines_bounce_for_both_groups_and_keeps_muted_sources() {
        let doc = project();
        let before = serde_json::to_value(&doc).unwrap();
        for (group, first, muted) in [
            (StemsGroup::Voice, "voice-kick.wav", "voice-hat.wav"),
            (StemsGroup::Track, "track-04.wav", "track-07.wav"),
        ] {
            let options = StemsOptions {
                group,
                start: Some(7),
                end: Some(9001),
                ..StemsOptions::default()
            };
            let encoded = doc.export_stems(options).unwrap();
            assert_eq!(doc.export_stems(options).unwrap(), encoded);
            let mut zip = ZipArchive::new(Cursor::new(encoded)).unwrap();
            let manifest: Value =
                serde_json::from_slice(&member(&mut zip, "manifest.json")).unwrap();
            assert_eq!(manifest["sample_rate"], 48000);
            assert_eq!(manifest["channels"], 2);
            assert_eq!(manifest["bit_depth"], "32f");
            assert_eq!(
                (
                    manifest["start"].as_u64(),
                    manifest["end"].as_u64(),
                    manifest["frames"].as_u64()
                ),
                (Some(7), Some(9001), Some(8994))
            );
            assert_eq!(manifest["stems"][0]["file"], first);
            let mut mix = vec![0.0; 8994 * 2];
            for stem in manifest["stems"].as_array().unwrap() {
                let file = stem["file"].as_str().unwrap();
                let wav = member(&mut zip, file);
                assert_eq!(wav.len(), 56 + 8994 * 8);
                for (target, sample) in mix.iter_mut().zip(wav[56..].chunks_exact(4)) {
                    let sample = f32::from_le_bytes(sample.try_into().unwrap());
                    if file == muted || file == "clip-02.wav" {
                        assert_eq!(sample, 0.0);
                    }
                    *target += f64::from(sample);
                }
            }
            let wav = doc
                .bounce_wav_with_depth(options.start, options.end, options.depth)
                .unwrap();
            for (sum, sample) in mix.into_iter().zip(wav[56..].chunks_exact(4)) {
                assert!(
                    (sum - f64::from(f32::from_le_bytes(sample.try_into().unwrap()))).abs() < 1e-7
                );
            }
            assert_eq!(zip.len(), if group == StemsGroup::Voice { 6 } else { 5 });
        }
        assert_eq!(serde_json::to_value(&doc).unwrap(), before);
    }

    #[test]
    fn mastered_stems_add_up_to_the_mastered_mix() {
        let doc = project();
        let target = LoudnessTarget {
            lufs: None,
            true_peak_db: Some(-12.0),
        };
        let encoded = doc
            .export_stems(StemsOptions {
                target,
                ..Default::default()
            })
            .unwrap();
        let mut zip = ZipArchive::new(Cursor::new(encoded)).unwrap();
        let manifest: Value = serde_json::from_slice(&member(&mut zip, "manifest.json")).unwrap();
        assert!(
            manifest["mastering"]["largest_reduction_db"]
                .as_f64()
                .unwrap()
                > 1.0
        );
        let master = doc.master_audio(None, None, target).unwrap();
        let mix = doc
            .bounce_mastered(
                None,
                None,
                WavDepth::Float32,
                crate::MasteredFile::Wav,
                &master,
            )
            .unwrap();
        let samples = |wav: &[u8]| -> Vec<f64> {
            wav[56..]
                .chunks_exact(4)
                .map(|sample| f64::from(f32::from_le_bytes(sample.try_into().unwrap())))
                .collect()
        };
        let mix = samples(&mix);
        let mut sum = vec![0.0; mix.len()];
        for stem in manifest["stems"].as_array().unwrap() {
            let wav = member(&mut zip, stem["file"].as_str().unwrap());
            for (total, sample) in sum.iter_mut().zip(samples(&wav)) {
                *total += sample;
            }
        }
        assert!(mix.iter().fold(0.0_f64, |peak, x| peak.max(x.abs())) < 0.2512);
        for (sum, sample) in sum.iter().zip(&mix) {
            assert!((sum - sample).abs() < 1e-6);
        }
    }

    #[test]
    fn stems_honor_explicit_depth_bounds_cancellation_and_audition_track() {
        let mut doc = project();
        let expanded = StemsOptions {
            end: Some(super::super::AUDIO_MAX_END),
            ..Default::default()
        };
        assert!(
            doc.export_stems(expanded)
                .unwrap_err()
                .contains("2 GiB aggregate")
        );
        let invalid = StemsOptions {
            end: Some(super::super::AUDIO_MAX_END + 1),
            ..Default::default()
        };
        assert!(
            doc.export_stems(invalid)
                .unwrap_err()
                .contains("sample frames")
        );
        let mut count = 0;
        let options = StemsOptions {
            group: StemsGroup::Track,
            depth: WavDepth::Pcm24,
            end: Some(5000),
            ..Default::default()
        };
        assert!(
            doc.export_stems_cancellable(options, || {
                count += 1;
                count == 3
            })
            .unwrap_err()
            .contains("cancelled")
        );
        doc.edit(&[
            json!({"op":"remove_placement","id":"first"}),
            json!({"op":"remove_placement","id":"muted"}),
        ])
        .unwrap();
        let mut zip = ZipArchive::new(Cursor::new(doc.export_stems(options).unwrap())).unwrap();
        let manifest: Value = serde_json::from_slice(&member(&mut zip, "manifest.json")).unwrap();
        assert_eq!(
            manifest["stems"][0],
            json!({"file":"track-01.wav","kind":"track","track":0})
        );
        assert_eq!(manifest["bit_depth"], "24");
        assert_eq!(member(&mut zip, "track-01.wav").len(), 44 + 5000 * 6);
    }
}
