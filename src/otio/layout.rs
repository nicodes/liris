use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use super::{
    MAX_OTIO_CLIPS, OTIO_JPEG_QUALITY,
    time::{Clock, Moment},
};
use crate::{Document, Layer, animation_export::frame_rate, audio::AudioLane, timeline::Timeline};

pub(super) struct Layout<'a> {
    pub(super) timeline: Value,
    pub(super) video_sources: Vec<&'a Layer>,
    pub(super) audio_sources: Vec<&'a [u8]>,
}

impl<'a> Layout<'a> {
    pub(super) fn new(document: &'a Document, timeline: Timeline) -> Result<Self, String> {
        let (width, height) = viewport(document)?;
        if !document.groups.is_empty() {
            return Err("OTIO cannot preserve picture groups or clipping".into());
        }
        if document.layers.is_empty() {
            return Err("OTIO requires at least one timed image sequence".into());
        }
        let layers = document
            .layers
            .iter()
            .map(|layer| (layer.id.as_str(), layer))
            .collect::<HashMap<_, _>>();
        for layer in &document.layers {
            check_layer(layer, (width, height))?;
        }
        let video = document.video_lane_items()?;
        let audio = document.audio_lane_items(&video, timeline.fps)?;
        if video.len() + audio.len() > MAX_OTIO_CLIPS {
            return Err(format!("OTIO exceeds {MAX_OTIO_CLIPS} timeline clips"));
        }
        let rate = document.audio.as_ref().map(|audio| audio.sample_rate);
        let (num, den) = frame_rate(timeline.fps);
        let clock = Clock {
            fps: f64::from(num) / f64::from(den),
            num,
            den,
            samples: rate.unwrap_or(48_000),
        };
        let mut layout = Self {
            timeline: Value::Null,
            video_sources: Vec::new(),
            audio_sources: Vec::new(),
        };
        let linked = audio
            .iter()
            .filter_map(|item| item.linked_layer.map(|layer| (layer, item.id)))
            .enumerate()
            .map(|(index, (layer, clip))| (layer, (index + 1, clip)))
            .collect::<HashMap<_, _>>();
        let video_by_id = video
            .iter()
            .map(|item| (item.id, item))
            .collect::<HashMap<_, _>>();
        let mut video_sources = HashMap::<&[String], usize>::new();
        let mut tracks = BTreeMap::<usize, Track>::new();
        for item in &video {
            let layer = layers[item.id];
            let raster = layer.raster.as_ref().expect("validated OTIO layer");
            let frames = &raster
                .sequence
                .as_ref()
                .expect("validated OTIO sequence")
                .frames;
            let source = *video_sources.entry(frames.as_slice()).or_insert_with(|| {
                let index = layout.video_sources.len();
                layout.video_sources.push(layer);
                index
            });
            let source_in = item.source_in.expect("validated OTIO sequence input");
            let source_out = item.source_out.expect("validated OTIO sequence output");
            let (linked_audio, pair) = linked
                .get(item.id)
                .map_or((None, None), |&(pair, id)| (Some(id), Some(pair)));
            let metadata = clip_metadata(
                json!({
                    "id":item.id, "lane":item.lane, "start":item.start,"end":item.end,
                    "source_in":source_in,"source_out":source_out,"source_frames":frames.len(),
                    "width":raster.width,"height":raster.height,"locked":item.locked,
                    "linked_audio":linked_audio,
                }),
                pair,
            );
            let clip = clip(
                layer.name.as_deref().unwrap_or(item.id),
                video_path(source),
                clock.range(Moment::Frame(0), Moment::Frame(frames.len() as u32)),
                clock.range(
                    Moment::Frame(source_in),
                    Moment::Frame(source_out - source_in),
                ),
                metadata,
            );
            tracks.entry(item.lane).or_default().append(
                clock,
                Moment::Frame(item.start),
                Moment::Frame(item.end),
                clip,
            )?;
        }
        let mut children = Vec::new();
        for (lane, track) in tracks {
            children.push(track.finish(clock, timeline.frames, "Video", lane, 0)?);
        }

        let mut audio_sources = HashMap::<&str, usize>::new();
        let mut audio_tracks = BTreeMap::<usize, Vec<Track>>::new();
        for item in &audio {
            if item.muted || item.has_mix_effects {
                return Err(format!(
                    "OTIO cannot preserve mute, gain or fades on audio clip {:?}",
                    item.id
                ));
            }
            let source = if let Some(&index) = audio_sources.get(item.asset) {
                index
            } else {
                let index = layout.audio_sources.len();
                let wav = document
                    .asset_wav(item.asset)
                    .ok_or("missing OTIO WAV source")?;
                layout.audio_sources.push(wav);
                audio_sources.insert(item.asset, index);
                index
            };
            let link = item.linked_layer;
            let pair = link.map(|id| linked[id].0);
            let (placement, available, source_range) = if let Some(id) = link {
                let picture = video_by_id[id];
                let source_in = picture.source_in.expect("validated paired sequence");
                let source_frames = layers[id]
                    .raster
                    .as_ref()
                    .and_then(|raster| raster.sequence.as_ref())
                    .expect("validated paired source")
                    .frames
                    .len() as u32;
                (
                    (Moment::Frame(item.start), Moment::Frame(item.end)),
                    clock.range(Moment::Frame(0), Moment::Frame(source_frames)),
                    clock.range(
                        Moment::Frame(source_in),
                        Moment::Frame(item.end - item.start),
                    ),
                )
            } else {
                if u64::from(item.sample_end) > clock.frame_boundary(timeline.frames) {
                    return Err(format!(
                        "OTIO audio clip {:?} extends outside the timeline",
                        item.id
                    ));
                }
                independent_ranges(item, clock)
            };
            let metadata = clip_metadata(
                json!({
                    "id":item.id,"lane":item.lane,"locked":item.locked,"linked_layer":link,
                    "sample_start":item.sample_start,"sample_end":item.sample_end,"offset":item.offset,
                    "source_frames":item.source_frames,"sample_rate":clock.samples,
                    "channels":item.channels,"bit_depth":item.bit_depth.as_str(),
                }),
                pair,
            );
            let clip = clip(
                item.id,
                audio_path(source),
                available,
                source_range,
                metadata,
            );
            let tracks = audio_tracks.entry(item.lane).or_default();
            let start = clock.ticks(placement.0);
            let index = tracks
                .iter()
                .position(|track| clock.ticks(track.cursor) <= start)
                .unwrap_or_else(|| {
                    tracks.push(Track::default());
                    tracks.len() - 1
                });
            tracks[index].append(clock, placement.0, placement.1, clip)?;
        }
        for (lane, tracks) in audio_tracks {
            for (index, track) in tracks.into_iter().enumerate() {
                children.push(track.finish(clock, timeline.frames, "Audio", lane, index)?);
            }
        }

        layout.timeline = json!({
            "OTIO_SCHEMA":"Timeline.1",
            "name":"Liris Timeline",
            "global_start_time":clock.rational(Moment::Frame(0)),
            "metadata":{
                "liris":{"version":1,"width":width,"height":height,"frames":timeline.frames,"fps":timeline.fps,
                    "sample_rate":rate,"full_sources":true,"jpeg_quality":OTIO_JPEG_QUALITY},
                "filmcraft":{"settings":{"width":width,"height":height,"sample_rate":clock.samples,
                    "frame_rate":{"num":num,"den":den}}},
            },
            "tracks":{"OTIO_SCHEMA":"Stack.1","name":"Tracks","metadata":{},"source_range":null,
                "effects":[],"markers":[],"children":children},
        });
        Ok(layout)
    }
}

