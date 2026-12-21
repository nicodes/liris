use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    AnimationOptions, Document, Layer, MOV_IMPORT_MAX_BYTES,
    animation_export::frame_rate,
    interchange::{
        INTERCHANGE_JPEG_QUALITY, PackageWriter, audio_path, check_cancelled, video_path,
    },
    timeline::{Timeline, saved_tracks::TrackKind},
};

use super::{
    AAF_MAX_MEDIA_BYTES, AafDestination, AafTrackKind, MAX_COMPONENTS, MAX_MOBS, MAX_TRACKS, Rate,
    Time,
    author::{self, Edit, Lane, Media, MediaType},
};

struct Layout<'a> {
    name: &'static str,
    timeline: Timeline,
    rate: Rate,
    lanes: Vec<Lane>,
    media: Vec<Media<'a>>,
    picture: Vec<&'a Layer>,
    wavs: Vec<&'a [u8]>,
    losses: BTreeSet<String>,
}

impl Document {
    /// Inspects the bounded outgoing AAF layout without modifying the project.
    pub fn read_aaf_export(
        &self,
        destination: AafDestination,
        linked_audio: bool,
    ) -> Result<Value, String> {
        let layout = Layout::new(self, destination, linked_audio)?;
        layout.validate_media(self, &mut || false)?;
        Ok(layout.report(destination))
    }

