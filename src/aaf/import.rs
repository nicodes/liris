use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, Document, MAX_FILE_BYTES, MOV_IMPORT_MAX_BYTES,
    WAV_IMPORT_MAX_BYTES, WavDepth,
    audio::ImportedAudio,
    interchange::decode::matching_fps,
    timeline::{LayerSpan, Timeline, saved_tracks::TrackKind},
    valid_layer_id,
};

use super::{Aaf, AafTrackKind, Format, Plan, Rate, Source, Time, Track};

pub const AAF_MAX_MEDIA_BYTES: usize = 24 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AafDestination {
    Audio,
    Video,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AafOptions {
    pub destination: AafDestination,
    pub composition: Option<String>,
    pub tracks: Vec<u32>,
    pub prefix: String,
    #[serde(default)]
    pub offset: i64,
}

#[derive(Clone, Serialize)]
pub struct AafMediaRequirement {
    pub id: String,
    pub name: String,
    pub kind: AafTrackKind,
    pub maximum_bytes: usize,
}

/// A validated selection requiring only its listed explicit media mappings.
pub struct AafSelection<'a> {
    aaf: Aaf<'a>,
    plan: Plan,
    options: AafOptions,
    media: Vec<AafMediaRequirement>,
}

/// Normalized media and selected editorial placements, ready for an atomic project edit.
pub struct AafImport {
    plan: Plan,
    options: AafOptions,
    media: BTreeMap<String, Document>,
    selected_picture_rate: Option<Rate>,
    selected_audio_rate: Option<u32>,
}

impl<'a> AafSelection<'a> {
    pub fn new(bytes: &'a [u8], options: AafOptions) -> Result<Self, String> {
        if options.prefix.len() > 64 || !valid_layer_id(&options.prefix) {
            return Err("AAF import prefix requires a valid project ID up to 64 bytes".into());
        }
        if options.tracks.is_empty() || options.tracks.len() > super::MAX_TRACKS {
            return Err(format!(
                "choose between 1 and {} AAF track IDs",
                super::MAX_TRACKS
            ));
        }
        let aaf = Aaf::read(bytes)?;
        let mut plan = aaf.plan(aaf.composition(options.composition.as_deref())?)?;
        let ids = options.tracks.iter().copied().collect::<BTreeSet<_>>();
        if ids.len() != options.tracks.len()
            || !ids
                .iter()
                .all(|id| plan.tracks.iter().any(|track| track.id == *id))
        {
            return Err(
                "choose a nonempty list of unique AAF track IDs from the selected composition"
                    .into(),
            );
        }
        plan.tracks.retain(|track| ids.contains(&track.id));
        for track in &plan.tracks {
            if let Some(reason) = &track.unsupported {
                return Err(format!(
                    "cannot import AAF track {:?}: {reason}",
                    track.name
                ));
            }
            if track.kind == AafTrackKind::Picture && options.destination == AafDestination::Audio {
                return Err(
                    "Audio AAF import accepts audio tracks; select picture tracks in Video".into(),
                );
            }
            if track.name.chars().count() > crate::VIDEO_TRACK_MAX_NAME_CHARS {
                return Err(format!(
                    "AAF track {:?} exceeds the native track name length limit",
                    track.name
                ));
            }
        }
        let sources = plan
            .tracks
            .iter()
            .flat_map(|track| track.clips.iter().map(|clip| clip.source.as_str()))
            .collect::<BTreeSet<_>>();
        if sources.is_empty() {
            return Err("the selected AAF tracks contain no playable clips".into());
        }
        plan.sources.retain(|id, _| sources.contains(id.as_str()));
        let (_, picture_rate) = selected_rates(&plan)?;
        let offset_rate = match options.destination {
            AafDestination::Audio => Rate::integer(48_000),
            AafDestination::Video => picture_rate
                .or(plan.timecode.map(|clock| clock.edit_rate))
                .unwrap_or(Rate::integer(24)),
        };
        let _ = shift(offset_rate, options.offset)?;
        let media = plan
            .sources
            .values()
            .filter(|source| !source.embedded)
            .map(|source| {
                let (kind, maximum_bytes) = match source.format {
                    Format::Pcm { .. } => (AafTrackKind::Audio, MOV_IMPORT_MAX_BYTES),
                    Format::Picture { .. } => (AafTrackKind::Picture, MOV_IMPORT_MAX_BYTES),
                };
                AafMediaRequirement {
                    id: source.id.clone(),
                    name: source.name.clone(),
                    kind,
                    maximum_bytes,
                }
            })
            .collect();
        Ok(Self {
            aaf,
            plan,
            options,
            media,
        })
    }