fn independent_ranges(item: &AudioLane<'_>, clock: Clock) -> ((Moment, Moment), Value, Value) {
    let length = item.sample_end - item.sample_start;
    let frame_range = match (
        clock.exact_frame(item.sample_start),
        clock.exact_frame(item.sample_end),
        clock.exact_frame(item.offset),
        clock.exact_frame(item.offset + length),
    ) {
        (Some(start), Some(end), Some(source), Some(source_end))
            if end - start == source_end - source =>
        {
            Some((start, end, source))
        }
        _ => None,
    };
    if let Some((start, end, source)) = frame_range {
        let available = clock.exact_frame(item.source_frames).map_or(
            clock.range(Moment::Sample(0), Moment::Sample(item.source_frames)),
            |frames| clock.range(Moment::Frame(0), Moment::Frame(frames)),
        );
        (
            (Moment::Frame(start), Moment::Frame(end)),
            available,
            clock.range(Moment::Frame(source), Moment::Frame(end - start)),
        )
    } else {
        (
            (
                Moment::Sample(item.sample_start),
                Moment::Sample(item.sample_end),
            ),
            clock.range(Moment::Sample(0), Moment::Sample(item.source_frames)),
            clock.range(Moment::Sample(item.offset), Moment::Sample(length)),
        )
    }
}

