use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use serde_json::{Value, json};

use super::{LayerSpan, Timeline, layer_clock, layer_sequence, saved_tracks::TrackKind};
use crate::Document;

#[derive(Serialize)]
pub(crate) struct VideoLane<'a> {
    pub(crate) lane: usize,
    pub(crate) id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<super::clip_labels::ClipLabel>,
    pub(crate) start: u32,
    pub(crate) end: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source_in: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) source_out: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) playback: Option<Value>,
    pub(crate) locked: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) track_locked: bool,
    pub(crate) visible: bool,
}

impl Document {
    /// Projects the current timeline into compact picture and audio lanes without editing it.
    pub fn video_lanes(&self) -> Result<Value, String> {
        let timeline = self.require_timeline()?;
        let (video, audio) = self.assigned_video_lanes(timeline)?;
        let mut value = json!({
            "frames":timeline.frames,"fps":timeline.fps,
            "sample_rate":self.audio.as_ref().map(|audio| audio.sample_rate),
            "video":video,"audio":audio,"label_palette":self.clip_label_palette(),
        });
        if let Some(tracks) = &self.tracks {
            value["tracks"] = tracks.view(self);
        }
        Ok(value)
    }

    pub(super) fn assigned_video_lanes(
        &self,
        timeline: Timeline,
    ) -> Result<(Vec<VideoLane<'_>>, Vec<crate::audio::AudioLane<'_>>), String> {
        let mut video = self.video_lane_items()?;
        let mut audio = self.audio_lane_items(&video, timeline.fps)?;
        if let Some(tracks) = &self.tracks {
            let picture = tracks.membership(TrackKind::Video)?;
            let sound = tracks.membership(TrackKind::Audio)?;
            for item in &mut video {
                item.lane = picture
                    .get(item.id)
                    .ok_or("picture is missing its saved track")?
                    + 1;
            }
            for item in &mut audio {
                item.lane = sound
                    .get(item.id)
                    .ok_or("sound is missing its saved track")?
                    + 1;
            }
            video.sort_by_key(|item| (item.lane, item.start));
            audio.sort_by_key(|item| (item.lane, item.sample_start));
        }
        Ok((video, audio))
    }

    pub(crate) fn video_lane_items(&self) -> Result<Vec<VideoLane<'_>>, String> {
        let mut coverage = Coverage::default();
        let mut video = Vec::new();
        for layer in &self.layers {
            let Some(span) = layer.span else { continue };
            let lane = coverage.assign(span);
            let (source_in, source_out) = if let Some(clock) = layer_clock(layer) {
                let source_in = clock
                    .index_at(span.start)
                    .ok_or_else(|| format!("layer {:?} span is outside its source", layer.id))?;
                let source_last = clock
                    .index_at(span.end - 1)
                    .ok_or_else(|| format!("layer {:?} span is outside its source", layer.id))?;
                (Some(source_in), Some(source_last + 1))
            } else if let Some((start, end)) = self.composition_source_span(layer)? {
                (Some(start), Some(end))
            } else {
                (None, None)
            };
            video.push(VideoLane {
                lane,
                id: &layer.id,
                label: layer.editorial_label,
                start: span.start,
                end: span.end,
                source_in,
                source_out,
                playback: layer_sequence(layer)
                    .map(|sequence| sequence.playback_info(span))
                    .or_else(|| {
                        crate::raster::layer_footage(layer).map(|footage| {
                            Ok(Some(json!({"rate":footage.rate,"reverse":footage.reverse})))
                        })
                    })
                    .transpose()?
                    .flatten(),
                locked: layer.locked,
                track_locked: layer.track_locked,
                visible: layer.visible,
            });
        }
        video.sort_unstable_by_key(|item| (item.lane, item.start));
        Ok(video)
    }

    pub(crate) fn audio_lane_items<'a>(
        &'a self,
        video: &[VideoLane<'a>],
        fps: f64,
    ) -> Result<Vec<crate::audio::AudioLane<'a>>, String> {
        let Some(audio) = &self.audio else {
            return Ok(Vec::new());
        };
        let linked_spans = if self.has_audio_links() {
            video
                .iter()
                .map(|lane| {
                    (
                        lane.id,
                        LayerSpan {
                            start: lane.start,
                            end: lane.end,
                        },
                    )
                })
                .collect()
        } else {
            HashMap::new()
        };
        let mut lanes = audio.video_lanes(fps, &linked_spans)?;
        for lane in &mut lanes {
            lane.has_mix_effects |= self.sound_has_mix(lane.id);
        }
        Ok(lanes)
    }
}

#[derive(Clone, Copy)]
struct Segment {
    end: u32,
    lane: usize,
}

