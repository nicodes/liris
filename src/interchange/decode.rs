use super::package::Package;
use crate::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, Document, MAX_FILE_BYTES, MOV_IMPORT_MAX_BYTES,
    WAV_IMPORT_MAX_BYTES,
    audio::{ImportedAudio, WavePool},
    raster::Assets,
    timeline::{LayerSpan, Timeline, frame_sample},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Video,
    Audio,
}

#[derive(Clone, Copy)]
pub(crate) struct SourceRange {
    pub(crate) start: f64,
    pub(crate) length: f64,
    pub(crate) frame_clock: bool,
}

pub(crate) struct Item {
    pub(crate) kind: Kind,
    pub(crate) at: f64,
    pub(crate) path: String,
    pub(crate) range: SourceRange,
    pub(crate) available: SourceRange,
    pub(crate) name: String,
    pub(crate) private: Value,
    pub(crate) link: Option<u32>,
    pub(crate) track_locked: bool,
    pub(crate) frame_start: bool,
}

pub(crate) struct Edit {
    pub(crate) dimensions: (u32, u32),
    pub(crate) timeline: Timeline,
    pub(crate) media_fps: f64,
    pub(crate) rate: u32,
    pub(crate) keep_audio_session: bool,
    pub(crate) clips: Vec<Item>,
    pub(crate) nests: usize,
}

#[derive(Clone, Default)]
pub(crate) struct Streams {
    pub(crate) picture: bool,
    pub(crate) audio: bool,
    pub(crate) optional_audio: bool,
}

pub(crate) fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-8_f64.max(16.0 * f64::EPSILON * a.abs().max(b.abs()))
}

pub(crate) fn whole(value: f64) -> Option<u32> {
    let rounded = value.round();
    (value >= 0.0 && rounded <= f64::from(u32::MAX) && near(rounded, value))
        .then_some(rounded as u32)
}

pub(crate) fn matching_fps(a: f64, b: f64) -> bool {
    (a - b).abs() <= 16.0 * f64::EPSILON * a.abs().max(b.abs())
}

pub(crate) struct Sources<'a> {
    sources: BTreeMap<&'a str, Document>,
    movie_sound: BTreeMap<&'a str, Option<u32>>,
    pub(crate) dimensions: (u32, u32),
    pub(crate) fps: f64,
    pub(crate) audio_rate: Option<u32>,
    assets: Assets,
    audio_assets: WavePool,
}

impl<'a> Sources<'a> {
    pub(crate) fn load(
        package: &mut Package<'_>,
        references: BTreeMap<&'a str, Streams>,
    ) -> Result<Self, String> {
        package.require_references(&references.keys().copied().collect::<BTreeSet<_>>())?;
        let mut sources = BTreeMap::new();
        let mut picture_settings = None;
        let mut movie_sound = BTreeMap::new();
        let mut audio_rate = None;
        let mut assets = Assets::default();
        let mut audio_assets = WavePool::default();
        let mut total_frames = 0_u64;
        let mut total_pixels = 0_u64;
        for (path, streams) in references {
            let source = if path.ends_with(".mov") {
                let media = package.read(path, MOV_IMPORT_MAX_BYTES)?;
                Document::read_otio_mov(&media, streams.picture, streams.audio || streams.optional_audio, |w,h,n,fps,sample_rate| {
                    movie_sound.insert(path, sample_rate);
                    if streams.audio && sample_rate.is_none() {
                        return Err("interchange audio references a MOV without a PCM soundtrack".into());
                    }
                    if streams.picture {
                        let (size, rate) = picture_settings.get_or_insert(((w,h),fps));
                        if *size != (w,h) || !matching_fps(*rate, fps) {
                            return Err("interchange picture sources must share dimensions and frame rate".into());
                        }
                        total_frames += u64::from(n);
                        total_pixels += u64::from(n) * u64::from(w) * u64::from(h);
                        if total_frames > u64::from(ANIMATION_MAX_FRAMES) || total_pixels > ANIMATION_MAX_PIXELS {
                            return Err("interchange picture sources exceed the aggregate frame or pixel budget".into());
                        }
                    }
                    Ok(())
                }).map_err(|error| format!("{path}: {error}"))?
            } else {
                let media = package.read(path, WAV_IMPORT_MAX_BYTES)?;
                Document::from_wav(&media, "source").map_err(|error| format!("{path}: {error}"))?
            };
            if streams.audio || streams.optional_audio && source.audio.is_some() {
                let actual = source
                    .audio
                    .as_ref()
                    .ok_or("missing interchange audio source")?
                    .sample_rate;
                if *audio_rate.get_or_insert(actual) != actual {
                    return Err("interchange audio sources must share a sample rate".into());
                }
                audio_assets.merge(&source.audio_assets);
            }
            if streams.picture {
                assets.merge(&source.assets);
            }
            if assets.field_bytes() + audio_assets.field_bytes() > MAX_FILE_BYTES as usize {
                return Err(
                    "normalized interchange media exceeds the native project size limit".into(),
                );
            }
            sources.insert(path, source);
        }

        let (dimensions, fps) = picture_settings.ok_or("missing interchange picture source")?;
        Ok(Self {
            sources,
            movie_sound,
            dimensions,
            fps,
            audio_rate,
            assets,
            audio_assets,
        })
    }

