use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

use serde::Serialize;

use super::{Audio, WavDepth};
use crate::timeline::{LayerSpan, frame_sample};

#[derive(Serialize)]
pub(crate) struct AudioLane<'a> {
    pub(crate) lane: usize,
    pub(crate) id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<crate::timeline::clip_labels::ClipLabel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<&'a str>,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) sample_start: u32,
    pub(crate) sample_end: u32,
    pub(crate) offset: u32,
    pub(crate) linked_layer: Option<&'a str>,
    pub(crate) locked: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) track_locked: bool,
    pub(crate) muted: bool,
    #[serde(skip)]
    pub(crate) asset: &'a str,
    #[serde(skip)]
    pub(crate) source_frames: u32,
    #[serde(skip)]
    pub(crate) channels: u16,
    #[serde(skip)]
    pub(crate) bit_depth: WavDepth,
    #[serde(skip)]
    pub(crate) has_mix_effects: bool,
    #[serde(skip)]
    pub(crate) has_fade_fragments: bool,
}

impl Audio {
    pub(crate) fn video_lanes(
        &self,
        fps: f64,
        linked_spans: &HashMap<&str, LayerSpan>,
    ) -> Result<Vec<AudioLane<'_>>, String> {
        let clock = Clock {
            fps,
            rate: self.sample_rate,
        };
        let mut items = Vec::with_capacity(self.clips.len());
        for clip in &self.clips {
            let link = clip.linked_layer.as_deref();
            let (start, end) = if let Some(layer) = link {
                let span = linked_spans.get(layer).ok_or_else(|| {
                    format!(
                        "audio clip {:?} links to a missing timed layer {layer:?}",
                        clip.id
                    )
                })?;
                (span.start, span.end)
            } else {
                (clock.floor_frame(clip.start), clock.ceil_frame(clip.end()))
            };
            items.push(AudioLane {
                lane: 0,
                id: &clip.id,
                label: clip.editorial_label,
                name: clip.name.as_deref(),
                start,
                end,
                sample_start: clip.start,
                sample_end: clip.end(),
                offset: clip.offset,
                linked_layer: link,
                locked: clip.locked,
                track_locked: clip.track_locked,
                muted: clip.muted,
                asset: &clip.asset,
                source_frames: clip.source_frames,
                channels: clip.channels,
                bit_depth: clip.bit_depth,
                has_fade_fragments: clip.has_fade_fragments(),
                has_mix_effects: clip.effective_gain_db() != 0.0
                    || clip.fade_in.is_some()
                    || clip.fade_out.is_some(),
            });
        }

        // Stable start ordering retains document order when clips start together.
        items.sort_by_key(|item| item.start);
        let mut active = BinaryHeap::<Reverse<(u32, usize)>>::new();
        let mut free = BinaryHeap::<Reverse<usize>>::new();
        let mut next = 1;
        for item in &mut items {
            while let Some(&Reverse((end, lane))) = active.peek() {
                if end > item.start {
                    break;
                }
                active.pop();
                free.push(Reverse(lane));
            }
            item.lane = if let Some(Reverse(lane)) = free.pop() {
                lane
            } else {
                let lane = next;
                next += 1;
                lane
            };
            active.push(Reverse((item.end, item.lane)));
        }
        items.sort_unstable_by_key(|item| (item.lane, item.start));
        Ok(items)
    }
}

struct Clock {
    fps: f64,
    rate: u32,
}

impl Clock {
    fn boundary(&self, frame: u32) -> u32 {
        frame_sample(i64::from(frame), self.rate, self.fps).floor() as u32
    }

    fn floor_frame(&self, sample: u32) -> u32 {
        let estimate = (f64::from(sample) * self.fps / f64::from(self.rate)).floor() as u32;
        // A floor-projected frame boundary can fall just before that same frame
        // in the inverse calculation. Check the shared forward boundary.
        if self.boundary(estimate + 1) <= sample {
            estimate + 1
        } else {
            estimate
        }
    }

    fn ceil_frame(&self, sample: u32) -> u32 {
        let floor = self.floor_frame(sample);
        floor + u32::from(self.boundary(floor) < sample)
    }
}