    /// Exports an audio-only AAF or a Video ZIP with AAF and local picture files.
    pub fn export_aaf(
        &self,
        destination: AafDestination,
        allow_loss: bool,
        linked_audio: bool,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<(Vec<u8>, Value), String> {
        check_cancelled("AAF", &mut cancelled)?;
        let layout = Layout::new(self, destination, linked_audio)?;
        if !layout.losses.is_empty() && !allow_loss {
            return Err(format!(
                "AAF would omit {}. Inspect read-aaf-export and approve supported omissions.",
                layout.losses.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        layout.validate_media(self, &mut cancelled)?;
        let mut media_size = layout.audio_size();
        let aaf = author::file(
            layout.name,
            layout.rate,
            layout.timeline.frames,
            &layout.lanes,
            &layout.media,
        )?;
        let report = layout.report(destination);
        if destination == AafDestination::Audio && !linked_audio {
            return Ok((aaf, report));
        }
        let mut zip = PackageWriter::new("AAF");
        zip.file("timeline.aaf", &aaf)?;
        for (index, source) in layout.picture.iter().enumerate() {
            check_cancelled("AAF", &mut cancelled)?;
            let full = self.interchange_full_sequence(source, layout.timeline)?;
            let movie = full.render_mov_cancellable(
                AnimationOptions::default(),
                INTERCHANGE_JPEG_QUALITY,
                false,
                &mut cancelled,
            )?;
            media_size += movie.len();
            if movie.len() > MOV_IMPORT_MAX_BYTES || media_size > AAF_MAX_MEDIA_BYTES {
                return Err("AAF picture and sound exceed the portable media budget".into());
            }
            zip.file(&video_path(index), &movie)?;
        }
        for (index, wav) in layout.wavs.iter().enumerate() {
            check_cancelled("AAF", &mut cancelled)?;
            zip.file(&audio_path(index), wav)?;
        }
        check_cancelled("AAF", &mut cancelled)?;
        Ok((zip.finish()?, report))
    }
}

impl<'a> Layout<'a> {
    fn new(
        doc: &'a Document,
        destination: AafDestination,
        linked_audio: bool,
    ) -> Result<Self, String> {
        doc.validate()?;
        if doc.has_sequence_patterns() {
            return Err("AAF cannot preserve editable audio patterns".into());
        }
        let audio_rate = doc.audio.as_ref().map_or(48_000, |audio| audio.sample_rate);
        let samples = Rate::integer(audio_rate);
        let (timeline, picture_size, video, mut audio) = match destination {
            AafDestination::Video => {
                doc.require_no_multicam_exchange()?;
                doc.require_no_motion_exchange()?;
                doc.require_no_expression_exchange()?;
                let timeline = doc.require_timeline()?;
                let (size, video, audio) = doc.interchange_layers(timeline, "AAF")?;
                (timeline, size, video, audio)
            }
            AafDestination::Audio => {
                // Linked clips still need their picture spans to resolve edit timing.
                // The audio-only package keeps the sample cuts and reports the lost links.
                let audio = if doc.has_audio_links() {
                    let picture = doc.video_lane_items()?;
                    doc.audio_lane_items(&picture, doc.require_timeline()?.fps)?
                } else {
                    doc.audio_lane_items(&[], 24.0)?
                };
                let last = audio
                    .iter()
                    .map(|item| item.sample_end)
                    .max()
                    .ok_or("AAF requires at least one audio cut")?;
                let frames = Time::units(i64::from(last), samples)?.ceil(Rate::integer(24))?;
                (Timeline { fps: 24.0, frames }, (0, 0), Vec::new(), audio)
            }
        };
        let (numerator, denominator) = frame_rate(timeline.fps);
        let rate = Rate {
            numerator,
            denominator,
        };
        Time::units(i64::from(timeline.frames), rate)?;
        let sample_length = Time::units(i64::from(timeline.frames), rate)?.ceil(samples)?;
        if video.len() + audio.len() > MAX_COMPONENTS {
            return Err(format!("AAF exceeds {MAX_COMPONENTS} editable cuts"));
        }
        let mut layout = Self {
            name: "Liris sequence",
            timeline,
            rate,
            lanes: Vec::new(),
            media: Vec::new(),
            picture: Vec::new(),
            wavs: Vec::new(),
            losses: BTreeSet::new(),
        };
        let saved = doc
            .tracks
            .as_ref()
            .map(|tracks| tracks.view(doc))
            .unwrap_or_default();
        let video_track_names = track_names(&saved, "video");
        let audio_track_names = track_names(&saved, "audio");
        let layers = doc
            .layers
            .iter()
            .map(|layer| (layer.id.as_str(), layer))
            .collect::<BTreeMap<_, _>>();
        let mut picture_ids = BTreeMap::new();
        let mut picture_lanes = BTreeMap::<usize, Lane>::new();
        let mut sound_lanes = BTreeMap::<usize, Lane>::new();
        let mut sound_ids = BTreeMap::new();
        let picture_membership = doc
            .tracks
            .as_ref()
            .map(|tracks| tracks.membership(TrackKind::Video))
            .transpose()?;
        let sound_membership = doc
            .tracks
            .as_ref()
            .map(|tracks| tracks.membership(TrackKind::Audio))
            .transpose()?;
        if doc.captions.is_some() && destination == AafDestination::Video {
            layout.losses.insert("caption tracks".into());
        }
        for item in video {
            let layer = layers[item.id];
            let raster = layer
                .raster
                .as_ref()
                .ok_or("AAF picture needs raster source")?;
            let source = raster
                .sequence
                .as_ref()
                .ok_or("AAF picture needs timed sequence source")?;
            let source_id = *picture_ids
                .entry(source.frames.as_slice())
                .or_insert_with(|| {
                    let index = layout.picture.len();
                    layout.picture.push(layer);
                    let media = layout.media.len();
                    layout.media.push(Media {
                        name: format!("clip-{}.mov", index + 1),
                        rate,
                        length: source.frames.len() as u32,
                        kind: MediaType::Picture {
                            width: picture_size.0,
                            height: picture_size.1,
                            locator: video_path(index),
                        },
                        identity: source.frames.concat(),
                    });
                    media
                });
            if item.locked || item.track_locked {
                layout.losses.insert("picture lock settings".into());
            }
            let number = lane_number(&picture_membership, item.id, item.lane)?;
            let lane = picture_lanes.entry(number).or_insert_with(|| Lane {
                name: lane_name(&video_track_names, number, 'V'),
                length: timeline.frames,
                rate,
                kind: AafTrackKind::Picture,
                cuts: Vec::new(),
            });
            lane.cuts.push(Edit {
                source: source_id,
                start: item.start,
                duration: item.end - item.start,
                source_start: item.source_in.ok_or("AAF picture needs source trim")?,
            });
        }
        audio.sort_by_key(|item| item.sample_start);
        for item in audio {
            if item.has_fade_fragments {
                return Err(format!(
                    "AAF cannot preserve retained fade phase on {:?}. Export mixed WAV audio for the rendered sound.",
                    item.id
                ));
            }
            if item.muted || item.has_mix_effects || doc.has_aaf_mixer_edits() {
                return Err(format!(
                    "AAF cannot preserve audio mixer routing, gain, mute or fades on {:?}",
                    item.id
                ));
            }
            if item.locked || item.track_locked {
                layout.losses.insert("sound lock settings".into());
            }
            if item.linked_layer.is_some() {
                layout.losses.insert("picture and sound edit links".into());
            }
            if item.sample_end > sample_length {
                return Err("AAF sound cut exceeds the timeline".into());
            }
            let source = if let Some(&index) = sound_ids.get(item.asset) {
                index
            } else {
                let (source_audio_rate, channels, bits, length, pcm) =
                    doc.aaf_pcm_asset(item.asset)?;
                if source_audio_rate != audio_rate {
                    return Err("AAF sound asset does not match the project sample rate".into());
                }
                let name = item
                    .name
                    .filter(|name| name.len() <= 250)
                    .unwrap_or(item.id)
                    .trim();
                let index = layout.media.len();
                let locator = if linked_audio {
                    let path = audio_path(layout.wavs.len());
                    layout
                        .wavs
                        .push(doc.asset_wav(item.asset).ok_or("missing AAF WAV source")?);
                    Some(path)
                } else {
                    None
                };
                layout.media.push(Media {
                    name: if let Some(path) = &locator {
                        path.rsplit('/')
                            .next()
                            .expect("generated AAF media path")
                            .into()
                    } else if name.ends_with(".wav") {
                        name.into()
                    } else {
                        format!("{name}.wav")
                    },
                    rate: samples,
                    length,
                    identity: item.asset.into(),
                    kind: MediaType::Sound {
                        channels,
                        bits,
                        pcm,
                        locator,
                    },
                });
                sound_ids.insert(item.asset, index);
                index
            };
            let number = lane_number(&sound_membership, item.id, item.lane)?;
            let lane = sound_lanes.entry(number).or_insert_with(|| Lane {
                name: lane_name(&audio_track_names, number, 'A'),
                length: sample_length,
                rate: samples,
                kind: AafTrackKind::Audio,
                cuts: Vec::new(),
            });
            lane.cuts.push(Edit {
                source,
                start: item.sample_start,
                duration: item.sample_end - item.sample_start,
                source_start: item.offset,
            });
        }
        if layout.media.len() * 2 + 1 > MAX_MOBS
            || picture_lanes.len() + sound_lanes.len() + 1 > MAX_TRACKS
        {
            return Err("AAF exceeds source or track limits".into());
        }
        if picture_lanes.len() < video_track_names.len() && destination == AafDestination::Video
            || sound_lanes.len() < audio_track_names.len()
        {
            layout.losses.insert("empty saved tracks".into());
        }
        layout
            .lanes
            .extend(picture_lanes.into_values().chain(sound_lanes.into_values()));
        for lane in &mut layout.lanes {
            lane.cuts.sort_by_key(|item| item.start);
            let mut end = 0;
            let mut components = 0;
            for cut in &lane.cuts {
                if cut.start < end {
                    return Err(format!("AAF track {:?} has overlapping cuts", lane.name));
                }
                components += 1 + usize::from(cut.start > end);
                end = cut.start + cut.duration;
            }
            if components + usize::from(end < lane.length) > MAX_COMPONENTS {
                return Err(format!(
                    "AAF track {:?} exceeds the segment limit including gaps",
                    lane.name
                ));
            }
        }
        Ok(layout)
    }

    fn audio_size(&self) -> usize {
        self.wavs.iter().map(|wav| wav.len()).sum::<usize>()
            + self
                .media
                .iter()
                .filter_map(|media| match &media.kind {
                    MediaType::Sound {
                        pcm, locator: None, ..
                    } => Some(pcm.len()),
                    _ => None,
                })
                .sum::<usize>()
    }

    fn validate_media(
        &self,
        document: &Document,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), String> {
        let bytes = self.audio_size();
        if bytes > AAF_MAX_MEDIA_BYTES {
            return Err("AAF sound exceeds the portable media byte budget".into());
        }
        document.check_interchange_media(
            self.picture.iter().copied(),
            [bytes].into_iter(),
            "AAF",
            cancelled,
        )
    }

    fn report(&self, destination: AafDestination) -> Value {
        json!({
            "destination":destination,"frames":self.timeline.frames,"frame_rate":self.rate,"losses":self.losses,
            "tracks":self.lanes.iter().map(|lane|json!({"name":lane.name,"kind":lane.kind,"edits":lane.cuts.len(),"rate":lane.rate})).collect::<Vec<_>>(),
            "picture_sources":self.picture.len(),"embedded_pcm_sources":self.media.len()-self.picture.len()-self.wavs.len(),
            "linked_wav_sources":self.wavs.len(),
            "picture_encoding":if self.picture.is_empty() {None} else {Some("opaque Motion JPEG MOV files, re-encoded at quality 95")},
        })
    }
}

fn track_names<'a>(tracks: &'a Value, kind: &str) -> Vec<&'a str> {
    tracks[kind]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|track| track["name"].as_str())
        .collect()
}
fn lane_number(
    membership: &Option<std::collections::HashMap<&str, usize>>,
    id: &str,
    fallback: usize,
) -> Result<usize, String> {
    match membership {
        Some(membership) => membership
            .get(id)
            .map(|index| index + 1)
            .ok_or_else(|| format!("AAF clip {id:?} is missing a track")),
        None => Ok(fallback),
    }
}
fn lane_name(names: &[&str], number: usize, prefix: char) -> String {
    names
        .get(number - 1)
        .map_or_else(|| format!("{prefix}{number}"), |name| (*name).into())
}