    pub(crate) fn get(&self, path: &str) -> &Document {
        &self.sources[path]
    }

    pub(crate) fn audio_format(&self, path: &str) -> Result<Option<(u32, u32)>, String> {
        if let Some(rate) = self.movie_sound.get(path) {
            return Ok(rate.map(|rate| (rate, 2)));
        }
        let source = self.get(path);
        let rate = source
            .audio
            .as_ref()
            .ok_or("missing interchange WAV session")?
            .sample_rate;
        let lanes = source.audio_lane_items(&[], self.fps)?;
        let channels = lanes
            .first()
            .ok_or("missing interchange WAV clip")?
            .channels;
        Ok(Some((rate, u32::from(channels))))
    }

    pub(crate) fn assemble(self, edit: &Edit) -> Result<Document, String> {
        let mut doc = Document::new(edit.dimensions.0, edit.dimensions.1)?;
        doc.set_timeline(edit.timeline)?;
        doc.assets = self.assets;
        doc.audio_assets = self.audio_assets;
        let pictures = import_pictures(&mut doc, edit, &self.sources)?;
        import_audio(&mut doc, edit, &self.sources, pictures)?;
        if edit.keep_audio_session && doc.audio.is_none() {
            doc.start_empty_otio_audio(edit.rate);
        }
        doc.validate()?;
        let metadata = serde_json::to_vec(&doc.view(false)).map_err(|error| error.to_string())?;
        if metadata.len() + doc.assets.field_bytes() + doc.audio_assets.field_bytes() + 256
            > MAX_FILE_BYTES as usize
        {
            return Err("normalized interchange exceeds the native project size limit".into());
        }
        Ok(doc)
    }
}

struct Picture<'a> {
    index: usize,
    item: &'a Item,
    id: String,
    start: u32,
    length: u32,
    source_in: u32,
    frames: u32,
}

fn import_pictures<'a>(
    doc: &mut Document,
    edit: &'a Edit,
    sources: &BTreeMap<&str, Document>,
) -> Result<HashMap<u32, Picture<'a>>, String> {
    let mut links = HashMap::new();
    let mut ids = Ids::new(&edit.clips, Kind::Video)?;
    for (i, item) in edit
        .clips
        .iter()
        .filter(|item| item.kind == Kind::Video)
        .enumerate()
    {
        let source = &sources[item.path.as_str()];
        let frames = source.require_timeline()?.frames;
        let mut layer = source.layers[0].clone();
        let start = as_whole(item.at * edit.media_fps, "picture start")?;
        let length = as_whole(item.range.length * edit.media_fps, "picture duration")?;
        let source_in = as_whole(item.range.start * edit.media_fps, "picture source start")?;
        let end = start
            .checked_add(length)
            .ok_or("interchange picture end overflows")?;
        let source_out = source_in
            .checked_add(length)
            .ok_or("interchange picture source end overflows")?;
        if length == 0
            || end > edit.timeline.frames
            || source_out > frames
            || !near(item.available.length * edit.media_fps, f64::from(frames))
        {
            return Err(
                "interchange picture range conflicts with its timeline or MOV source".into(),
            );
        }
        let id = ids.pick(item, "video", i)?;
        layer.id.clone_from(&id);
        if !item.name.is_empty() && item.name != id {
            crate::presentation::validate_name(&item.name)?;
            layer.name = Some(item.name.clone());
        }
        layer.locked = locked(item)?;
        layer.span = Some(LayerSpan { start, end });
        if let Some(sequence) = layer
            .raster
            .as_mut()
            .and_then(|raster| raster.sequence.as_mut())
        {
            sequence.start = i64::from(start) - i64::from(source_in);
        }
        verify(&item.private, "start", start)?;
        verify(&item.private, "end", end)?;
        verify(&item.private, "source_in", source_in)?;
        verify(&item.private, "source_out", source_out)?;
        verify(&item.private, "source_frames", frames)?;
        verify(&item.private, "width", edit.dimensions.0)?;
        verify(&item.private, "height", edit.dimensions.1)?;
        if let Some(link) = item.link {
            let picture = Picture {
                index: doc.layers.len(),
                item,
                id,
                start,
                length,
                source_in,
                frames,
            };
            if links.insert(link, picture).is_some() {
                return Err(
                    "interchange link must match exactly one picture and one audio clip".into(),
                );
            }
        } else {
            verify_link(&item.private, "linked_audio", None)?;
        }
        doc.append(layer)?;
    }
    Ok(links)
}