    pub(super) fn package_locators(&self) -> Result<BTreeMap<String, String>, String> {
        let mut paths = BTreeSet::new();
        self.media
            .iter()
            .map(|requirement| {
                let path = self.plan.sources[&requirement.id]
                    .local_locator
                    .as_ref()
                    .ok_or_else(|| {
                        format!(
                            "AAF package source {:?} needs a portable local locator",
                            requirement.name
                        )
                    })?;
                if !paths.insert(path) {
                    return Err("AAF package references aliased media entries".into());
                }
                Ok((requirement.id.clone(), path.clone()))
            })
            .collect()
    }

    pub fn media(&self) -> &[AafMediaRequirement] {
        &self.media
    }

    /// Resolves exactly the listed external sources. The callback is never invoked
    /// for embedded essence, unselected sources, or automatically derived paths.
    pub fn resolve(
        self,
        supplied: &[String],
        mut read: impl FnMut(&AafMediaRequirement) -> Result<Vec<u8>, String>,
    ) -> Result<AafImport, String> {
        let by_id = self
            .media
            .iter()
            .map(|source| (source.id.as_str(), source))
            .collect::<BTreeMap<_, _>>();
        let provided = supplied.iter().map(String::as_str).collect::<BTreeSet<_>>();
        if supplied.len() != provided.len() {
            return Err("duplicate explicit AAF media mapping".into());
        }
        if provided.iter().any(|id| !by_id.contains_key(id)) {
            return Err(
                "AAF media mapping names an unselected, embedded, or unknown source ID".into(),
            );
        }
        let missing = self
            .media
            .iter()
            .filter(|item| !provided.contains(item.id.as_str()))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            let required = missing
                .iter()
                .map(|item| format!("{} ({})", item.name, item.id))
                .collect::<Vec<_>>();
            return Err(format!(
                "AAF requires explicit media mappings for {}",
                required.join(", ")
            ));
        }
        let mut media = BTreeMap::new();
        let mut total_bytes = 0_usize;
        let mut pixels = 0_u64;
        let mut frames = 0_u64;
        let mut assets = crate::raster::Assets::default();
        let mut waves = crate::audio::WavePool::default();
        for (id, source) in &self.plan.sources {
            let bytes = if let Some(stream) = source.stream {
                self.aaf.file.stream(stream, WAV_IMPORT_MAX_BYTES)?
            } else {
                let requirement = by_id[id.as_str()];
                let bytes = read(requirement)?;
                if bytes.len() > requirement.maximum_bytes {
                    return Err("AAF mapped media file exceeds its input limit".into());
                }
                bytes
            };
            total_bytes = total_bytes
                .checked_add(bytes.len())
                .filter(|count| *count <= AAF_MAX_MEDIA_BYTES)
                .ok_or("AAF selected media exceeds the aggregate byte limit")?;
            let document = normalize(source, &bytes, &mut frames, &mut pixels)
                .map_err(|error| format!("AAF source {:?}: {error}", source.name))?;
            assets.merge(&document.assets);
            waves.merge(&document.audio_assets);
            if assets.field_bytes() + waves.field_bytes() > MAX_FILE_BYTES as usize {
                return Err("normalized AAF media exceeds the native project byte limit".into());
            }
            media.insert(id.clone(), document);
        }
        let (selected_audio_rate, selected_picture_rate) = selected_rates(&self.plan)?;
        Ok(AafImport {
            plan: self.plan,
            options: self.options,
            media,
            selected_picture_rate,
            selected_audio_rate,
        })
    }
}

