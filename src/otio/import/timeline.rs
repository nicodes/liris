mod filmcraft;

use std::collections::BTreeMap;

use super::super::MAX_OTIO_CLIPS;
use super::package::media_path;
use crate::{
    animation_export::frame_rate,
    timeline::{MAX_TIMELINE_FRAMES, Timeline},
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Video,
    Audio,
}

#[derive(Deserialize)]
struct Time {
    #[serde(rename = "OTIO_SCHEMA")]
    schema: String,
    value: f64,
    rate: f64,
}

impl Time {
    fn seconds(&self) -> Result<f64, String> {
        let seconds = self.value / self.rate;
        if self.schema != "RationalTime.1"
            || !seconds.is_finite()
            || !self.rate.is_finite()
            || self.rate <= 0.0
            || self.value < 0.0
            || seconds > f64::from(MAX_TIMELINE_FRAMES) + 1.0
        {
            return Err("invalid or unsupported OTIO rational time".into());
        }
        Ok(seconds)
    }
}

#[derive(Deserialize)]
struct Range {
    #[serde(rename = "OTIO_SCHEMA")]
    schema: String,
    start_time: Time,
    duration: Time,
}

#[derive(Clone, Copy)]
pub(super) struct SourceRange {
    pub(super) start: f64,
    pub(super) length: f64,
    pub(super) frame_clock: bool,
}

pub(super) struct Item {
    pub(super) kind: Kind,
    pub(super) at: f64,
    pub(super) path: String,
    pub(super) range: SourceRange,
    pub(super) available: SourceRange,
    pub(super) name: String,
    pub(super) private: Value,
    pub(super) link: Option<u32>,
    pub(super) track_locked: bool,
    pub(super) frame_start: bool,
}

pub(super) struct Edit {
    pub(super) dimensions: (u32, u32),
    pub(super) timeline: Timeline,
    pub(super) media_fps: f64,
    pub(super) rate: u32,
    pub(super) keep_audio_session: bool,
    pub(super) clips: Vec<Item>,
}

fn schema(node: &Value, expected: &str) -> Result<(), String> {
    if node["OTIO_SCHEMA"] != expected {
        return Err(format!(
            "expected {expected}, found unsupported OTIO schema {}",
            node["OTIO_SCHEMA"]
        ));
    }
    Ok(())
}

fn default_bool(value: &Value, default: bool) -> bool {
    value.is_null() || value.as_bool() == Some(default)
}

fn default_number(value: &Value, default: f64) -> bool {
    value.is_null() || value.as_f64() == Some(default)
}

fn empty(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

fn neutral(node: &Value) -> Result<(), String> {
    if !default_bool(&node["enabled"], true) || !empty(&node["effects"]) || !empty(&node["markers"])
    {
        return Err("OTIO disabled items, effects and markers are unsupported".into());
    }
    Ok(())
}

fn integer(value: &Value, field: &str) -> Result<u32, String> {
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| format!("invalid or missing OTIO {field}"))
}

pub(super) fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-8_f64.max(16.0 * f64::EPSILON * a.abs().max(b.abs()))
}

pub(super) fn whole(value: f64) -> Option<u32> {
    let rounded = value.round();
    (value >= 0.0 && rounded <= f64::from(u32::MAX) && near(rounded, value))
        .then_some(rounded as u32)
}

fn read_range(node: &Value, fps: f64) -> Result<SourceRange, String> {
    let range =
        Range::deserialize(node).map_err(|error| format!("invalid OTIO time range: {error}"))?;
    if range.schema != "TimeRange.1" {
        return Err("unsupported OTIO time range schema".into());
    }
    let start = range.start_time.seconds()?;
    let length = range.duration.seconds()?;
    if length <= 0.0 {
        return Err("OTIO time ranges must have positive durations".into());
    }
    Ok(SourceRange {
        start,
        length,
        frame_clock: near(range.duration.rate, fps)
            && near(range.start_time.rate, fps)
            && whole(range.duration.value).is_some()
            && whole(range.start_time.value).is_some(),
    })
}

