use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

use crate::{Document, audio::mixer::Route, groups::Hierarchy, present, valid_layer_id};

use super::{LayerSpan, lanes::Coverage};

pub const VIDEO_MAX_TRACKS_PER_KIND: usize = 128;
pub const VIDEO_TRACK_MAX_NAME_CHARS: usize = 80;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TrackKind {
    Video,
    Audio,
}

impl TrackKind {
    fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Audio => "Audio",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedTrack {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    locked: bool,
    #[serde(default = "follows_ripple", skip_serializing_if = "is_true")]
    sync_lock: bool,
    #[serde(default = "follows_ripple", skip_serializing_if = "is_true")]
    enabled: bool,
    #[serde(deserialize_with = "deserialize_members")]
    members: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SavedTracks {
    #[serde(deserialize_with = "deserialize_tracks")]
    video: Vec<SavedTrack>,
    #[serde(deserialize_with = "deserialize_tracks")]
    audio: Vec<SavedTrack>,
}

fn follows_ripple() -> bool {
    true
}
fn is_true(value: &bool) -> bool {
    *value
}

fn deserialize_tracks<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SavedTrack>, D::Error> {
    bounded_list::<D, SavedTrack, VIDEO_MAX_TRACKS_PER_KIND>(deserializer)
}

fn deserialize_members<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    // Every timed picture occupies at least one distinct frame on its track.
    bounded_list::<D, String, { super::MAX_TIMELINE_FRAMES as usize }>(deserializer)
}

fn bounded_list<'de, D: Deserializer<'de>, T: Deserialize<'de>, const MAX: usize>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    struct Bounded<T, const MAX: usize>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>, const MAX: usize> de::Visitor<'de> for Bounded<T, MAX> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "a saved track list with at most {MAX} entries")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut list = Vec::new();
            while list.len() < MAX {
                match seq.next_element()? {
                    Some(item) => list.push(item),
                    None => return Ok(list),
                }
            }
            if seq.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("saved track list exceeds its limit"));
            }
            Ok(list)
        }
    }
    deserializer.deserialize_seq(Bounded::<T, MAX>(std::marker::PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddTrack {
    id: String,
    kind: TrackKind,
    name: String,
    #[serde(default, deserialize_with = "present")]
    position: Option<usize>,
    #[serde(default)]
    locked: bool,
    #[serde(default = "follows_ripple")]
    sync_lock: bool,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetTrack {
    id: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    position: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    locked: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    sync_lock: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    mute: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    solo: Option<bool>,
}

impl SetTrack {
    pub(crate) fn changes_output(&self) -> bool {
        self.enabled.is_some() || self.mute.is_some() || self.solo.is_some()
    }
}

fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.chars().count() > VIDEO_TRACK_MAX_NAME_CHARS
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "track name must contain 1 to {VIDEO_TRACK_MAX_NAME_CHARS} printable characters"
        ));
    }
    Ok(())
}

fn check_position(requested: usize, count: usize) -> Result<usize, String> {
    if (1..=count).contains(&requested) {
        Ok(requested - 1)
    } else {
        Err(format!("track position must be between 1 and {count}"))
    }
}

impl SavedTracks {
    pub(super) fn ids(&self, kind: TrackKind) -> impl Iterator<Item = &str> {
        self.tracks(kind).iter().map(|track| track.id.as_str())
    }

    fn tracks(&self, kind: TrackKind) -> &[SavedTrack] {
        match kind {
            TrackKind::Video => &self.video,
            TrackKind::Audio => &self.audio,
        }
    }

    fn tracks_mut(&mut self, kind: TrackKind) -> &mut Vec<SavedTrack> {
        match kind {
            TrackKind::Video => &mut self.video,
            TrackKind::Audio => &mut self.audio,
        }
    }

    fn position(&self, id: &str) -> Option<(TrackKind, usize)> {
        [TrackKind::Video, TrackKind::Audio]
            .into_iter()
            .find_map(|kind| {
                self.tracks(kind)
                    .iter()
                    .position(|track| track.id == id)
                    .map(|i| (kind, i))
            })
    }

    fn locate_clip(&self, kind: TrackKind, id: &str) -> Option<usize> {
        self.tracks(kind)
            .iter()
            .position(|track| track.members.iter().any(|member| member == id))
    }

    pub(crate) fn membership(&self, kind: TrackKind) -> Result<HashMap<&str, usize>, String> {
        let mut membership = HashMap::new();
        for (index, track) in self.tracks(kind).iter().enumerate() {
            for member in &track.members {
                if membership.insert(member.as_str(), index).is_some() {
                    return Err(format!(
                        "duplicate saved track membership for clip {member:?}"
                    ));
                }
            }
        }
        Ok(membership)
    }

    pub(crate) fn view(&self, document: &Document) -> Value {
        let view = |kind| {
            self.tracks(kind)
                .iter()
                .map(|track| {
                    let mut row = json!({"id":track.id,"name":track.name,"locked":track.locked,"sync_lock":track.sync_lock});
                    match kind {
                        TrackKind::Video => row["enabled"] = json!(track.enabled),
                        TrackKind::Audio => {
                            let (mute, solo, solo_safe) = document.audio_track_output(&track.id);
                            row["solo_safe"] = json!(solo_safe);
                            row["mute"] = json!(mute);
                            row["solo"] = json!(solo);
                        }
                    }
                    row
                })
                .collect::<Vec<_>>()
        };
        json!({"video":view(TrackKind::Video),"audio":view(TrackKind::Audio)})
    }

    pub(crate) fn disabled_picture_ids(&self) -> impl Iterator<Item = &str> {
        self.video
            .iter()
            .filter(|track| !track.enabled)
            .flat_map(|track| track.members.iter().map(String::as_str))
    }

    pub(crate) fn has_audio_output_settings(&self, document: &Document) -> bool {
        self.audio.iter().any(|track| {
            let (mute, solo, solo_safe) = document.audio_track_output(&track.id);
            mute || solo || solo_safe
        })
    }

    fn track_output(&self, document: &Document, id: &str) -> Result<Value, String> {
        let (kind, index) = self.position(id).ok_or("unknown saved track ID")?;
        let track = &self.tracks(kind)[index];
        let mut state = json!({"id":track.id, "name":track.name, "locked":track.locked, "members":track.members});
        match kind {
            TrackKind::Video => {
                state["kind"] = json!("video");
                state["enabled"] = json!(track.enabled);
            }
            TrackKind::Audio => {
                let (mute, solo, solo_safe) = document.audio_track_output(id);
                state["solo_safe"] = json!(solo_safe);
                state["kind"] = json!("audio");
                state["mute"] = json!(mute);
                state["solo"] = json!(solo);
            }
        }
        Ok(state)
    }