fn import_audio(
    doc: &mut Document,
    edit: &Edit,
    sources: &BTreeMap<&str, Document>,
    mut links: HashMap<u32, Picture<'_>>,
) -> Result<(), String> {
    let mut ids = Ids::new(&edit.clips, Kind::Audio)?;
    for (i, item) in edit
        .clips
        .iter()
        .filter(|item| item.kind == Kind::Audio)
        .enumerate()
    {
        let id = ids.pick(item, "audio", i)?;
        let source = &sources[item.path.as_str()];
        let items = source.audio_lane_items(&[], edit.media_fps)?;
        let original = items
            .first()
            .ok_or("interchange audio source has no soundtrack")?;
        let frames = original.source_frames;
        let rate = f64::from(edit.rate);
        let native = &item.private;
        verify(native, "sample_rate", edit.rate)?;
        verify(native, "channels", u32::from(original.channels))?;
        verify(native, "source_frames", frames)?;
        if let Some(depth) = native.get("bit_depth")
            && depth.as_str() != Some(original.bit_depth.as_str())
        {
            return Err("interchange native audio bit depth disagrees with its source".into());
        }
        let mut picture = None;
        let timing = if let Some(link) = item.link {
            let paired = links
                .remove(&link)
                .ok_or("unmatched or duplicate interchange audio link")?;
            if !near(item.at * edit.media_fps, f64::from(paired.start))
                || !near(
                    item.range.start * edit.media_fps,
                    f64::from(paired.source_in),
                )
                || !near(item.range.length * edit.media_fps, f64::from(paired.length))
                || (!near(item.available.length * rate, f64::from(frames))
                    && !near(
                        item.available.length * edit.media_fps,
                        f64::from(paired.frames),
                    ))
            {
                return Err("linked interchange audio and picture ranges disagree".into());
            }
            verify_link(&paired.item.private, "linked_audio", Some(&id))?;
            verify_link(native, "linked_layer", Some(&paired.id))?;
            picture = Some(paired.index);
            (0, 0, 0)
        } else {
            verify_link(native, "linked_layer", None)?;
            let movie = if item.path.ends_with(".mov") {
                Some(source.require_timeline()?)
            } else {
                None
            };
            independent(item, edit, frames, movie)?
        };
        let (start, offset, length) = doc.append_otio_audio(
            source,
            ImportedAudio {
                id: &id,
                name: None,
                locked: locked(item)?,
                timing,
                picture,
            },
        )?;
        verify(native, "sample_start", start)?;
        verify(native, "sample_end", start + length)?;
        verify(native, "offset", offset)?;
    }
    if !links.is_empty() {
        return Err("unmatched interchange picture link".into());
    }
    Ok(())
}