impl AafImport {
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "composition": self.plan.composition,
            "tracks": self.plan.tracks.iter().map(|track| serde_json::json!({
                "source_track": track.id,
                "track": format!("{}-track-{}", self.options.prefix, track.id),
                "clips": track.clips.len(),
            })).collect::<Vec<_>>(),
            "warnings": self.plan.warnings,
        })
    }

    pub fn new_document(self) -> Result<(Document, serde_json::Value), String> {
        let dimensions = self
            .plan
            .tracks
            .iter()
            .filter(|track| track.kind == AafTrackKind::Picture)
            .flat_map(|track| track.clips.first())
            .find_map(|clip| match self.plan.sources[&clip.source].format {
                Format::Picture { width, height, .. } => Some((width, height)),
                _ => None,
            })
            .unwrap_or((1920, 1080));
        let mut doc = Document::new(dimensions.0, dimensions.1)?;
        let report = self.attach(&mut doc)?;
        Ok((doc, report))
    }

    pub(crate) fn attach(self, doc: &mut Document) -> Result<serde_json::Value, String> {
        if let (Some(rate), Some(current)) = (self.selected_audio_rate, doc.current_audio_rate())
            && rate != current
        {
            return Err(format!(
                "AAF audio sample rate {rate} does not match project sample rate {current}"
            ));
        }
        if let (Some(rate), Some(timeline)) = (self.selected_picture_rate, doc.timeline)
            && !matching_fps(rate.as_float(), timeline.fps)
        {
            return Err(format!(
                "AAF picture frame rate {} does not match timeline frame rate {}",
                rate.as_float(),
                timeline.fps
            ));
        }
        // Materialize preexisting automatic tracks before adding the AAF clips.
        if doc.tracks.is_none() {
            doc.save_audio_tracks()?;
        }
        let video = self.options.destination == AafDestination::Video;
        let mut timeline_rate = self
            .selected_picture_rate
            .or(self.plan.timecode.map(|clock| clock.edit_rate))
            .unwrap_or(Rate::integer(24));
        if let Some(timeline) = doc.timeline {
            let (numerator, denominator) = crate::animation_export::frame_rate(timeline.fps);
            timeline_rate = Rate {
                numerator,
                denominator,
            };
        }
        let audio_rate = Rate::integer(
            self.selected_audio_rate
                .or_else(|| doc.current_audio_rate())
                .unwrap_or(48_000),
        );
        let shift_rate = if video { timeline_rate } else { audio_rate };
        let (magnitude, negative) = shift(shift_rate, self.options.offset)?;
        let shifted = |time: Time| {
            if negative {
                time.subtract(magnitude)
            } else {
                time.add(magnitude)
            }
        };
        let mut end = doc.timeline.map_or(1, |timeline| timeline.frames);
        if video {
            for track in &self.plan.tracks {
                let tail = if track.duration.compare(magnitude).is_lt() && negative {
                    Time::ZERO
                } else {
                    shifted(track.duration)?
                };
                end = end.max(tail.ceil(timeline_rate)?);
            }
            doc.set_timeline(Timeline {
                fps: doc
                    .timeline
                    .map_or(timeline_rate.as_float(), |timeline| timeline.fps),
                frames: end,
            })?;
        }
        let mut tracks = Vec::new();
        let mut rounded = 0;
        for track in &self.plan.tracks {
            let (track_id, items, count) =
                self.place_track(doc, track, timeline_rate, audio_rate, shifted)?;
            rounded += count;
            tracks
                .push(serde_json::json!({"source_track":track.id,"track":track_id,"clips":items}));
        }
        doc.refresh_track_locks();
        doc.validate()?;
        let mut warnings = self.plan.warnings;
        if rounded != 0 {
            warnings.push("Some audio cut positions were rounded to the nearest sample at the selected PCM rate.");
        }
        if !video {
            warnings.push("Audio keeps clip positions and full source handles. Trailing empty track time and sequence timecode are reported in preflight.");
        }
        Ok(serde_json::json!({
            "composition":self.plan.composition,"tracks":tracks,"rounded_audio_clips":rounded,
            "warnings":warnings,
        }))
    }

    fn place_track(
        &self,
        doc: &mut Document,
        track: &Track,
        timeline_rate: Rate,
        audio_rate: Rate,
        shifted: impl Fn(Time) -> Result<Time, String>,
    ) -> Result<(String, Vec<String>, usize), String> {
        let kind = if track.kind == AafTrackKind::Picture {
            TrackKind::Video
        } else {
            TrackKind::Audio
        };
        let track_id = format!("{}-track-{}", self.options.prefix, track.id);
        let mut members = Vec::with_capacity(track.clips.len());
        let mut rounded = 0;
        for (index, clip) in track.clips.iter().enumerate() {
            let source = &self.media[&clip.source];
            let id = format!("{track_id}-{}", index + 1);
            let start = shifted(clip.start)?;
            let end = shifted(clip.start.add(clip.duration)?)?;
            if kind == TrackKind::Video {
                if track.edit_rate != timeline_rate {
                    return Err(
                        "AAF picture track edit rate does not match the active timeline".into(),
                    );
                }
                let (start, start_fraction) = start.rounded(timeline_rate)?;
                let (end, end_fraction) = end.rounded(timeline_rate)?;
                let (offset, offset_fraction) = clip.source_start.rounded(timeline_rate)?;
                if start_fraction || end_fraction || offset_fraction || end <= start {
                    return Err("AAF picture cuts require integral picture edit boundaries".into());
                }
                let mut layer = source
                    .layers
                    .first()
                    .cloned()
                    .ok_or("AAF MOV has no picture layer")?;
                layer.id.clone_from(&id);
                layer.name = crate::presentation::parse_name(&clip.name)?;
                layer.span = Some(LayerSpan { start, end });
                if let Some(sequence) = layer
                    .raster
                    .as_mut()
                    .and_then(|raster| raster.sequence.as_mut())
                {
                    sequence.start = i64::from(start) - i64::from(offset);
                }
                doc.append(layer)?;
                doc.assets.merge(&source.assets);
            } else {
                let (start, start_fraction) = start.rounded(audio_rate)?;
                let (end, end_fraction) = end.rounded(audio_rate)?;
                let (offset, offset_fraction) = clip.source_start.rounded(audio_rate)?;
                let length = end
                    .checked_sub(start)
                    .filter(|length| *length != 0)
                    .ok_or("AAF audio cut rounds to an empty native range")?;
                rounded += usize::from(start_fraction || end_fraction || offset_fraction);
                doc.append_otio_audio(
                    source,
                    ImportedAudio {
                        id: &id,
                        name: Some(&clip.name),
                        locked: false,
                        timing: (start, offset, length),
                        picture: None,
                    },
                )?;
            }
            members.push(id);
        }
        doc.append_imported_track(kind, track_id.clone(), track.name.clone(), members.clone())?;
        Ok((track_id, members, rounded))
    }
}