    fn append_default(&mut self, kind: TrackKind) -> Result<(), String> {
        if self.tracks(kind).len() == VIDEO_MAX_TRACKS_PER_KIND {
            return Err(format!(
                "saved {} tracks exceed the {VIDEO_MAX_TRACKS_PER_KIND} track limit",
                kind.prefix()
            ));
        }
        let prefix = kind.prefix();
        let number = (1..)
            .find(|num| self.position(&format!("{prefix}-{num}")).is_none())
            .expect("bounded track count");
        self.tracks_mut(kind).push(SavedTrack {
            id: format!("{prefix}-{number}"),
            name: format!("{} {number}", kind.label()),
            locked: false,
            sync_lock: true,
            enabled: true,
            members: Vec::new(),
        });
        Ok(())
    }

    fn validate_labels(&self) -> Result<(), String> {
        let mut seen = HashSet::new();
        for track in self.video.iter().chain(&self.audio) {
            if track.id.len() > 255 || !valid_layer_id(&track.id) || !seen.insert(track.id.as_str())
            {
                return Err(format!(
                    "invalid or duplicate saved track ID {:?}",
                    track.id
                ));
            }
            check_name(&track.name)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Clip<'a> {
    id: &'a str,
    span: LayerSpan,
    paint: usize,
}

#[derive(Default)]
struct Intervals(BTreeMap<u32, (u32, usize)>);

impl Intervals {
    fn overlaps(&self, span: LayerSpan) -> impl Iterator<Item = usize> + '_ {
        self.0
            .range(..span.start)
            .next_back()
            .filter(move |(_, (end, _))| *end > span.start)
            .into_iter()
            .chain(self.0.range(span.start..span.end))
            .map(|(_, (_, paint))| *paint)
    }

    fn add(&mut self, clip: Clip<'_>, track: &str) -> Result<(), String> {
        if self.overlaps(clip.span).next().is_some() {
            return Err(format!(
                "clip {:?} overlaps another clip on track {track:?}",
                clip.id
            ));
        }
        self.0.insert(clip.span.start, (clip.span.end, clip.paint));
        Ok(())
    }
}

fn populated(
    tracks: &SavedTracks,
    kind: TrackKind,
    clips: &[Clip<'_>],
) -> Result<Vec<Intervals>, String> {
    let membership = tracks.membership(kind)?;
    let mut intervals = (0..tracks.tracks(kind).len())
        .map(|_| Intervals::default())
        .collect::<Vec<_>>();
    for clip in clips.iter().copied() {
        if let Some(&index) = membership.get(clip.id) {
            intervals[index].add(clip, &tracks.tracks(kind)[index].id)?;
        }
    }
    Ok(intervals)
}

fn check_stack(tracks: &SavedTracks, clips: &[Clip<'_>]) -> Result<(), String> {
    check_stack_for(&tracks.membership(TrackKind::Video)?, clips)
}

fn check_stack_for(membership: &HashMap<&str, usize>, clips: &[Clip<'_>]) -> Result<(), String> {
    let mut coverage = Coverage::default();
    for clip in clips {
        let lane = membership[clip.id] + 1;
        coverage.require_lane(clip.span,lane).map_err(|()|
            format!("saved picture track order conflicts with paint order at {:?}; move the clip to another track",clip.id)
        )?;
    }
    Ok(())
}

pub(super) struct RippleTracks<'a> {
    tracks: &'a SavedTracks,
    picture: HashMap<&'a str, usize>,
    sound: HashMap<&'a str, usize>,
    primary_picture: Option<usize>,
    primary_sound: Option<usize>,
}

impl RippleTracks<'_> {
    pub(super) fn participates(&self, kind: TrackKind, id: &str) -> bool {
        let (membership, primary) = match kind {
            TrackKind::Video => (&self.picture, self.primary_picture),
            TrackKind::Audio => (&self.sound, self.primary_sound),
        };
        membership.get(id).is_some_and(|&index| {
            let track = &self.tracks.tracks(kind)[index];
            !track.locked && (track.sync_lock || Some(index) == primary)
        })
    }
}

impl Document {
    fn picture_track_clips(&self) -> Vec<Clip<'_>> {
        self.layers
            .iter()
            .enumerate()
            .filter_map(|(paint, layer)| {
                Some(Clip {
                    id: &layer.id,
                    span: layer.span?,
                    paint,
                })
            })
            .collect()
    }

    fn sound_track_clips(&self) -> Result<Vec<Clip<'_>>, String> {
        let Some(audio) = &self.audio else {
            return Ok(Vec::new());
        };
        let Some(timeline) = &self.timeline else {
            return Ok(audio
                .track_intervals()
                .map(|(id, start, end)| Clip {
                    id,
                    span: LayerSpan { start, end },
                    paint: 0,
                })
                .collect());
        };
        let video = self.video_lane_items()?;
        let sound = self.audio_lane_items(&video, timeline.fps)?;
        let rate = audio.sample_rate;
        // Linked sound can retain a final source sample past the frame clock's
        // end. A visual seam remains a seam for track membership.
        Ok(sound
            .into_iter()
            .map(|clip| {
                let end = if clip.linked_layer.is_some() {
                    let boundary =
                        super::frame_sample(i64::from(clip.end), rate, timeline.fps).floor() as u32;
                    if clip.sample_end == boundary.saturating_add(1) && boundary > clip.sample_start
                    {
                        boundary
                    } else {
                        clip.sample_end
                    }
                } else {
                    clip.sample_end
                };
                Clip {
                    id: clip.id,
                    span: LayerSpan {
                        start: clip.sample_start,
                        end,
                    },
                    paint: 0,
                }
            })
            .collect())
    }

    pub(crate) fn refresh_track_locks(&mut self) {
        let Some(tracks) = &self.tracks else {
            return;
        };
        let locked = |kind| {
            tracks
                .tracks(kind)
                .iter()
                .filter(|track| track.locked)
                .flat_map(|track| track.members.iter().map(String::as_str))
                .collect::<HashSet<_>>()
        };
        let picture = locked(TrackKind::Video);
        for layer in &mut self.layers {
            layer.track_locked = picture.contains(layer.id.as_str());
        }
        if let Some(audio) = &mut self.audio {
            audio.set_track_locks(&locked(TrackKind::Audio));
        }
    }