fn viewport(document: &Document) -> Result<(u32, u32), String> {
    let artboards = document.artboards();
    let board = &artboards[0];
    if document.width.fract() != 0.0 || document.height.fract() != 0.0 {
        return Err("OTIO requires integer timeline dimensions".into());
    }
    if board.x != 0.0
        || board.y != 0.0
        || board.width != document.width
        || board.height != document.height
    {
        return Err("OTIO cannot preserve a cropped or offset default artboard".into());
    }
    Ok((document.width as u32, document.height as u32))
}

fn check_layer(layer: &Layer, viewport: (u32, u32)) -> Result<(), String> {
    let raster = layer
        .raster
        .as_ref()
        .filter(|raster| raster.sequence.is_some() && layer.span.is_some())
        .ok_or_else(|| format!("OTIO layer {:?} must be a timed image sequence", layer.id))?;
    if (raster.width, raster.height) != viewport {
        return Err(format!(
            "OTIO layer {:?} must match the project viewport dimensions",
            layer.id
        ));
    }
    if layer.transform.is_some()
        || layer.x != 0.0
        || layer.y != 0.0
        || layer.width != f64::from(raster.width)
        || layer.height != f64::from(raster.height)
    {
        return Err(format!(
            "OTIO layer {:?} must be at the origin and native size without transforms",
            layer.id
        ));
    }
    if !layer.keyframes.is_empty()
        || !layer.visible
        || layer.opacity != 1.0
        || !layer.blend.is_normal()
    {
        return Err(format!(
            "OTIO cannot preserve animation, visibility, opacity or blending on layer {:?}",
            layer.id
        ));
    }
    Ok(())
}

fn clip_metadata(liris: Value, pair: Option<usize>) -> Value {
    let mut metadata = json!({"liris":liris});
    if let Some(pair) = pair {
        metadata["filmcraft"] = json!({"link":pair});
    }
    metadata
}

fn clip(name: &str, target: String, available: Value, range: Value, metadata: Value) -> Value {
    json!({"OTIO_SCHEMA":"Clip.2","name":name,"metadata":metadata,"source_range":range,
        "effects":[],"markers":[],"enabled":true,"active_media_reference_key":"DEFAULT_MEDIA",
        "media_references":{"DEFAULT_MEDIA":{"OTIO_SCHEMA":"ExternalReference.1",
            "name":"","target_url":target,"available_range":available,"metadata":{}}}})
}

pub(super) fn video_path(index: usize) -> String {
    format!("media/clip-{}.mov", index + 1)
}
pub(super) fn audio_path(index: usize) -> String {
    format!("media/audio-{}.wav", index + 1)
}

struct Track {
    cursor: Moment,
    children: Vec<Value>,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            cursor: Moment::Frame(0),
            children: Vec::new(),
        }
    }
}

impl Track {
    fn append(
        &mut self,
        clock: Clock,
        start: Moment,
        end: Moment,
        clip: Value,
    ) -> Result<(), String> {
        if let Some(gap) = clock.gap(self.cursor, start)? {
            self.children.push(gap);
        }
        self.children.push(clip);
        self.cursor = end;
        Ok(())
    }

    fn finish(
        mut self,
        clock: Clock,
        frames: u32,
        kind: &str,
        lane: usize,
        subtrack: usize,
    ) -> Result<Value, String> {
        if let Some(gap) = clock.gap(self.cursor, Moment::Frame(frames))? {
            self.children.push(gap);
        }
        let name = if subtrack == 0 {
            format!("{kind} {lane}")
        } else {
            format!("{kind} {lane}.{}", subtrack + 1)
        };
        Ok(json!({"OTIO_SCHEMA":"Track.1","name":name,"kind":kind,
            "metadata":{"liris":{"lane":lane,"subtrack":subtrack+1}},"source_range":null,
            "effects":[],"markers":[],"children":self.children}))
    }
}