fn check_vendor_mix(meta: &Value, scope: &str) -> Result<(), String> {
    if !empty(&meta["master_effects"])
        || !default_number(&meta["master_volume_db"], 0.0)
        || !default_bool(&meta["muted"], false)
        || !default_bool(&meta["solo"], false)
        || !default_number(&meta["volume_db"], 0.0)
        || !default_number(&meta["pan"], 0.0)
        || !default_number(&meta["gain_db"], 0.0)
        || !default_bool(&meta["scale_to_frame"], false)
        || !meta["group"].is_null()
    {
        return Err(format!(
            "unsupported OTIO vendor mix or geometry in {scope}"
        ));
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Streams {
    pub(super) picture: bool,
    pub(super) audio: bool,
}

pub(super) fn media_references(root: &Value) -> Result<BTreeMap<&str, Streams>, String> {
    schema(root, "Timeline.1")?;
    let mut media = BTreeMap::<&str, Streams>::new();
    let mut clips = 0;
    let mut audio = 0;
    let mut item_count = 0;
    for track in tracks(root)? {
        let kind = track_kind(track)?;
        for clip in children(track)? {
            item_count += 1;
            if item_count > MAX_OTIO_CLIPS * 3 {
                return Err("too many OTIO timeline items".into());
            }
            match clip["OTIO_SCHEMA"].as_str() {
                Some("Gap.1") => continue,
                Some("Clip.2") => {}
                _ => {
                    return Err(
                        "unsupported OTIO timeline item (nesting and transitions are unsupported)"
                            .into(),
                    );
                }
            }
            clips += 1;
            if clips > MAX_OTIO_CLIPS {
                return Err("too many OTIO clips".into());
            }
            let (_, path) = reference(clip, kind)?;
            let streams = media.entry(path).or_default();
            match kind {
                Kind::Video => streams.picture = true,
                Kind::Audio => {
                    streams.audio = true;
                    audio += 1;
                    if audio > crate::AUDIO_MAX_CLIPS {
                        return Err(format!(
                            "OTIO exceeds the {} audio clip limit",
                            crate::AUDIO_MAX_CLIPS
                        ));
                    }
                }
            }
        }
    }
    if !media.values().any(|streams| streams.picture) {
        return Err("OTIO requires at least one picture clip".into());
    }
    Ok(media)
}

fn tracks(root: &Value) -> Result<&[Value], String> {
    let stack = &root["tracks"];
    schema(stack, "Stack.1")?;
    neutral(stack)?;
    if !stack["source_range"].is_null() {
        return Err("OTIO trimmed stacks are unsupported".into());
    }
    stack["children"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or("OTIO tracks must be an array".into())
}

fn track_kind(track: &Value) -> Result<Kind, String> {
    schema(track, "Track.1")?;
    match track["kind"].as_str() {
        Some("Video") => Ok(Kind::Video),
        Some("Audio") => Ok(Kind::Audio),
        _ => Err("unsupported OTIO track kind".into()),
    }
}

fn children(track: &Value) -> Result<&[Value], String> {
    track["children"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or("OTIO track children must be an array".into())
}

pub(super) fn matching_fps(a: f64, b: f64) -> bool {
    (a - b).abs() <= 16.0 * f64::EPSILON * a.abs().max(b.abs())
}

impl Edit {
    pub(super) fn read(
        root: &Value,
        dimensions: (u32, u32),
        media_fps: f64,
        audio_rate: Option<u32>,
    ) -> Result<Self, String> {
        schema(root, "Timeline.1")?;
        neutral(root)?;
        let meta = &root["metadata"]["liris"];
        if !meta.is_null() && !meta.is_object() {
            return Err("invalid OTIO native timeline metadata".into());
        }
        let vendor = &root["metadata"]["filmcraft"];
        let settings = &vendor["settings"];
        if !settings.is_null() && !settings.is_object() {
            return Err("invalid OTIO timeline settings".into());
        }
        check_vendor_mix(vendor, "timeline")?;
        if !settings["par"].is_null() && settings["par"] != serde_json::json!([1, 1]) {
            return Err("OTIO requires square pixels".into());
        }
        let origin = &root["global_start_time"];
        if !origin.is_null() {
            let time = Time::deserialize(origin)
                .map_err(|error| format!("invalid OTIO global start: {error}"))?;
            if time.seconds()? != 0.0 {
                return Err("OTIO requires a zero timeline origin".into());
            }
        }
        let dimensions_match = |field, expected| -> Result<bool, String> {
            Ok(settings[field].is_null() || integer(&settings[field], field)? == expected)
        };
        if !dimensions_match("width", dimensions.0)? || !dimensions_match("height", dimensions.1)? {
            return Err("OTIO declared dimensions conflict with its picture sources".into());
        }
        let rate = if settings["sample_rate"].is_null() {
            audio_rate.unwrap_or(48_000)
        } else {
            integer(&settings["sample_rate"], "sample rate")?
        };
        if !matches!(rate, 44_100 | 48_000) || audio_rate.is_some_and(|actual| actual != rate) {
            return Err(
                "OTIO sample rate conflicts with its audio sources or is unsupported".into(),
            );
        }
        let declared_rate = &settings["frame_rate"];
        let (num, den) = if declared_rate.is_null() {
            frame_rate(media_fps)
        } else {
            let num = integer(&declared_rate["num"], "rate numerator")?;
            let den = integer(&declared_rate["den"], "rate denominator")?;
            if den == 0 || !matching_fps(media_fps, f64::from(num) / f64::from(den)) {
                return Err("OTIO declared frame rate conflicts with its MOV sources".into());
            }
            (num, den)
        };
        let fps = if meta.is_null() {
            media_fps
        } else {
            let fps = meta["fps"]
                .as_f64()
                .ok_or("invalid OTIO native frame rate")?;
            if !(1.0..=240.0).contains(&fps) {
                return Err("invalid OTIO native frame rate".into());
            }
            let (a, b) = frame_rate(fps);
            if u64::from(a) * u64::from(den) != u64::from(b) * u64::from(num)
                || integer(&meta["width"], "native width")? != dimensions.0
                || integer(&meta["height"], "native height")? != dimensions.1
                || (!meta["sample_rate"].is_null()
                    && integer(&meta["sample_rate"], "native sample rate")? != rate)
            {
                return Err("OTIO native timeline metadata conflicts with its settings".into());
            }
            fps
        };
        let mut clips = Vec::new();
        let mut end: f64 = 0.0;
        let mut item_count = 0;
        for track in tracks(root)? {
            neutral(track)?;
            let vendor = &track["metadata"]["filmcraft"];
            check_vendor_mix(vendor, "track")?;
            if !empty(&vendor["effects"]) || !track["source_range"].is_null() {
                return Err("OTIO track effects and trims are unsupported".into());
            }
            let locked = vendor["locked"].as_bool().unwrap_or(false);
            let kind = track_kind(track)?;
            let children = children(track)?;
            let mut cursor = 0.0;
            let mut residual = 0.0;
            for node in children {
                item_count += 1;
                if item_count > MAX_OTIO_CLIPS * 3 {
                    return Err("too many OTIO timeline items".into());
                }
                neutral(node)?;
                let range = read_range(&node["source_range"], media_fps)?;
                match node["OTIO_SCHEMA"].as_str() {
                    Some("Gap.1") if range.start == 0.0 => {}
                    Some("Clip.2") => {
                        if clips.len() >= MAX_OTIO_CLIPS {
                            return Err("too many OTIO clips".into());
                        }
                        clips.push(read_clip(
                            node, kind, cursor, range, media_fps, locked, dimensions,
                        )?)
                    }
                    _ => return Err(
                        "unsupported OTIO timeline item (nesting and transitions are unsupported)"
                            .into(),
                    ),
                };
                // Keep mixed frame/sample placements accurate across long tracks.
                let corrected = range.length - residual;
                let next = cursor + corrected;
                residual = (next - cursor) - corrected;
                cursor = next;
                if cursor * media_fps > f64::from(MAX_TIMELINE_FRAMES) + 1e-8 {
                    return Err("OTIO track exceeds timeline length limit".into());
                }
            }
            if kind == Kind::Video && whole(cursor * media_fps).is_none() {
                return Err("OTIO picture tracks must use whole-frame cuts and gaps".into());
            }
            end = end.max(cursor);
        }
        if clips.iter().all(|item| item.kind != Kind::Video) {
            return Err("OTIO requires at least one picture clip".into());
        }
        let end = end * media_fps;
        let frames = whole(end).unwrap_or(end.ceil() as u32);
        if !meta.is_null() && integer(&meta["frames"], "native duration")? != frames {
            return Err("OTIO native duration conflicts with track timing".into());
        }
        let keep_audio_session = !meta["sample_rate"].is_null();
        Ok(Self {
            dimensions,
            timeline: Timeline { fps, frames },
            media_fps,
            rate,
            keep_audio_session,
            clips,
        })
    }
}

fn reference(node: &Value, kind: Kind) -> Result<(&Value, &str), String> {
    let references = node["media_references"]
        .as_object()
        .ok_or("missing OTIO media reference")?;
    let key = node["active_media_reference_key"]
        .as_str()
        .ok_or("missing active OTIO media reference")?;
    let reference = references
        .get(key)
        .filter(|_| references.len() == 1)
        .ok_or("OTIO clip must use one active external media reference")?;
    schema(reference, "ExternalReference.1")?;
    let path = reference["target_url"]
        .as_str()
        .filter(|path| media_path(path) && (kind == Kind::Audio || path.ends_with(".mov")))
        .ok_or("OTIO media must be a safe local media/ MOV or WAV path")?;
    Ok((reference, path))
}

fn read_clip(
    node: &Value,
    kind: Kind,
    at: f64,
    range: SourceRange,
    fps: f64,
    track_locked: bool,
    dimensions: (u32, u32),
) -> Result<Item, String> {
    let (reference, path) = reference(node, kind)?;
    let available = read_range(&reference["available_range"], fps)?;
    if available.start != 0.0 {
        return Err("OTIO media must have zero-based available ranges".into());
    }
    let private = &node["metadata"]["liris"];
    if !private.is_null() && !private.is_object() {
        return Err("invalid OTIO native clip metadata".into());
    }
    let vendor = &node["metadata"]["filmcraft"];
    check_vendor_mix(vendor, path)?;
    filmcraft::check_clip(vendor, dimensions, kind == Kind::Video)?;
    let link = if vendor["link"].is_null() {
        None
    } else {
        Some(integer(&vendor["link"], "link")?).filter(|&n| n != 0)
    };
    Ok(Item {
        kind,
        at,
        range,
        available,
        path: path.into(),
        link,
        track_locked,
        name: node["name"].as_str().unwrap_or_default().into(),
        private: private.clone(),
        frame_start: whole(at * fps).is_some(),
    })
}