    pub(super) fn ripple_tracks(
        &self,
        picture: &str,
        sound: Option<&str>,
    ) -> Result<Option<RippleTracks<'_>>, String> {
        self.tracks
            .as_deref()
            .map(|tracks| {
                Ok(RippleTracks {
                    picture: tracks.membership(TrackKind::Video)?,
                    sound: tracks.membership(TrackKind::Audio)?,
                    tracks,
                    primary_picture: tracks.locate_clip(TrackKind::Video, picture),
                    primary_sound: sound.and_then(|id| tracks.locate_clip(TrackKind::Audio, id)),
                })
            })
            .transpose()
    }

    pub(crate) fn validate_saved_tracks(&self) -> Result<(), String> {
        let Some(tracks) = &self.tracks else {
            return Ok(());
        };
        tracks.validate_labels()?;
        if tracks.audio.iter().any(|track| !track.enabled) {
            return Err(
                "Audio tracks use mixer mute and solo; picture output is Video-only".into(),
            );
        }
        let video = self.picture_track_clips();
        let audio = self.sound_track_clips()?;
        for (kind, clips) in [(TrackKind::Video, &video), (TrackKind::Audio, &audio)] {
            let membership = tracks.membership(kind)?;
            if membership.len() != clips.len()
                || clips.iter().any(|clip| !membership.contains_key(clip.id))
            {
                return Err(format!(
                    "saved {} tracks must assign every live clip exactly once",
                    kind.prefix()
                ));
            }
            populated(tracks, kind, clips)?;
        }
        check_stack(tracks, &video)
    }

    pub(crate) fn reconcile_saved_tracks(&mut self) -> Result<(), String> {
        let Some(mut tracks) = self.tracks.as_deref().cloned() else {
            return Ok(());
        };
        let video = self.picture_track_clips();
        let audio = self.sound_track_clips()?;
        for (kind, clips) in [(TrackKind::Video, &video), (TrackKind::Audio, &audio)] {
            let live = clips.iter().map(|clip| clip.id).collect::<HashSet<_>>();
            for track in tracks.tracks_mut(kind) {
                track.members.retain(|id| live.contains(id.as_str()));
            }
            let mut intervals = populated(&tracks, kind, clips)?;
            let prior = tracks
                .membership(kind)?
                .into_keys()
                .map(str::to_owned)
                .collect::<HashSet<_>>();
            for clip in clips
                .iter()
                .copied()
                .filter(|clip| !prior.contains(clip.id))
            {
                let mut lower = 0;
                let mut upper = intervals.len();
                if kind == TrackKind::Video {
                    for (lane, intervals) in intervals.iter().enumerate() {
                        for paint in intervals.overlaps(clip.span) {
                            if paint < clip.paint {
                                lower = lower.max(lane + 1);
                            } else {
                                upper = upper.min(lane);
                            }
                        }
                    }
                }
                let position = (lower..upper).find(|&i| {
                    !tracks.tracks(kind)[i].locked
                        && intervals[i].overlaps(clip.span).next().is_none()
                });
                let index = match position {
                    Some(index) => index,
                    None if upper == intervals.len() && lower <= upper => {
                        tracks.append_default(kind)?;
                        intervals.push(Intervals::default());
                        intervals.len() - 1
                    }
                    None => {
                        // No existing numeric lane fits between overlapping
                        // neighbors. Insert an empty lane directly below the upper ones.
                        if lower > upper || intervals.len() == VIDEO_MAX_TRACKS_PER_KIND {
                            return Err("no saved picture track fits the clip's paint order".into());
                        }
                        tracks.append_default(kind)?;
                        tracks.tracks_mut(kind)[upper..].rotate_right(1);
                        intervals.insert(upper, Intervals::default());
                        upper
                    }
                };
                let dest = &mut tracks.tracks_mut(kind)[index];
                intervals[index].add(clip, &dest.id)?;
                dest.members.push(clip.id.to_owned());
            }
        }
        check_stack(&tracks, &video)?;
        self.tracks = Some(Arc::new(tracks));
        self.refresh_track_locks();
        Ok(())
    }

    pub(crate) fn has_saved_video_track_placement(&self, id: &str) -> bool {
        self.tracks
            .as_ref()
            .is_some_and(|tracks| tracks.locate_clip(TrackKind::Video, id).is_some())
    }

    pub(crate) fn inherit_saved_track(&mut self, kind: TrackKind, prior: &str, next: &str) {
        if let Some(tracks) = &mut self.tracks
            && let Some(index) = tracks.locate_clip(kind, prior)
        {
            Arc::make_mut(tracks).tracks_mut(kind)[index]
                .members
                .push(next.to_owned());
        }
    }

    pub(crate) fn save_video_tracks(&mut self) -> Result<(), String> {
        if self.tracks.is_some() {
            return Err("video tracks are already saved".into());
        }
        let timeline = self.require_timeline()?;
        let video = self.video_lane_items()?;
        let audio = self.audio_lane_items(&video, timeline.fps)?;
        let mut tracks = SavedTracks::default();
        for (kind, items) in [
            (
                TrackKind::Video,
                video
                    .iter()
                    .map(|item| (item.lane, item.id))
                    .collect::<Vec<_>>(),
            ),
            (
                TrackKind::Audio,
                audio.iter().map(|item| (item.lane, item.id)).collect(),
            ),
        ] {
            for (lane, id) in items {
                while tracks.tracks(kind).len() < lane {
                    tracks.append_default(kind)?;
                }
                tracks.tracks_mut(kind)[lane - 1]
                    .members
                    .push(id.to_owned());
            }
        }
        self.tracks = Some(Arc::new(tracks));
        self.refresh_track_locks();
        self.validate_saved_tracks()
    }

    /// Saves the automatic tracks if nobody did it before. The tracks stay the same.
    pub(crate) fn keep_audio_tracks(&mut self) -> Result<(), String> {
        if self.tracks.is_none() {
            self.save_audio_tracks()?;
        }
        Ok(())
    }

    /// Gives a new clip the named audio track, or a new track of its own.
    pub(crate) fn add_to_audio_track(
        &mut self,
        clip: &str,
        track: Option<&str>,
    ) -> Result<(), String> {
        // The mixer calls the same track audio:ID.
        let track = track.map(|id| id.strip_prefix("audio:").unwrap_or(id));
        // On a timeline the automatic layout packs clips too, as the saved layout does.
        if self.tracks.is_none() || (track.is_none() && self.timeline.is_some()) {
            return Ok(());
        }
        let tracks = self.saved_tracks_mut()?;
        let index = match track.map(|id| (id, tracks.position(id))) {
            Some((id, Some((TrackKind::Audio, index)))) => {
                if tracks.audio[index].locked {
                    return Err(format!(
                        "track: {id:?} is locked. Unlock it, or name another"
                    ));
                }
                index
            }
            Some((id, Some(_))) => {
                return Err(format!(
                    "track: {id:?} is a video track. Name an audio track"
                ));
            }
            Some((id, None)) => {
                self.add_video_track(AddTrack {
                    id: id.to_owned(),
                    name: id.chars().take(VIDEO_TRACK_MAX_NAME_CHARS).collect(),
                    kind: TrackKind::Audio,
                    position: None,
                    locked: false,
                    sync_lock: true,
                })
                .map_err(|error| format!("track: {error}"))?;
                self.saved_tracks_mut()?.audio.len() - 1
            }
            None => {
                tracks.append_default(TrackKind::Audio).map_err(|error| {
                    format!("{error}. Name one of them for the clip, or remove an empty track")
                })?;
                tracks.audio.len() - 1
            }
        };
        self.saved_tracks_mut()?.audio[index]
            .members
            .push(clip.to_owned());
        let tracks = self.tracks.as_ref().expect("saved tracks");
        let members = &tracks.audio[index].members;
        let members = members.iter().map(String::as_str).collect::<HashSet<_>>();
        let clips = self.sound_track_clips()?;
        let own = clips.iter().find(|other| other.id == clip);
        let Some(own) = own.map(|own| own.span) else {
            return Err(format!("unknown audio clip {clip:?}"));
        };
        if let Some(other) = clips.iter().find(|other| {
            other.id != clip
                && members.contains(other.id)
                && other.span.start < own.end
                && own.start < other.span.end
        }) {
            return Err(format!(
                "track: {:?} has clip {:?} from {} to {}, and clip {clip:?} is from {} to {}. Move it, or name another track",
                track.unwrap_or_default(),
                other.id,
                other.span.start,
                other.span.end,
                own.start,
                own.end
            ));
        }
        Ok(())
    }

    pub(crate) fn audio_mix_routes(&self) -> Result<Vec<Route<'_>>, String> {
        if let Some(tracks) = &self.tracks {
            return Ok(tracks
                .audio
                .iter()
                .map(|track| Route {
                    id: track.id.clone(),
                    name: track.name.clone(),
                    members: track.members.iter().map(String::as_str).collect(),
                    locked: track.locked,
                })
                .collect());
        }
        let mut routes = Vec::<Route>::new();
        if let Some(timeline) = &self.timeline {
            let picture = self.video_lane_items()?;
            for item in self.audio_lane_items(&picture, timeline.fps)? {
                while routes.len() < item.lane {
                    routes.push(automatic_route(routes.len() + 1));
                }
                routes[item.lane - 1].members.push(item.id);
            }
        } else if let Some(audio) = &self.audio {
            for (id, _, _) in audio.track_intervals() {
                let mut route = automatic_route(routes.len() + 1);
                route.members.push(id);
                routes.push(route);
            }
        }
        Ok(routes)
    }

    pub(crate) fn save_audio_tracks(&mut self) -> Result<(), String> {
        if self.tracks.is_some() {
            return Err("audio tracks are already saved".into());
        }
        if self.timeline.is_some() {
            return self.save_video_tracks();
        }
        let audio = self
            .audio_mix_routes()?
            .into_iter()
            .map(|route| SavedTrack {
                id: route.id,
                name: route.name,
                locked: false,
                sync_lock: true,
                enabled: true,
                members: route.members.into_iter().map(str::to_owned).collect(),
            })
            .collect();
        self.tracks = Some(Arc::new(SavedTracks {
            audio,
            ..SavedTracks::default()
        }));
        self.validate_saved_tracks()
    }

    pub(crate) fn require_audio_mix_track(&self, id: &str) -> Result<(), String> {
        let track = self
            .tracks
            .as_ref()
            .and_then(|tracks| tracks.audio.iter().find(|track| track.id == id))
            .ok_or_else(|| format!("unknown audio track {id:?}"))?;
        if track.locked {
            return Err(format!("audio track {id:?} is locked"));
        }
        Ok(())
    }

    pub(crate) fn saved_audio_mix_ids(&self) -> HashSet<&str> {
        self.tracks
            .iter()
            .flat_map(|tracks| tracks.audio.iter().map(|track| track.id.as_str()))
            .collect()
    }

    pub(crate) fn saved_audio_track_for(&self, clip: &str) -> Option<&str> {
        let tracks = self.tracks.as_ref()?;
        tracks
            .locate_clip(TrackKind::Audio, clip)
            .map(|index| tracks.audio[index].id.as_str())
    }

    fn saved_tracks_mut(&mut self) -> Result<&mut SavedTracks, String> {
        self.tracks
            .as_mut()
            .map(Arc::make_mut)
            .ok_or_else(|| "video tracks are automatic; call save-tracks first".into())
    }

    pub(crate) fn append_imported_track(
        &mut self,
        kind: TrackKind,
        id: String,
        name: String,
        members: Vec<String>,
    ) -> Result<(), String> {
        self.add_video_track(AddTrack {
            id,
            kind,
            name,
            position: None,
            locked: false,
            sync_lock: true,
        })?;
        self.saved_tracks_mut()?
            .tracks_mut(kind)
            .last_mut()
            .expect("imported track was appended")
            .members = members;
        Ok(())
    }

    pub(crate) fn check_audio_print_track(
        &self,
        source: &str,
        id: &str,
        name: &str,
    ) -> Result<usize, String> {
        let tracks = self
            .tracks
            .as_ref()
            .ok_or("Save Audio tracks before printing")?;
        self.require_audio_mix_track(source)?;
        if id.len() > 255 || !valid_layer_id(id) || tracks.position(id).is_some() {
            return Err(format!("invalid or duplicate track ID {id:?}"));
        }
        check_name(name)?;
        if tracks.audio.len() == VIDEO_MAX_TRACKS_PER_KIND {
            return Err("saved track count exceeds the per-kind limit".into());
        }
        let (_, index) = tracks
            .position(source)
            .expect("validated saved Audio track");
        Ok(index + 1)
    }

    pub(crate) fn check_audio_split_tracks(
        &self,
        source: &str,
        outputs: [(&str, &str); 2],
    ) -> Result<usize, String> {
        let routes = self.audio_mix_routes()?;
        let source = routes
            .iter()
            .position(|route| route.id == source)
            .ok_or("Unknown source Audio track")?;
        if routes[source].locked {
            return Err("The source Audio track is locked".into());
        }
        if routes.len() + 2 > VIDEO_MAX_TRACKS_PER_KIND {
            return Err("Splitting needs capacity for two additional Audio tracks".into());
        }
        if outputs[0].0 == outputs[1].0 {
            return Err("Choose distinct left and right Audio track IDs".into());
        }
        for (id, name) in outputs {
            if id.len() > 255
                || !valid_layer_id(id)
                || routes.iter().any(|route| route.id == id)
                || self
                    .tracks
                    .as_ref()
                    .is_some_and(|tracks| tracks.position(id).is_some())
            {
                return Err(format!("Invalid or duplicate Audio track ID {id:?}"));
            }
            check_name(name)?;
        }
        Ok(source + 2)
    }

    pub(crate) fn add_audio_derived_track(
        &mut self,
        id: String,
        name: String,
        members: Vec<String>,
        position: usize,
    ) -> Result<(), String> {
        self.add_video_track(AddTrack {
            id,
            name,
            kind: TrackKind::Audio,
            position: Some(position),
            locked: false,
            sync_lock: true,
        })?;
        self.saved_tracks_mut()?.audio[position - 1].members = members;
        Ok(())
    }

    pub(crate) fn add_video_track(&mut self, edit: AddTrack) -> Result<(), String> {
        let tracks = self.saved_tracks_mut()?;
        if edit.id.len() > 255 || !valid_layer_id(&edit.id) || tracks.position(&edit.id).is_some() {
            return Err(format!("invalid or duplicate track ID {:?}", edit.id));
        }
        check_name(&edit.name)?;
        let list = tracks.tracks_mut(edit.kind);
        if list.len() == VIDEO_MAX_TRACKS_PER_KIND {
            return Err("saved track count exceeds the per-kind limit".into());
        }
        let position = check_position(edit.position.unwrap_or(list.len() + 1), list.len() + 1)?;
        list.insert(
            position,
            SavedTrack {
                id: edit.id,
                name: edit.name,
                locked: edit.locked,
                sync_lock: edit.sync_lock,
                enabled: true,
                members: Vec::new(),
            },
        );
        Ok(())
    }

    pub(crate) fn require_picture_track_exchange(&self, format: &str) -> Result<(), String> {
        if self
            .tracks
            .as_ref()
            .is_some_and(|tracks| tracks.disabled_picture_ids().next().is_some())
        {
            return Err(format!(
                "{format} cannot preserve disabled picture track output. Render finished frames or a video."
            ));
        }
        Ok(())
    }

    pub(crate) fn preview_track_output(&self, edit: &SetTrack) -> Result<Value, String> {
        let tracks = self
            .tracks
            .as_ref()
            .ok_or("save tracks before reviewing output")?;
        let before = tracks.track_output(self, &edit.id)?;
        let candidate =
            self.edited_ordinary_changes([Ok(crate::Change::SetTrack(edit.clone()))])?;
        let after = candidate
            .tracks
            .as_ref()
            .ok_or("saved tracks are unavailable")?
            .track_output(&candidate, &edit.id)?;
        Ok(json!({"operation":"set_track","before":before,"after":after}))
    }

    pub(crate) fn set_video_track(&mut self, edit: SetTrack) -> Result<(), String> {
        let tracks = self.saved_tracks_mut()?;
        let (kind, prior) = tracks.position(&edit.id).ok_or("unknown saved track ID")?;
        if edit.name.is_none()
            && edit.position.is_none()
            && edit.locked.is_none()
            && edit.sync_lock.is_none()
            && !edit.changes_output()
        {
            return Err("set_track requires a name, position, lock or output flag".into());
        }
        if kind == TrackKind::Video && (edit.mute.is_some() || edit.solo.is_some()) {
            return Err(
                "Use enabled on picture tracks. Mute and solo apply to audio tracks.".into(),
            );
        }
        if kind == TrackKind::Audio && edit.enabled.is_some() {
            return Err(
                "Use mute and solo on audio tracks. Enabled applies to picture tracks.".into(),
            );
        }
        let list = tracks.tracks_mut(kind);
        if edit.changes_output() && list[prior].locked && edit.locked != Some(false) {
            return Err(format!(
                "track {:?} is locked; unlock it before changing output",
                edit.id
            ));
        }
        if let Some(enabled) = edit.enabled {
            list[prior].enabled = enabled;
        }
        let position = edit
            .position
            .map(|p| check_position(p, list.len()))
            .transpose()?
            .unwrap_or(prior);
        if let Some(name) = edit.name {
            check_name(&name)?;
            list[prior].name = name;
        }
        if let Some(sync) = edit.sync_lock {
            list[prior].sync_lock = sync;
        }
        if edit.locked == Some(false) {
            list[prior].locked = false;
        }
        if position != prior {
            let low = prior.min(position);
            let high = prior.max(position);
            if list[prior].locked {
                return Err(format!("track {:?} is locked", edit.id));
            }
            if !list[prior].members.is_empty()
                && list[low..=high]
                    .iter()
                    .any(|track| track.locked && !track.members.is_empty())
            {
                return Err(
                    "cannot reorder a populated track across another populated locked track".into(),
                );
            }
            if position < prior {
                list[low..=high].rotate_right(1);
            } else {
                list[low..=high].rotate_left(1);
            }
            if kind == TrackKind::Video {
                self.restack_saved_picture_range(low, high)?;
            }
        }
        if edit.mute.is_some() || edit.solo.is_some() {
            self.set_audio_track_output(&edit.id, edit.mute, edit.solo)?;
        }
        if edit.locked == Some(true) {
            self.saved_tracks_mut()?.tracks_mut(kind)[position].locked = true;
        }
        self.refresh_track_locks();
        Ok(())
    }

    pub(crate) fn remove_video_track(&mut self, id: &str) -> Result<(), String> {
        let tracks = self.saved_tracks_mut()?;
        let (kind, index) = tracks.position(id).ok_or("unknown saved track ID")?;
        let list = tracks.tracks_mut(kind);
        if list[index].locked {
            return Err(format!("track {id:?} is locked"));
        }
        if !list[index].members.is_empty() {
            return Err("remove-track requires an empty track".into());
        }
        list.remove(index);
        if kind == TrackKind::Audio {
            self.remove_mix_track(id);
        }
        Ok(())
    }

    pub(crate) fn move_to_video_track(&mut self, id: &str, track: &str) -> Result<(), String> {
        let (kind, dest) = self
            .saved_tracks_mut()?
            .position(track)
            .ok_or("unknown saved track ID")?;
        if self.tracks.as_ref().expect("saved tracks").tracks(kind)[dest].locked {
            return Err(format!("destination track {track:?} is locked"));
        }
        let id = if kind == TrackKind::Video {
            self.resolve_selection(id)?.to_owned()
        } else {
            id.to_owned()
        };
        match kind {
            TrackKind::Video => {
                self.require_root_layer(&id, "move between video tracks")?;
                self.unlocked_index(&id)?;
            }
            TrackKind::Audio => self.require_track_audio_unlocked(&id)?,
        }
        let tracks = self.saved_tracks_mut()?;
        let prior = tracks
            .locate_clip(kind, &id)
            .ok_or("clip is not assigned to any saved track")?;
        if prior == dest {
            return Ok(());
        }
        tracks.tracks_mut(kind)[prior]
            .members
            .retain(|member| member != &id);
        tracks.tracks_mut(kind)[dest].members.push(id);
        if kind == TrackKind::Video {
            let clips = self.picture_track_clips();
            populated(self.tracks.as_ref().expect("saved tracks"), kind, &clips)?;
            self.restack_saved_picture_range(prior.min(dest), prior.max(dest))?;
        }
        Ok(())
    }

    fn restack_saved_picture_range(&mut self, low: usize, high: usize) -> Result<(), String> {
        let tracks = self.tracks.as_ref().expect("saved tracks");
        if check_stack(tracks, &self.picture_track_clips()).is_ok() {
            return Ok(());
        }
        let hierarchy = Hierarchy::new(self)?;
        let membership = tracks.membership(TrackKind::Video)?;
        let mut timed = self.picture_track_clips();
        timed.sort_unstable_by_key(|clip| clip.span.start);
        let mut sources = (0..self.layers.len()).collect::<Vec<_>>();
        let mut first = 0;
        while first < timed.len() {
            let mut last = first + 1;
            let mut end = timed[first].span.end;
            while last < timed.len() && timed[last].span.start < end {
                end = end.max(timed[last].span.end);
                last += 1;
            }
            // Nonoverlapping components never trigger a restack elsewhere.
            let mut component = timed[first..last].to_vec();
            component.sort_unstable_by_key(|clip| clip.paint);
            if check_stack_for(&membership, &component).is_err() {
                let slots = component
                    .iter()
                    .filter_map(|clip| {
                        let lane = membership[clip.id];
                        (lane >= low
                            && lane <= high
                            && !hierarchy.parents.contains_key(clip.id)
                            && !self.layers[clip.paint].locked
                            && !tracks.video[lane].locked)
                            .then_some((clip.paint, lane))
                    })
                    .collect::<Vec<_>>();
                let mut order = slots.clone();
                order.sort_by_key(|&(_, lane)| lane);
                for ((dest, _), (source, _)) in slots.into_iter().zip(order) {
                    sources[dest] = source;
                }
            }
            first = last;
        }
        let mut leaves = std::mem::take(&mut self.layers)
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();
        self.layers = sources
            .into_iter()
            .map(|source| leaves[source].take().expect("distinct layer slot"))
            .collect();
        check_stack(tracks, &self.picture_track_clips()).map_err(|_| {
            "cannot restack the saved picture tracks without moving grouped or locked artwork"
                .to_owned()
        })
    }
}

