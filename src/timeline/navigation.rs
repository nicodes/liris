use std::collections::HashSet;

use serde::Serialize;

use super::{Timeline, saved_tracks::TrackKind};
use crate::Document;

/// A read-only request against one timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum VideoSeekTarget {
    Start,
    End,
    Frame(u32),
    Step(i32),
    PreviousEdit,
    NextEdit,
    PreviousEditAll,
    NextEditAll,
    ClipStart,
    ClipEnd,
}

#[derive(Debug)]
pub struct VideoSeekOptions {
    pub from: u32,
    pub target: VideoSeekTarget,
    pub tracks: Vec<String>,
    pub clips: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct VideoSeekResult {
    pub from: u32,
    pub target: VideoSeekTarget,
    pub frame: u32,
    pub preview_frame: u32,
    pub frames: u32,
    pub fps: f64,
    pub tracks: Vec<String>,
    pub matches: Vec<VideoSeekMatch>,
}

#[derive(Debug, Serialize)]
pub struct VideoSeekMatch {
    pub id: String,
    pub kind: &'static str,
    pub track: String,
    pub edge: &'static str,
    pub start: u32,
    pub end: u32,
}

struct Clip<'a> {
    id: &'a str,
    kind: &'static str,
    track: &'a str,
    start: u32,
    end: u32,
}

impl Clip<'_> {
    fn boundary(&self, edge: &'static str) -> VideoSeekMatch {
        VideoSeekMatch {
            id: self.id.into(),
            kind: self.kind,
            track: self.track.into(),
            edge,
            start: self.start,
            end: self.end,
        }
    }
}

impl Document {
    /// Resolves a playhead boundary without changing the project or its selection.
    pub fn video_seek(&self, options: &VideoSeekOptions) -> Result<VideoSeekResult, String> {
        use VideoSeekTarget::*;
        let timeline = self.require_timeline()?;
        let VideoSeekOptions {
            from,
            target,
            tracks,
            clips,
        } = options;
        if *from > timeline.frames {
            return Err(format!(
                "Source position must be between 0 and {}",
                timeline.frames
            ));
        }
        if !tracks.is_empty() && !matches!(target, PreviousEdit | NextEdit) {
            return Err("Track targeting requires previous-edit or next-edit".into());
        }
        if !clips.is_empty() && !matches!(target, ClipStart | ClipEnd) {
            return Err("Clip targeting requires clip-start or clip-end".into());
        }
        let mut result = VideoSeekResult {
            from: *from,
            target: *target,
            frame: *from,
            preview_frame: *from,
            frames: timeline.frames,
            fps: timeline.fps,
            tracks: Vec::new(),
            matches: Vec::new(),
        };
        result.frame = match target {
            Start => 0,
            End => timeline.frames,
            Frame(frame) if *frame <= timeline.frames => *frame,
            Frame(_) => {
                return Err(format!(
                    "Target position must be between 0 and {}",
                    timeline.frames
                ));
            }
            Step(delta) => from.saturating_add_signed(*delta).min(timeline.frames),
            PreviousEdit | NextEdit | PreviousEditAll | NextEditAll | ClipStart | ClipEnd => {
                self.seek_edits(timeline, options, &mut result)?;
                result.frame
            }
        };
        result.preview_frame = result.frame.min(timeline.frames - 1);
        Ok(result)
    }

    fn seek_edits(
        &self,
        timeline: Timeline,
        options: &VideoSeekOptions,
        result: &mut VideoSeekResult,
    ) -> Result<(), String> {
        use VideoSeekTarget::*;
        let (video, audio) = self.assigned_video_lanes(timeline)?;
        let ids = |kind, lanes: usize, prefix| match &self.tracks {
            Some(saved) => saved.ids(kind).map(str::to_owned).collect::<Vec<_>>(),
            None => (1..=lanes).map(|lane| format!("{prefix}-{lane}")).collect(),
        };
        let picture = ids(
            TrackKind::Video,
            video.iter().map(|clip| clip.lane).max().unwrap_or(0),
            "video",
        );
        let sound = ids(
            TrackKind::Audio,
            audio.iter().map(|clip| clip.lane).max().unwrap_or(0),
            "audio",
        );
        let range = |id, kind, track, start, end: u32| Clip {
            id,
            kind,
            track,
            start,
            end: end.min(timeline.frames),
        };
        let clips = video
            .iter()
            .map(|clip| {
                range(
                    clip.id,
                    "video",
                    picture[clip.lane - 1].as_str(),
                    clip.start,
                    clip.end,
                )
            })
            .chain(audio.iter().map(|clip| {
                range(
                    clip.id,
                    "audio",
                    sound[clip.lane - 1].as_str(),
                    clip.start,
                    clip.end,
                )
            }))
            .filter(|clip| clip.start < clip.end)
            .collect::<Vec<_>>();

        if matches!(options.target, ClipStart | ClipEnd) {
            let selected = if options.clips.is_empty() {
                vec![format!(
                    "video:{}",
                    self.selection
                        .as_deref()
                        .ok_or("Select a timed clip or specify its ID")?
                )]
            } else {
                options.clips.clone()
            };
            let mut resolved = Vec::new();
            let mut seen = HashSet::new();
            for id in &selected {
                let (kind, key) = id.split_once(':').unwrap_or(("", id));
                let mut candidates = clips
                    .iter()
                    .filter(|clip| clip.id == key && (kind.is_empty() || kind == clip.kind));
                let clip = candidates
                    .next()
                    .ok_or_else(|| format!("Unknown timed clip {id:?}"))?;
                if candidates.next().is_some() {
                    return Err(format!(
                        "Clip {id:?} is ambiguous; specify video:ID or audio:ID"
                    ));
                }
                if seen.insert((clip.kind, clip.id)) {
                    resolved.push(clip);
                }
            }
            let start = options.target == ClipStart;
            let frame = |clip: &&Clip<'_>| if start { clip.start } else { clip.end - 1 };
            result.frame = if start {
                resolved.iter().map(frame).min()
            } else {
                resolved.iter().map(frame).max()
            }
            .expect("selection contains a resolved clip");
            result.matches = resolved
                .iter()
                .filter(|clip| frame(clip) == result.frame)
                .map(|clip| clip.boundary(if start { "start" } else { "end" }))
                .collect();
            return Ok(());
        }

        let available = picture
            .iter()
            .chain(&sound)
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let targeted = options
            .tracks
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        if targeted.len() != options.tracks.len() {
            return Err("Specify each navigation track once".into());
        }
        if let Some(track) = options
            .tracks
            .iter()
            .find(|track| !available.contains(track.as_str()))
        {
            return Err(format!("Unknown navigation track {track:?}"));
        }
        let includes = |track| targeted.is_empty() || targeted.contains(track);
        result.tracks = picture
            .iter()
            .chain(&sound)
            .filter(|id| includes(id.as_str()))
            .cloned()
            .collect();
        let next = matches!(options.target, NextEdit | NextEditAll);
        let mut nearest = None;
        for clip in clips.iter().filter(|clip| includes(clip.track)) {
            for (edge, frame) in [("start", clip.start), ("end", clip.end)] {
                let directional = if next {
                    frame > options.from
                } else {
                    frame < options.from
                };
                if !directional {
                    continue;
                }
                if nearest.is_none_or(|old| if next { frame < old } else { frame > old }) {
                    nearest = Some(frame);
                    result.matches.clear();
                }
                if nearest == Some(frame) {
                    result.matches.push(clip.boundary(edge));
                }
            }
        }
        if let Some(frame) = nearest {
            result.frame = frame;
        }
        Ok(())
    }
}