fn independent(
    item: &Item,
    edit: &Edit,
    frames: u32,
    movie: Option<crate::timeline::Timeline>,
) -> Result<(u32, u32, u32), String> {
    let rate = f64::from(edit.rate);
    let sample = |frame| frame_sample(frame, edit.rate, edit.media_fps);
    let available = item.available.length * rate;
    let available_matches = near(available, f64::from(frames))
        || (item.available.frame_clock && {
            let duration = as_whole(
                item.available.length * edit.media_fps,
                "audio available duration",
            )?;
            sample(i64::from(duration)).floor() as u32 == frames
        })
        || movie.is_some_and(|movie| {
            let nominal =
                frame_sample(i64::from(movie.frames), edit.rate, movie.fps).floor() as u32;
            frames.abs_diff(nominal) <= 1
                && near(item.available.length * movie.fps, f64::from(movie.frames))
        });
    let frame_mode = item.frame_start && item.range.frame_clock;
    let (start, offset, end, source_end) = if frame_mode {
        let frame = |seconds, field| as_whole(seconds * edit.media_fps, field).map(i64::from);
        let at = frame(item.at, "audio start")?;
        let out = frame(item.at + item.range.length, "audio end")?;
        let source = frame(item.range.start, "audio source offset")?;
        if item.private.is_null() {
            let ideal_source_end = sample(source + out - at);
            if ideal_source_end > f64::from(frames) + 1.0
                && !near(ideal_source_end, f64::from(frames) + 1.0)
            {
                return Err("interchange audio range exceeds its source duration".into());
            }
            let origin = sample(at - source).ceil() as i64;
            let start = (sample(at).floor() as i64).max(origin);
            let end = (sample(out).floor() as i64).min(origin + i64::from(frames));
            let to_sample =
                |value| u32::try_from(value).map_err(|_| "interchange audio range overflows");
            (
                to_sample(start)?,
                to_sample(start - origin)?,
                to_sample(end)?,
                to_sample(end - origin)?,
            )
        } else {
            // Earlier native packages used floor-projected boundaries on both clocks.
            let floor = |frame| sample(frame).floor() as u32;
            (
                floor(at),
                floor(source),
                floor(out),
                floor(source + out - at),
            )
        }
    } else {
        let project = |seconds, field| as_whole(seconds * rate, field);
        (
            project(item.at, "audio start")?,
            project(item.range.start, "audio source offset")?,
            project(item.at + item.range.length, "audio end")?,
            project(item.range.start + item.range.length, "audio source end")?,
        )
    };
    if !available_matches
        || end <= start
        || source_end > frames
        || source_end.checked_sub(offset) != Some(end - start)
        || u64::from(end) > sample(i64::from(edit.timeline.frames)).floor() as u64
    {
        return Err("interchange audio range conflicts with its source or timeline".into());
    }
    Ok((start, offset, end - start))
}

fn as_whole(value: f64, field: &str) -> Result<u32, String> {
    whole(value)
        .ok_or_else(|| format!("interchange {field} does not align to its frame or sample clock"))
}

fn verify(metadata: &Value, key: &str, expected: u32) -> Result<(), String> {
    if let Some(value) = metadata.get(key)
        && value.as_u64() != Some(u64::from(expected))
    {
        return Err(format!(
            "interchange native {key} conflicts with its timed range or media"
        ));
    }
    Ok(())
}

fn verify_link(metadata: &Value, key: &str, expected: Option<&str>) -> Result<(), String> {
    if let Some(value) = metadata.get(key)
        && !(value.is_null() && expected.is_none()
            || value.as_str().is_some() && value.as_str() == expected)
    {
        return Err(format!("interchange native {key} conflicts with its link"));
    }
    Ok(())
}

fn locked(item: &Item) -> Result<bool, String> {
    match item.private.get("locked") {
        None => Ok(item.track_locked),
        Some(value) => value
            .as_bool()
            .map(|value| value || item.track_locked)
            .ok_or("invalid interchange native lock".into()),
    }
}

struct Ids {
    reserved: HashSet<String>,
    used: HashSet<String>,
}

impl Ids {
    fn new(items: &[Item], kind: Kind) -> Result<Self, String> {
        let mut reserved = HashSet::new();
        for value in items
            .iter()
            .filter(|item| item.kind == kind)
            .filter_map(|item| item.private.get("id"))
        {
            let id = value
                .as_str()
                .filter(|id| crate::valid_layer_id(id))
                .ok_or("invalid interchange native clip ID")?;
            if !reserved.insert(id.to_owned()) {
                return Err("duplicate interchange native clip ID".into());
            }
        }
        Ok(Self {
            reserved,
            used: HashSet::new(),
        })
    }

    fn pick(&mut self, item: &Item, prefix: &str, index: usize) -> Result<String, String> {
        let id = if let Some(id) = item.private["id"].as_str() {
            id.to_owned()
        } else if crate::valid_layer_id(&item.name)
            && !self.reserved.contains(&item.name)
            && !self.used.contains(&item.name)
        {
            item.name.clone()
        } else {
            let mut number = index + 1;
            loop {
                let candidate = format!("{prefix}-{number}");
                if !self.reserved.contains(&candidate) && !self.used.contains(&candidate) {
                    break candidate;
                }
                number += 1;
            }
        };
        if !self.used.insert(id.clone()) {
            return Err("duplicate interchange clip ID".into());
        }
        Ok(id)
    }
}