fn normalize(
    source: &Source,
    bytes: &[u8],
    total_frames: &mut u64,
    total_pixels: &mut u64,
) -> Result<Document, String> {
    match source.format {
        Format::Pcm {
            sample_rate,
            channels,
            bits,
        } => {
            let (frames, fraction) = source.duration.rounded(Rate::integer(sample_rate))?;
            if fraction || frames == 0 {
                return Err("AAF descriptor does not describe a full PCM sample range".into());
            }
            let doc = if source.embedded {
                Document::from_aaf_pcm(bytes, sample_rate, channels, bits, frames)?
            } else if bytes
                .get(4..8)
                .is_some_and(|tag| matches!(tag, b"ftyp" | b"moov" | b"mdat" | b"wide"))
            {
                Document::read_otio_mov(bytes, false, true, |_, _, _, _, rate| {
                    if rate != Some(sample_rate) {
                        return Err("mapped MOV lacks the declared PCM soundtrack rate".into());
                    }
                    Ok(())
                })?
            } else {
                Document::from_audio(bytes, "source")?
            };
            let (actual_rate, actual_channels, actual_depth, actual_frames) =
                doc.aaf_audio_format()?;
            let depth = if bits == 16 {
                WavDepth::Pcm16
            } else {
                WavDepth::Pcm24
            };
            if (actual_rate, actual_channels, actual_depth, actual_frames)
                != (sample_rate, channels, depth, frames)
            {
                return Err(
                    "mapped PCM needs the exact source rate, channels, precision and frame count"
                        .into(),
                );
            }
            Ok(doc)
        }
        Format::Picture {
            width,
            height,
            frame_rate,
        } => {
            let (expected, fractional) = source.duration.rounded(frame_rate)?;
            if fractional || expected == 0 {
                return Err("AAF picture descriptor does not describe full source frames".into());
            }
            Document::read_otio_mov(bytes, true, false, |w, h, frames, fps, _| {
                if (w, h, frames) != (width, height, expected)
                    || !matching_fps(fps, frame_rate.as_float())
                {
                    return Err("mapped Motion JPEG MOV needs matching dimensions, frame rate and frame count".into());
                }
                *total_frames += u64::from(frames);
                *total_pixels += u64::from(frames) * u64::from(w) * u64::from(h);
                if *total_frames > u64::from(ANIMATION_MAX_FRAMES)
                    || *total_pixels > ANIMATION_MAX_PIXELS
                {
                    return Err("AAF picture media exceeds the aggregate decode budget".into());
                }
                Ok(())
            })
        }
    }
}

fn selected_rates(plan: &Plan) -> Result<(Option<u32>, Option<Rate>), String> {
    let mut audio = None;
    let mut picture = None;
    for source in plan.sources.values() {
        match source.format {
            Format::Pcm { sample_rate, .. } if *audio.get_or_insert(sample_rate) != sample_rate => {
                return Err("selected AAF audio sources must share a sample rate".into());
            }
            Format::Picture { frame_rate, .. }
                if *picture.get_or_insert(frame_rate) != frame_rate =>
            {
                return Err("selected AAF picture sources must share a frame rate".into());
            }
            _ => (),
        }
    }
    for track in &plan.tracks {
        if track.kind == AafTrackKind::Picture
            && picture.is_some_and(|rate| rate != track.edit_rate)
        {
            return Err("AAF picture track and source rates must match without retiming".into());
        }
    }
    Ok((audio, picture))
}

fn shift(rate: Rate, amount: i64) -> Result<(Time, bool), String> {
    let magnitude = amount
        .checked_abs()
        .ok_or("AAF offset is outside the supported range")?;
    Ok((Time::units(magnitude, rate)?, amount < 0))
}