fn automatic_route(lane: usize) -> Route<'static> {
    Route {
        id: format!("audio-{lane}"),
        name: format!("Audio {lane}"),
        members: Vec::new(),
        locked: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditBatch, ProjectEdit, ProjectFile, audio::WavPlacement, png_render::encode_png};

    fn workspace(label: &str) -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "liris-saved-tracks-{label}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        path
    }

    fn scene() -> Document {
        let mut document = Document::new(16, 12).unwrap();
        document
            .edit(&[json!({"op":"set_timeline","fps":12.0,"frames":20})])
            .unwrap();
        document
    }

    fn shape(id: &str, start: u32, end: u32, color: &str) -> [Value; 2] {
        [
            json!({"op":"create","id":id,"kind":"rectangle","x":0,"y":0,"width":16,"height":12,"fill":color}),
            json!({"op":"set_span","id":id,"start":start,"end":end}),
        ]
    }

    fn add(kind: &str, id: &str) -> Value {
        json!({"op":"add_track","id":id,"kind":kind,"name":"New track"})
    }

    fn assign(id: &str, track: &str) -> Value {
        json!({"op":"move_to_track","id":id,"track":track})
    }

    fn save() -> Value {
        json!({"op":"save_tracks"})
    }

    fn lane(document: &Document, kind: &str, id: &str) -> usize {
        document.video_lanes().unwrap()[kind]
            .as_array()
            .unwrap()
            .iter()
            .find(|clip| clip["id"] == id)
            .unwrap()["lane"]
            .as_u64()
            .unwrap() as usize
    }

    fn wav(frames: u32) -> Vec<u8> {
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
        wav
    }

    #[test]
    fn track_locks_preserve_individual_flags_and_block_other_edit_paths() {
        let mut doc = scene();
        doc.edit(&shape("picture", 0, 4, "#f00")).unwrap();
        doc.apply_wav(WavPlacement::new(&wav(100), "sound", 100).unwrap())
            .unwrap();
        doc.edit(&[
            save(),
            json!({"op":"set_track","id":"video-1","locked":true}),
            json!({"op":"set_track","id":"audio-1","locked":true,"sync_lock":false}),
            add("video", "free"),
            add("audio", "free-audio"),
        ])
        .unwrap();
        let before = doc.inspect();
        assert_eq!(before["layers"][0]["locked"], false);
        assert_eq!(before["layers"][0]["track_locked"], true);
        assert_eq!(before["audio"]["clips"][0]["track_locked"], true);
        assert_eq!(doc.video_lanes().unwrap()["audio"][0]["track_locked"], true);
        assert_eq!(before["tracks"]["audio"][0]["sync_lock"], false);
        for change in [
            json!({"op":"delete","id":"picture"}),
            json!({"op":"set","id":"picture","fill":"#123"}),
            json!({"op":"set_key","id":"picture","frame":2,"x":10}),
            json!({"op":"split_layer","id":"picture","new_id":"part","frame":2}),
            assign("picture", "free"),
            assign("sound", "free-audio"),
            json!({"op":"set_clip","id":"sound","gain_db":2}),
            json!({"op":"remove_clip","id":"sound"}),
            json!({"op":"set_track","id":"video-1","position":2}),
            json!({"op":"remove_track","id":"video-1"}),
        ] {
            assert!(doc.edit(&[change]).unwrap_err().contains("locked"));
            assert_eq!(doc.inspect(), before);
        }
        let move_span = json!({"op":"move_span","id":"picture","start":3});
        assert!(doc.preview_edit(move_span).unwrap_err().contains("locked"));
        let mut reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), before);
        reopened
            .edit(&[
                json!({"op":"set","id":"picture","locked":true}),
                json!({"op":"set_clip","id":"sound","locked":true}),
                json!({"op":"set_track","id":"video-1","name":"Print","locked":false}),
                json!({"op":"set_track","id":"audio-1","locked":false}),
            ])
            .unwrap();
        let after = reopened.inspect();
        assert_eq!(after["layers"][0]["locked"], true);
        assert!(after["layers"][0].get("track_locked").is_none());
        assert_eq!(after["audio"]["clips"][0]["locked"], true);
        assert!(after["audio"]["clips"][0].get("track_locked").is_none());
    }

    #[test]
    fn automatic_assignment_skips_locked_tracks_and_crossing_a_locked_row_is_guarded() {
        let mut doc = scene();
        doc.edit(&shape("locked", 0, 3, "#f00")).unwrap();
        doc.edit(&[
            save(),
            json!({"op":"set_track","id":"video-1","locked":true}),
        ])
        .unwrap();
        doc.edit(&shape("later", 8, 10, "#345")).unwrap();
        assert_eq!(lane(&doc, "video", "later"), 2);
        assert!(
            doc.edit(&[assign("later", "video-1")])
                .unwrap_err()
                .contains("locked")
        );
        assert!(
            doc.edit(&[json!({"op":"set_track","id":"video-2","position":1})])
                .unwrap_err()
                .contains("locked")
        );
        // An empty track can be inserted around a locked row without changing paint.
        doc.edit(&[
            add("video", "empty"),
            json!({"op":"set_track","id":"empty","position":1}),
        ])
        .unwrap();
        assert_eq!(lane(&doc, "video", "locked"), 2);
        assert_eq!(lane(&doc, "video", "later"), 3);
    }

    #[test]
    fn adoption_preserves_paint_and_tracks_reorder_only_affected_timed_art() {
        let mut doc = scene();
        doc.edit(&shape("back", 0, 5, "#f00")).unwrap();
        doc.edit(&[json!({"op":"create","id":"untimed","kind":"rectangle","x":1,"y":1,"width":2,"height":3})]).unwrap();
        doc.edit(&shape("top", 2, 6, "#00f")).unwrap();
        doc.edit(&shape("later", 9, 13, "#321")).unwrap();
        let before = doc.video_lanes().unwrap();
        let svg = doc.at_frame(3).unwrap().svg().unwrap();
        doc.edit(&[save()]).unwrap();
        assert_eq!(doc.video_lanes().unwrap()["video"], before["video"]);
        assert_eq!(doc.at_frame(3).unwrap().svg().unwrap(), svg);
        assert!(doc.edit(&[add("audio", "video-1")]).is_err());
        doc.edit(&[add("video", "padding"), assign("back", "padding")])
            .unwrap();
        let after = doc.inspect();
        assert_eq!(after["tracks"]["video"][2]["id"], "padding");
        assert_eq!(after["layers"][0]["id"], "top");
        assert_eq!(after["layers"][1]["id"], "untimed");
        assert_eq!(after["layers"][2]["id"], "back");
        assert_eq!(after["layers"][3]["id"], "later");
        assert_ne!(doc.at_frame(3).unwrap().svg().unwrap(), svg);
        doc.edit(&[json!({"op":"set_track","id":"padding","name":"Below","position":1})])
            .unwrap();
        assert_eq!(doc.inspect()["tracks"]["video"][0]["name"], "Below");
        assert_eq!(doc.at_frame(3).unwrap().svg().unwrap(), svg);
        assert!(
            doc.edit(&[json!({"op":"remove_track","id":"padding"})])
                .is_err()
        );
        assert!(
            doc.edit(&[json!({"op":"reorder","id":"back","index":2})])
                .is_err()
        );
    }

    #[test]
    fn picture_track_output_is_revision_guarded_without_changing_clip_visibility() {
        let mut doc = scene();
        doc.edit(&shape("back", 0, 5, "#f00")).unwrap();
        doc.edit(&shape("front", 0, 5, "#00f")).unwrap();
        let baseline = doc.at_frame(3).unwrap().render_png(None, 1, None).unwrap();
        doc.edit(&[save()]).unwrap();
        let original_lanes = doc.video_lanes().unwrap()["video"].clone();
        let serialized = serde_json::to_value(&doc).unwrap();
        assert!(serialized["tracks"]["video"][1].get("enabled").is_none());
        let hide = json!({"op":"set_track","id":"video-2","enabled":false});
        let review = doc.preview_edit(hide.clone()).unwrap();
        assert_eq!(review["before"]["enabled"], true);
        assert_eq!(review["after"]["enabled"], false);
        assert_eq!(review["after"]["members"], json!(["front"]));
        assert_eq!(doc.inspect()["tracks"]["video"][1]["enabled"], true);

        let path = workspace("output");
        let project = ProjectFile::new(path.join("video.json"));
        project.create(doc).unwrap();
        let batch = || ProjectEdit::Batch(EditBatch::try_from(vec![hide.clone()]).unwrap());
        assert!(
            project
                .update(None, batch())
                .unwrap_err()
                .to_string()
                .contains("revision")
        );
        let updated = project.update(Some(0), batch()).unwrap();
        assert!(project.update(Some(0), batch()).is_err());
        assert_eq!(
            updated.document.video_lanes().unwrap()["video"],
            original_lanes
        );
        let mut reopened = project.read().unwrap().document;
        let hidden = reopened
            .at_frame(3)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap();
        assert_ne!(baseline, hidden);
        assert!(!reopened.at_frame(3).unwrap().layers[1].visible);
        assert!(reopened.layers[1].visible);
        assert!(reopened.require_picture_track_exchange("test").is_err());
        let undone = project.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(
            undone
                .document
                .at_frame(3)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            baseline
        );
        let redone = project.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(
            redone
                .document
                .at_frame(3)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            hidden
        );
        reopened
            .edit(&[
                json!({"op":"set","id":"front","visible":false}),
                json!({"op":"set_track","id":"video-2","locked":true}),
            ])
            .unwrap();
        let show = json!({"op":"set_track","id":"video-2","enabled":true});
        assert!(
            reopened
                .preview_edit(show.clone())
                .unwrap_err()
                .contains("locked")
        );
        assert!(reopened.edit(&[show]).unwrap_err().contains("locked"));
        assert!(
            !reopened.inspect()["tracks"]["video"][1]["enabled"]
                .as_bool()
                .unwrap()
        );
        reopened
            .edit(&[json!({"op":"set_track","id":"video-2","locked":false,"enabled":true})])
            .unwrap();
        assert_eq!(
            reopened
                .at_frame(3)
                .unwrap()
                .render_png(None, 1, None)
                .unwrap(),
            hidden
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn audio_track_output_reuses_mixer_without_touching_clip_or_other_channel_fields() {
        let mut doc = scene();
        let mut input = wav(100);
        for sample in input[44..].chunks_exact_mut(2) {
            sample.copy_from_slice(&4000_i16.to_le_bytes());
        }
        doc.apply_wav(WavPlacement::new(&input, "tone", 0).unwrap())
            .unwrap();
        doc.edit(&[
            save(),
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"gain_db":-4.0,"pan":0.3}}),
        ])
        .unwrap();
        let lane = doc.video_lanes().unwrap()["audio"][0].clone();
        let baseline = doc.bounce_wav(Some(0), Some(100)).unwrap();
        let mute = json!({"op":"set_track","id":"audio-1","mute":true,"solo":true});
        let review = doc.preview_edit(mute.clone()).unwrap();
        assert_eq!(review["before"]["mute"], false);
        assert_eq!(review["after"]["solo"], true);
        doc.edit(&[mute]).unwrap();
        assert_eq!(doc.video_lanes().unwrap()["audio"][0], lane);
        let mixer = doc.read_mixer().unwrap();
        assert_eq!(mixer["tracks"][0]["mix"]["gain_db"], -4.0);
        assert_eq!(mixer["tracks"][0]["mix"]["pan"], 0.3);
        let muted = doc.bounce_wav(Some(0), Some(100)).unwrap();
        assert_ne!(muted, baseline);
        assert!(muted[44..].iter().all(|sample| *sample == 0));
        assert!(
            doc.edit(&[json!({"op":"set_track","id":"audio-1","enabled":false})])
                .is_err()
        );
        doc.edit(&[
            json!({"op":"set_mix_track","track":"audio:audio-1","mix":{"mute":false,"solo":false}}),
        ])
        .unwrap();
        assert_eq!(doc.inspect()["tracks"]["audio"][0]["mute"], false);
        assert_eq!(doc.bounce_wav(Some(0), Some(100)).unwrap(), baseline);
    }

    #[test]
    fn audio_split_can_share_a_frame_and_picture_planner_rejects_overlap() {
        let mut doc = scene();
        doc.edit(&shape("first", 0, 4, "#fff")).unwrap();
        doc.edit(&shape("second", 4, 8, "#111")).unwrap();
        doc.apply_wav(WavPlacement::new(&wav(100), "first", 8031).unwrap())
            .unwrap();
        doc.edit(&[save()]).unwrap();
        assert_eq!(lane(&doc, "video", "second"), 1);
        let change = json!({"op":"move_span","id":"second","start":3});
        let before = doc.inspect();
        assert!(
            doc.preview_edit(change.clone())
                .unwrap_err()
                .contains("overlap")
        );
        assert!(doc.edit(&[change]).unwrap_err().contains("overlap"));
        assert_eq!(doc.inspect(), before);
        doc.edit(&[
            json!({"op":"split_clip","id":"first","new_id":"sound-right","at":8080}),
            json!({"op":"split_layer","id":"first","new_id":"picture-right","frame":2}),
        ])
        .unwrap();
        assert_eq!(lane(&doc, "audio", "sound-right"), 1);
        assert_eq!(lane(&doc, "video", "picture-right"), 1);
        assert!(doc.edit(&[assign("second", "audio-1")]).is_err());
        doc.edit(&[
            json!({"op":"clear_span","id":"picture-right"}),
            json!({"op":"remove_clip","id":"first"}),
        ])
        .unwrap();
        assert_eq!(
            doc.video_lanes().unwrap()["video"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(doc.video_lanes().unwrap()["audio"][0]["sample_start"], 8080);
    }

    #[test]
    fn new_spans_auto_insert_between_incompatible_neighbors() {
        let mut doc = scene();
        doc.edit(&shape("back", 0, 7, "#fff")).unwrap();
        doc.edit(&[json!({"op":"create","id":"middle","kind":"rectangle","x":0,"y":0,"width":2,"height":2})]).unwrap();
        doc.edit(&shape("top", 0, 7, "#222")).unwrap();
        doc.edit(&[
            save(),
            json!({"op":"set_span","id":"middle","start":0,"end":7}),
        ])
        .unwrap();
        assert_eq!(lane(&doc, "video", "back"), 1);
        assert_eq!(lane(&doc, "video", "middle"), 2);
        assert_eq!(lane(&doc, "video", "top"), 3);
        let tracks = doc.video_lanes().unwrap()["tracks"].clone();
        assert_eq!(tracks["video"][2]["id"], "video-2");
        assert_eq!(doc.inspect()["layers"][1]["id"], "middle");
        doc.edit(&[json!({"op":"group","id":"pair","members":["back","middle"]})])
            .unwrap();
        assert!(
            doc.edit(&[assign("middle", "video-2")])
                .unwrap_err()
                .contains("grouped")
        );
    }

    #[test]
    fn choosing_a_group_mask_cannot_reverse_the_saved_stack() {
        let mut doc = scene();
        doc.edit(&shape("lower", 0, 7, "#fff")).unwrap();
        doc.edit(&shape("upper", 0, 7, "#111")).unwrap();
        doc.edit(&[
            save(),
            json!({"op":"group","id":"pair","members":["lower","upper"]}),
        ])
        .unwrap();
        let before = doc.inspect();
        assert!(
            doc.edit(&[json!({"op":"clip","id":"pair","mask":"upper"})])
                .unwrap_err()
                .contains("paint order")
        );
        assert_eq!(doc.inspect(), before);
        doc.edit(&[json!({"op":"clip","id":"pair","mask":"lower"})])
            .unwrap();
        assert!(serde_json::from_value::<Document>(serde_json::to_value(&doc).unwrap()).is_ok());
    }

    #[test]
    fn linked_movie_placement_and_split_inherit_independent_track_choices() {
        let mut source = scene();
        source.edit(&shape("picture", 0, 8, "#2955cf")).unwrap();
        source
            .apply_wav(WavPlacement::new(&wav(16_000), "audio", 0).unwrap())
            .unwrap();
        let movie = source
            .render_mov(
                crate::AnimationOptions {
                    from: Some(0),
                    to: Some(3),
                    ..Default::default()
                },
                90,
                true,
            )
            .unwrap();
        let mut dest = scene();
        dest.edit(&[
            save(),
            add("video", "shots"),
            add("audio", "bed"),
            add("audio", "dialog"),
        ])
        .unwrap();
        let path = workspace("movie");
        let project = ProjectFile::new(path.join("book.json"));
        project.create(dest).unwrap();
        let placed = project
            .update(
                Some(0),
                ProjectEdit::place_mov(&movie, "take", 3, 0, None, false).unwrap(),
            )
            .unwrap();
        assert_eq!(lane(&placed.document, "video", "take"), 1);
        assert_eq!(lane(&placed.document, "audio", "take"), 1);
        let edit = |changes| ProjectEdit::Batch(EditBatch::try_from(changes).unwrap());
        assert!(
            project
                .update(
                    Some(1),
                    edit(vec![
                        json!({"op":"set_clip","id":"take","locked":true}),
                        assign("take", "dialog")
                    ])
                )
                .is_err()
        );
        let split = project
            .update(
                Some(1),
                edit(vec![
                    assign("take", "dialog"),
                    json!({"op":"split_layer","id":"take","new_id":"tail","frame":5}),
                ]),
            )
            .unwrap();
        assert_eq!(lane(&split.document, "video", "tail"), 1);
        assert_eq!(lane(&split.document, "audio", "take"), 2);
        assert_eq!(lane(&split.document, "audio", "tail"), 2);
        let lanes = split.document.video_lanes().unwrap();
        assert_eq!(
            lanes["audio"][0]["sample_end"],
            lanes["audio"][1]["sample_start"]
        );
        assert_eq!(lanes["audio"][1]["linked_layer"], "tail");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn persisted_placements_and_history_keep_tracks_and_reject_invalid_membership() {
        let mut doc = scene();
        doc.edit(&[
            save(),
            add("video", "future"),
            add("video", "aux"),
            add("audio", "narration"),
        ])
        .unwrap();
        let path = workspace("history");
        let project = ProjectFile::new(path.join("video.json"));
        project.create(doc).unwrap();
        let audio = project
            .update(
                Some(0),
                ProjectEdit::place_wav(&wav(100), "tone", 4010).unwrap(),
            )
            .unwrap();
        assert_eq!(lane(&audio.document, "audio", "tone"), 1);
        let png = encode_png(1, 1, vec![255; 4]).unwrap();
        let frames = vec![("shot1.png".into(), png.clone()), ("shot2.png".into(), png)];
        let picture = project
            .update(
                Some(1),
                ProjectEdit::place_sequence(&frames, "shot", 1, 0.0, 0.0).unwrap(),
            )
            .unwrap();
        assert_eq!(lane(&picture.document, "video", "shot"), 1);
        let saved = serde_json::to_value(&picture.document).unwrap();
        let mut malformed = saved.clone();
        malformed["tracks"]["video"][0]["members"] = json!(["missing"]);
        assert!(serde_json::from_value::<Document>(malformed).is_err());
        let mut malformed = saved.clone();
        malformed["tracks"]["video"][1]["members"] = json!(["shot"]);
        assert!(serde_json::from_value::<Document>(malformed).is_err());
        let undone = project.update(Some(2), ProjectEdit::Undo).unwrap();
        assert!(
            undone.document.video_lanes().unwrap()["video"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            undone.document.inspect()["tracks"]["video"][0]["id"],
            "future"
        );
        let redone = project.update(Some(3), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect(), picture.document.inspect());
        assert!(
            project
                .update(
                    Some(3),
                    ProjectEdit::Batch(
                        EditBatch::try_from(vec![assign("tone", "narration")]).unwrap()
                    )
                )
                .is_err()
        );
        std::fs::remove_dir_all(path).unwrap();
    }
}
