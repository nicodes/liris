use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, timeline::saved_tracks::TrackKind};

use super::{AUDIO_MAX_CLIPS, AUDIO_MAX_END, Clip};

const MAX_DURATION_MS: f64 = 60_000.0;

fn threshold() -> f64 {
    -48.0
}
fn minimum() -> f64 {
    50.0
}
fn before() -> f64 {
    5.0
}
fn after() -> f64 {
    20.0
}

/// Settings for detecting quiet gaps on one audio track.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StripSilenceOptions {
    pub track: String,
    #[serde(default)]
    pub start: Option<u32>,
    #[serde(default)]
    pub end: Option<u32>,
    #[serde(default = "threshold")]
    pub threshold_db: f64,
    #[serde(default = "minimum")]
    pub min_length_ms: f64,
    #[serde(default = "before")]
    pub pad_before_ms: f64,
    #[serde(default = "after")]
    pub pad_after_ms: f64,
}

impl StripSilenceOptions {
    fn samples(&self, sample_rate: u32) -> Result<[u32; 3], String> {
        if !(-144.0..=0.0).contains(&self.threshold_db) {
            return Err("silence threshold must be between -144 and 0 dBFS".into());
        }
        let times = [self.min_length_ms, self.pad_before_ms, self.pad_after_ms];
        if times
            .iter()
            .any(|time| !(0.0..=MAX_DURATION_MS).contains(time))
        {
            return Err("silence duration and padding must be between 0 and 60000 ms".into());
        }
        Ok(times.map(|ms| (ms * f64::from(sample_rate) / 1000.0).round() as u32))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
struct Range {
    start: u32,
    end: u32,
}

impl Range {
    fn intersect(self, other: Self) -> Option<Self> {
        let start = self.start.max(other.start);
        let end = self.end.min(other.end);
        (start < end).then_some(Self { start, end })
    }

    fn len(self) -> u32 {
        self.end - self.start
    }
}

#[derive(Debug, Serialize)]
struct Fragment {
    id: String,
    #[serde(flatten)]
    range: Range,
    offset: u32,
}

#[derive(Debug, Serialize)]
struct ClipChange {
    id: String,
    muted: bool,
    source_offset: u32,
    original: Range,
    removed: Vec<Range>,
    fragments: Vec<Fragment>,
}

#[derive(Debug, Serialize)]
pub struct StripSilencePlan {
    track: String,
    sample_rate: u32,
    selection: Range,
    kept: Vec<Range>,
    clips: Vec<ClipChange>,
    removed_frames: u32,
    saves_tracks: bool,
}

impl StripSilencePlan {
    pub fn changed(&self) -> bool {
        !self.clips.is_empty()
    }
}

struct Detector {
    selection: Range,
    min_gap: u32,
    pad_before: u32,
    pad_after: u32,
    last: Option<Range>,
    kept: Vec<Range>,
}

impl Detector {
    fn audible(&mut self, frame: u32) -> Result<(), String> {
        let Some(last) = &mut self.last else {
            self.last = Some(Range {
                start: frame,
                end: frame + 1,
            });
            return Ok(());
        };
        // Adjacent audible samples are one interval even with a zero minimum.
        let gap = frame - last.end;
        if gap == 0 || gap < self.min_gap {
            last.end = frame + 1;
            return Ok(());
        }
        let complete = *last;
        *last = Range {
            start: frame,
            end: frame + 1,
        };
        self.add_padded(complete)
    }

    fn add_padded(&mut self, range: Range) -> Result<(), String> {
        let padded = Range {
            start: range
                .start
                .saturating_sub(self.pad_before)
                .max(self.selection.start),
            end: (range.end + self.pad_after).min(self.selection.end),
        };
        if let Some(last) = self.kept.last_mut()
            && padded.start <= last.end
        {
            last.end = last.end.max(padded.end);
        } else if self.kept.len() == AUDIO_MAX_CLIPS {
            return Err(format!(
                "strip silence exceeds the {AUDIO_MAX_CLIPS} clip limit"
            ));
        } else {
            self.kept.push(padded);
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<Range>, String> {
        if let Some(range) = self.last {
            self.add_padded(range)?;
        }
        Ok(self.kept)
    }
}

impl Document {
    /// Lists tracks and their clip extents for the silence removal tool.
    pub fn strip_silence_tracks(&self) -> Result<Value, String> {
        let Some(audio) = &self.audio else {
            return Ok(json!({"sample_rate":null,"tracks":[]}));
        };
        let mut tracks = Vec::new();
        for route in self.audio_mix_routes()? {
            let mut start = u32::MAX;
            let mut end = 0;
            for id in route.members {
                let clip = &audio.clips[audio.clip_index(id)?];
                start = start.min(clip.start);
                end = end.max(clip.end());
            }
            if start < end {
                tracks.push(json!({"id":route.id,"name":route.name,"start":start,"end":end,"locked":route.locked}));
            }
        }
        Ok(json!({"sample_rate":audio.sample_rate,"tracks":tracks}))
    }

    /// Preview retained track intervals and exact resulting clip fragments.
    pub fn preview_strip_silence(
        &self,
        options: &StripSilenceOptions,
    ) -> Result<StripSilencePlan, String> {
        let audio = self.audio.as_ref().ok_or("document has no audio session")?;
        let [min_gap, pad_before, pad_after] = options.samples(audio.sample_rate)?;
        let route = self
            .audio_mix_routes()?
            .into_iter()
            .find(|route| route.id == options.track)
            .ok_or_else(|| format!("unknown audio track {:?}", options.track))?;
        if route.locked {
            return Err(format!("audio track {:?} is locked", route.id));
        }
        let mut clips = route
            .members
            .into_iter()
            .map(|id| audio.clip_index(id).map(|index| &audio.clips[index]))
            .collect::<Result<Vec<_>, _>>()?;
        clips.sort_by_key(|clip| clip.start);
        let first = clips
            .first()
            .ok_or("the selected audio track has no clips")?;
        let last = clips.last().expect("an audio track with clips");
        let selection = match (options.start, options.end) {
            (None, None) => Range {
                start: first.start,
                end: last.end(),
            },
            (Some(start), Some(end)) if start < end && end <= AUDIO_MAX_END => Range { start, end },
            _ => {
                return Err(
                    "strip silence needs both sample boundaries, with start before end".into(),
                );
            }
        };
        let cutoff = 10_f64.powf(options.threshold_db / 20.0);
        let mut detector = Detector {
            selection,
            min_gap,
            pad_before,
            pad_after,
            last: None,
            kept: Vec::new(),
        };
        for &clip in &clips {
            let region = Range {
                start: clip.start,
                end: clip.end(),
            };
            let Some(active) = region.intersect(selection) else {
                continue;
            };
            if clip.muted {
                continue;
            }
            let wave = self
                .audio_assets
                .0
                .get(&clip.asset)
                .ok_or("missing audio source")?;
            let start = clip.offset + active.start - clip.start;
            let gain = 10_f64.powf(clip.effective_gain_db() / 20.0);
            let depth = wave.format.depth;
            let decode = depth.decoder();
            for (index, samples) in wave
                .samples(start, active.len())
                .chunks_exact(wave.format.stride())
                .enumerate()
            {
                let frame = active.start + index as u32;
                let gain = gain * clip.envelope(frame);
                if samples
                    .chunks_exact(depth.sample_bytes())
                    .any(|sample| decode(sample).abs() * gain > cutoff)
                {
                    detector.audible(frame)?;
                }
            }
        }
        let kept = detector.finish()?;
        let mut used: HashSet<_> = audio.clips.iter().map(|clip| clip.id.clone()).collect();
        let mut changes = Vec::new();
        let mut removed_frames = 0;
        let mut final_count = audio.clips.len();
        for clip in clips {
            let Some(change) = clip_change(clip, selection, &kept, &mut used)? else {
                continue;
            };
            removed_frames += change.removed.iter().map(|range| range.len()).sum::<u32>();
            final_count = final_count - 1 + change.fragments.len();
            changes.push(change);
        }
        if final_count > AUDIO_MAX_CLIPS {
            return Err(format!(
                "strip silence exceeds the {AUDIO_MAX_CLIPS} clip limit"
            ));
        }
        Ok(StripSilencePlan {
            track: options.track.clone(),
            sample_rate: audio.sample_rate,
            selection,
            kept,
            saves_tracks: !changes.is_empty() && self.tracks.is_none(),
            clips: changes,
            removed_frames,
        })
    }

    pub(crate) fn apply_strip_silence(&mut self, plan: StripSilencePlan) -> Result<(), String> {
        if plan.saves_tracks {
            self.save_audio_tracks()?;
        }
        let changes: HashMap<_, _> = plan
            .clips
            .into_iter()
            .map(|change| (change.id, change.fragments))
            .collect();
        let mut inherit = Vec::new();
        let audio = self.audio_mut()?;
        let mut revised = Vec::with_capacity(audio.clips.len());
        for clip in std::mem::take(&mut audio.clips) {
            let Some(fragments) = changes.get(&clip.id) else {
                revised.push(clip);
                continue;
            };
            for fragment in fragments {
                let mut item = clip.clone();
                item.id.clone_from(&fragment.id);
                item.start = fragment.range.start;
                item.length = fragment.range.len();
                item.offset = fragment.offset;
                if fragment.range.start != clip.start {
                    item.fade_in = None;
                }
                if fragment.range.end != clip.end() {
                    item.fade_out = None;
                }
                if item.id != clip.id {
                    inherit.push((clip.id.clone(), item.id.clone()));
                }
                revised.push(item);
            }
        }
        audio.clips = revised;
        for (prior, next) in inherit {
            self.inherit_saved_track(TrackKind::Audio, &prior, &next);
        }
        self.reconcile_saved_tracks()?;
        self.audio_assets = self.audio_assets.referenced_by(self.audio.as_ref())?;
        self.validate()
    }
}

fn clip_change(
    clip: &Clip,
    selection: Range,
    kept: &[Range],
    used: &mut HashSet<String>,
) -> Result<Option<ClipChange>, String> {
    let original = Range {
        start: clip.start,
        end: clip.end(),
    };
    let Some(active) = original.intersect(selection) else {
        return Ok(None);
    };
    let interior: Vec<_> = kept
        .iter()
        .filter_map(|range| range.intersect(active))
        .collect();
    let mut removed = Vec::new();
    let mut cursor = active.start;
    for &range in &interior {
        if cursor < range.start {
            removed.push(Range {
                start: cursor,
                end: range.start,
            });
        }
        cursor = range.end;
    }
    if cursor < active.end {
        removed.push(Range {
            start: cursor,
            end: active.end,
        });
    }
    if removed.is_empty() {
        return Ok(None);
    }

    clip.require_unlocked()?;
    clip.require_unlinked()?;
    let left = (original.start < active.start).then_some(Range {
        start: original.start,
        end: active.start,
    });
    let right = (active.end < original.end).then_some(Range {
        start: active.end,
        end: original.end,
    });
    let mut fragments = Vec::with_capacity(interior.len() + 2);
    let mut serial = 2;
    for range in left.into_iter().chain(interior).chain(right) {
        validate_fades(clip, range)?;
        let id = if fragments.is_empty() {
            clip.id.clone()
        } else {
            loop {
                let id = format!("{}-strip-{serial}", clip.id);
                serial += 1;
                if used.insert(id.clone()) {
                    break id;
                }
            }
        };
        fragments.push(Fragment {
            id,
            range,
            offset: clip.offset + range.start - clip.start,
        });
    }
    Ok(Some(ClipChange {
        id: clip.id.clone(),
        muted: clip.muted,
        source_offset: clip.offset,
        original,
        removed,
        fragments,
    }))
}

fn validate_fades(clip: &Clip, range: Range) -> Result<(), String> {
    clip.require_whole_fades("Strip silence")?;
    let cuts_in = clip.fade_in.is_some_and(|fade| {
        let fade_end = clip.start + fade.length;
        range.start < fade_end && (range.start != clip.start || range.end < fade_end)
    });
    let cuts_out = clip.fade_out.is_some_and(|fade| {
        let fade_start = clip.end() - fade.length;
        range.end > fade_start && (range.end != clip.end() || range.start > fade_start)
    });
    if cuts_in || cuts_out {
        return Err(format!(
            "strip silence would change retained fade samples on clip {:?}; increase padding or adjust the fade",
            clip.id
        ));
    }
    Ok(())
}