/// At each covered frame, store the highest lane assigned so far.
/// The next lane exceeds every segment it overlaps, so it replaces them.
/// Each insertion removes covered segments and creates at most two new ones,
/// amortizing traversals across all layers.
#[derive(Default)]
pub(super) struct Coverage(BTreeMap<u32, Segment>);

impl Coverage {
    fn assign(&mut self, span: LayerSpan) -> usize {
        self.insert(span, None)
            .expect("automatic coverage can always add a lane")
    }

    pub(super) fn require_lane(&mut self, span: LayerSpan, lane: usize) -> Result<(), ()> {
        self.insert(span, Some(lane)).map(|_| ())
    }

    fn insert(&mut self, span: LayerSpan, requested: Option<usize>) -> Result<usize, ()> {
        let mut lane = 1;
        let mut tail = None;
        if let Some((&start, &prior)) = self.0.range(..span.start).next_back()
            && prior.end > span.start
        {
            lane = prior.lane + 1;
            self.0.insert(
                start,
                Segment {
                    end: span.start,
                    ..prior
                },
            );
            if prior.end > span.end {
                tail = Some(prior);
            }
        }
        while let Some((&start, &prior)) = self.0.range(span.start..span.end).next() {
            self.0.remove(&start);
            lane = lane.max(prior.lane + 1);
            if prior.end > span.end {
                tail = Some(prior);
            }
        }
        if let Some(tail) = tail {
            self.0.insert(span.end, tail);
        }
        if let Some(requested) = requested {
            if requested < lane {
                return Err(());
            }
            lane = requested;
        }
        self.0.insert(
            span.start,
            Segment {
                end: span.end,
                lane,
            },
        );
        Ok(lane)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{audio::WavPlacement, png_render::encode_png, raster::SequencePlacement};

    #[test]
    fn stacks_overlapping_video_in_paint_order_and_reuses_touching_rows() {
        let mut doc = Document::new(10, 6).unwrap();
        assert!(doc.video_lanes().unwrap_err().contains("no timeline"));
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":10})])
            .unwrap();
        for (id, span) in [
            ("untimed", None),
            ("back", Some((0, 4))),
            ("top", Some((2, 7))),
            ("bridge", Some((4, 8))),
            ("touch", Some((8, 10))),
            ("gap", Some((0, 2))),
            ("thin", Some((3, 4))),
        ] {
            let mut edits = vec![json!({
                "op":"create","id":id,"kind":"rectangle","x":0,"y":0,"width":1,"height":1,
            })];
            if let Some((start, end)) = span {
                edits.push(json!({"op":"set_span","id":id,"start":start,"end":end}));
            }
            doc.edit(&edits).unwrap();
        }
        doc.edit(&[json!({"op":"set","id":"top","locked":true,"visible":false})])
            .unwrap();
        let before = doc.inspect();
        let lanes = doc.video_lanes().unwrap();
        assert_eq!(lanes["frames"], 10);
        assert_eq!(lanes["fps"], 24.0);
        assert_eq!(lanes["sample_rate"], Value::Null);
        assert_eq!(lanes["audio"], json!([]));
        assert_eq!(
            lanes["video"],
            json!([
                {"id":"back","lane":1,"start":0,"end":4,"locked":false,"visible":true},
                {"id":"touch","lane":1,"start":8,"end":10,"locked":false,"visible":true},
                {"id":"gap","lane":2,"start":0,"end":2,"locked":false,"visible":true},
                {"id":"top","lane":2,"start":2,"end":7,"locked":true,"visible":false},
                {"id":"thin","lane":3,"start":3,"end":4,"locked":false,"visible":true},
                {"id":"bridge","lane":3,"start":4,"end":8,"locked":false,"visible":true},
            ])
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn projects_linked_and_independent_audio_on_the_same_exact_fractional_clock() {
        let mut doc = Document::new(10, 6).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":30000.0/1001.0,"frames":10})])
            .unwrap();
        let png = encode_png(1, 1, vec![9, 28, 80, 255]).unwrap();
        let frames = (0..4)
            .map(|i| (format!("tile{i}.png"), png.clone()))
            .collect::<Vec<_>>();
        doc.apply_sequence(SequencePlacement::new(&frames, "take", 1, 0.0, 0.0).unwrap())
            .unwrap();
        add_sound(&mut doc, "tie", 3203, 1601);
        add_sound(&mut doc, "paired", 1602, 6407);
        add_sound(&mut doc, "next", 4804, 1602);
        add_sound(&mut doc, "posterity", 17610, 110);
        doc.edit(&[
            json!({"op":"link","id":"take","clip":"paired"}),
            json!({"op":"set_span","id":"take","start":2,"end":5}),
            json!({"op":"set_clip","id":"paired","muted":true,"locked":true}),
            json!({"op":"trim_clip","id":"posterity","start":17617,"end":17720}),
        ])
        .unwrap();
        let before = serde_json::to_vec(&doc).unwrap();
        let lanes = doc.video_lanes().unwrap();
        assert_eq!(
            lanes["video"],
            json!([
                {"id":"take","lane":1,"start":2,"end":5,"source_in":1,"source_out":4,"visible":true,"locked":false},
            ])
        );
        assert_eq!(lanes["sample_rate"], 48_000);
        assert_eq!(
            lanes["audio"],
            json!([
                {"id":"tie","lane":1,"start":2,"end":3,"sample_start":3203,"sample_end":4804,"offset":0,"linked_layer":null,"locked":false,"muted":false},
                {"id":"next","lane":1,"start":3,"end":4,"sample_start":4804,"sample_end":6406,"offset":0,"linked_layer":null,"locked":false,"muted":false},
                {"id":"posterity","lane":1,"start":11,"end":12,"sample_start":17617,"sample_end":17720,"offset":7,"linked_layer":null,"locked":false,"muted":false},
                {"id":"paired","lane":2,"start":2,"end":5,"sample_start":3203,"sample_end":8009,"offset":1601,"linked_layer":"take","locked":true,"muted":true},
            ])
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
    }

    fn add_sound(doc: &mut Document, id: &str, start: u32, frames: u32) {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for value in [16_u32, 0x20001, 48_000, 192_000, 0x100004] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        wav.resize(44 + frames as usize * 4, 0);
        doc.apply_wav(WavPlacement::new(&wav, id, start).unwrap())
            .unwrap();
    }

    #[test]
    fn coverage_agrees_with_naive_overlap_even_when_nested_regions_split_segments() {
        let mut coverage = Coverage::default();
        let mut previous = Vec::<(LayerSpan, usize)>::new();
        let mut rng = 17_u32;
        for _ in 0..1000 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let start = rng % 64;
            let end = start + 1 + ((rng >> 8) % 27);
            let span = LayerSpan { start, end };
            let expected = 1 + previous
                .iter()
                .filter(|(prior, _)| prior.start < end && prior.end > start)
                .map(|(_, lane)| *lane)
                .max()
                .unwrap_or(0);
            assert_eq!(coverage.assign(span), expected);
            previous.push((span, expected));
        }
    }

    #[test]
    fn coverage_discards_distant_history_after_full_replacements() {
        let mut coverage = Coverage::default();
        for start in 0..6000 {
            assert_eq!(
                coverage.assign(LayerSpan {
                    start,
                    end: start + 1
                }),
                1
            );
        }
        for lane in 2..10000 {
            assert_eq!(
                coverage.assign(LayerSpan {
                    start: 0,
                    end: 6000
                }),
                lane
            );
            assert_eq!(coverage.0.len(), 1);
        }
    }

    #[test]
    fn near_integer_ntsc_projection_uses_the_same_boundary_in_either_direction() {
        let fps = 24_000.0 / 1001.0;
        for frame in -54_i64..=54 {
            assert_eq!(
                crate::timeline::frame_sample(frame, 48_000, fps),
                frame as f64 * 2002.0
            );
        }
        assert_ne!(crate::timeline::legacy_frame_sample(1, 48_000, fps), 2002.0);
        assert_eq!(
            crate::timeline::frame_sample(1, 48_000, 30_000.0 / 1001.0).floor(),
            1601.0
        );
        assert_eq!(
            crate::timeline::frame_sample(1, 48_000, 30_000.0 / 1001.0).ceil(),
            1602.0
        );
        assert_ne!(
            crate::timeline::frame_sample(41, 48_000, 29.97),
            crate::timeline::frame_sample(41, 48_000, 30_000.0 / 1001.0)
        );

        let mut doc = Document::new(16, 12).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":fps,"frames":4})])
            .unwrap();
        add_sound(&mut doc, "first", 0, 2002);
        add_sound(&mut doc, "second", 2002, 2002);
        let actual = doc.video_lanes().unwrap();
        for (first, last) in [(0, 0), (1, 1), (2, 2), (0, 3)] {
            let range = doc.video_audio_range(Some(first), Some(last)).unwrap();
            assert_eq!(range.start, first * 2002);
            assert_eq!(range.end, (last + 1) * 2002);
        }
        assert_eq!(actual["audio"][0]["lane"], 1);
        assert_eq!(actual["audio"][0]["end"], 1);
        assert_eq!(actual["audio"][1]["lane"], 1);
        assert_eq!(actual["audio"][1]["start"], 1);
    }
}
