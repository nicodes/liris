mod package;
mod timeline;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::Value;

use crate::{
    ANIMATION_MAX_FRAMES, ANIMATION_MAX_PIXELS, Document, MAX_FILE_BYTES, MOV_IMPORT_MAX_BYTES,
    WAV_IMPORT_MAX_BYTES,
    audio::ImportedAudio,
    timeline::{LayerSpan, frame_sample},
};

use package::Package;
use timeline::{Edit, Item, Kind, near, whole};

impl Document {
    /// Opens a portable OTIO package as a new editable document with embedded media.
    pub fn from_otio(bytes: &[u8]) -> Result<Self, String> {
        let mut package = Package::open(bytes)?;
        let json = package.read("timeline.otio", 8 * 1024 * 1024)?;
        let timeline =
            serde_json::from_slice(&json).map_err(|error| format!("invalid OTIO JSON: {error}"))?;
        let edit = Edit::read(&timeline)?;
        if edit
            .clips
            .iter()
            .filter(|item| item.kind == Kind::Audio)
            .count()
            > crate::AUDIO_MAX_CLIPS
        {
            return Err(format!(
                "OTIO exceeds the {} audio clip limit",
                crate::AUDIO_MAX_CLIPS
            ));
        }
        let paths = edit
            .clips
            .iter()
            .map(|item| item.path.as_str())
            .collect::<BTreeSet<_>>();
        package.require_references(&paths)?;
        let (width, height) = edit.dimensions;
        let mut doc = Self::new(width, height)?;
        doc.set_timeline(edit.timeline)?;
        let mut sources = BTreeMap::new();
        let mut total_frames = 0_u64;
        let mut total_pixels = 0_u64;
        for path in paths {
            let source = if path.ends_with(".mov") {
                let media = package.read(path, MOV_IMPORT_MAX_BYTES)?;
                let source = Self::read_mov_checked(&media, "source", false, |w,h,n,fps,audio| {
                    if audio || (w,h) != (width,height) || !near(fps, edit.media_fps) {
                        return Err("OTIO MOV must be silent and match the timeline dimensions and frame rate".into());
                    }
                    total_frames += u64::from(n);
                    total_pixels += u64::from(n) * u64::from(w) * u64::from(h);
                    if total_frames > u64::from(ANIMATION_MAX_FRAMES) || total_pixels > ANIMATION_MAX_PIXELS {
                        return Err("OTIO picture sources exceed the aggregate frame or pixel budget".into());
                    }
                    Ok(())
                }).map_err(|error| format!("{path}: {error}"))?;
                doc.assets.merge(&source.assets);
                source
            } else {
                let media = package.read(path, WAV_IMPORT_MAX_BYTES)?;
                let source =
                    Self::from_wav(&media, "source").map_err(|error| format!("{path}: {error}"))?;
                if source
                    .audio
                    .as_ref()
                    .is_none_or(|audio| audio.sample_rate != edit.rate)
                {
                    return Err(format!(
                        "OTIO WAV {path:?} does not match the timeline sample rate"
                    ));
                }
                doc.audio_assets.merge(&source.audio_assets);
                source
            };
            if doc.assets.field_bytes() + doc.audio_assets.field_bytes() > MAX_FILE_BYTES as usize {
                return Err("normalized OTIO media exceeds the native project size limit".into());
            }
            sources.insert(path, source);
        }
        let pictures = import_pictures(&mut doc, &edit, &sources)?;
        import_audio(&mut doc, &edit, &sources, pictures)?;
        if edit.keep_audio_session && doc.audio.is_none() {
            doc.start_empty_otio_audio(edit.rate);
        }
        doc.validate()?;
        let metadata = serde_json::to_vec(&doc.view(false)).map_err(|error| error.to_string())?;
        if metadata.len() + doc.assets.field_bytes() + doc.audio_assets.field_bytes() + 256
            > MAX_FILE_BYTES as usize
        {
            return Err("normalized OTIO exceeds the native project size limit".into());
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
            .ok_or("OTIO picture end overflows")?;
        let source_out = source_in
            .checked_add(length)
            .ok_or("OTIO picture source end overflows")?;
        if length == 0
            || end > edit.timeline.frames
            || source_out > frames
            || !near(item.available.length * edit.media_fps, f64::from(frames))
        {
            return Err("OTIO picture range conflicts with its timeline or MOV source".into());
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
                return Err("OTIO link must match exactly one picture and one audio clip".into());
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
        let original = &items[0];
        let frames = original.source_frames;
        let rate = f64::from(edit.rate);
        let native = &item.private;
        verify(native, "sample_rate", edit.rate)?;
        verify(native, "channels", u32::from(original.channels))?;
        verify(native, "source_frames", frames)?;
        if let Some(depth) = native.get("bit_depth")
            && depth.as_str() != Some(original.bit_depth.as_str())
        {
            return Err("OTIO native audio bit depth disagrees with its WAV".into());
        }
        let mut picture = None;
        let timing = if let Some(link) = item.link {
            let paired = links
                .remove(&link)
                .ok_or("unmatched or duplicate OTIO audio link")?;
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
                return Err("linked OTIO audio and picture ranges disagree".into());
            }
            verify_link(&paired.item.private, "linked_audio", Some(&id))?;
            verify_link(native, "linked_layer", Some(&paired.id))?;
            picture = Some(paired.index);
            (0, 0, 0)
        } else {
            verify_link(native, "linked_layer", None)?;
            independent(item, edit, frames)?
        };
        let (start, offset, length) = doc.append_otio_audio(
            source,
            ImportedAudio {
                id: &id,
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
        return Err("unmatched OTIO picture link".into());
    }
    Ok(())
}

fn independent(item: &Item, edit: &Edit, frames: u32) -> Result<(u32, u32, u32), String> {
    let rate = f64::from(edit.rate);
    let available = item.available.length * rate;

    // Native frame-clock clips use floored sample boundaries. Fractional ranges
    // use the WAV sample clock even when authored as fractions of video frames.
    let frame_mode = item.frame_start && item.range.frame_clock;
    let project = |seconds: f64, field: &str| {
        if frame_mode {
            let frame = as_whole(seconds * edit.media_fps, field)?;
            return Ok(frame_sample(i64::from(frame), edit.rate, edit.media_fps).floor() as u32);
        }
        as_whole(seconds * rate, field)
    };
    let available_matches = near(available, f64::from(frames))
        || (item.available.frame_clock && {
            let duration = as_whole(
                item.available.length * edit.media_fps,
                "WAV available duration",
            )?;
            frame_sample(i64::from(duration), edit.rate, edit.media_fps).floor() as u32 == frames
        });
    let start = project(item.at, "audio start")?;
    let end = project(item.at + item.range.length, "audio end")?;
    let offset = project(item.range.start, "audio source offset")?;
    let source_end = project(item.range.start + item.range.length, "audio source end")?;
    if !available_matches
        || end <= start
        || source_end > frames
        || source_end.checked_sub(offset) != Some(end - start)
        || u64::from(end)
            > frame_sample(i64::from(edit.timeline.frames), edit.rate, edit.media_fps).floor()
                as u64
    {
        return Err("OTIO audio range conflicts with its WAV or timeline".into());
    }
    Ok((start, offset, end - start))
}

fn as_whole(value: f64, field: &str) -> Result<u32, String> {
    whole(value).ok_or_else(|| format!("OTIO {field} does not align to its frame or sample clock"))
}

fn verify(metadata: &Value, key: &str, expected: u32) -> Result<(), String> {
    if let Some(value) = metadata.get(key)
        && value.as_u64() != Some(u64::from(expected))
    {
        return Err(format!(
            "OTIO native {key} conflicts with its timed range or media"
        ));
    }
    Ok(())
}

fn verify_link(metadata: &Value, key: &str, expected: Option<&str>) -> Result<(), String> {
    if let Some(value) = metadata.get(key)
        && !(value.is_null() && expected.is_none()
            || value.as_str().is_some() && value.as_str() == expected)
    {
        return Err(format!("OTIO native {key} conflicts with its link"));
    }
    Ok(())
}

fn locked(item: &Item) -> Result<bool, String> {
    match item.private.get("locked") {
        None => Ok(item.track_locked),
        Some(value) => value
            .as_bool()
            .map(|value| value || item.track_locked)
            .ok_or("invalid OTIO native lock".into()),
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
                .ok_or("invalid OTIO native clip ID")?;
            if !reserved.insert(id.to_owned()) {
                return Err("duplicate OTIO native clip ID".into());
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
            return Err("duplicate OTIO clip ID".into());
        }
        Ok(id)
    }
}
