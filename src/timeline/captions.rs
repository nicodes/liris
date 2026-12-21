use std::{collections::HashSet, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, present, valid_layer_id};

mod gestures;
mod sidecar;
pub use gestures::{CaptionGesture, CaptionGestureKind, CaptionGesturePlan};
pub use sidecar::CaptionFormat;
pub(crate) use sidecar::write_times;
mod render;
pub(crate) use render::{CaptionOverlay, burn_caption_on_picture, episode_caption_rgba};

pub const MAX_CAPTION_BYTES: usize = 512 * 1024;
pub const MAX_CAPTION_TRACKS: usize = 8;
pub const MAX_CAPTION_CUES: usize = 1_000;
pub const MAX_CAPTION_TEXT: usize = 400;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CaptionTracks {
    tracks: Vec<Track>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Track {
    id: String,
    name: String,
    language: String,
    enabled: bool,
    locked: bool,
    style: Style,
    cues: Vec<Cue>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cue {
    id: String,
    start: u32,
    end: u32,
    text: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Alignment {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Anchor {
    Top,
    Middle,
    #[default]
    Bottom,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Style {
    size: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    font: Option<String>,
    fill: String,
    background: String,
    align: Alignment,
    anchor: Anchor,
    margin: f64,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            size: 0.05,
            font: None,
            fill: "#ffffff".into(),
            background: "#000000bf".into(),
            align: Alignment::Center,
            anchor: Anchor::Bottom,
            margin: 0.08,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StylePatch {
    #[serde(default, deserialize_with = "present")]
    size: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    font: Option<String>,
    #[serde(default, deserialize_with = "present")]
    fill: Option<String>,
    #[serde(default, deserialize_with = "present")]
    background: Option<String>,
    #[serde(default, deserialize_with = "present")]
    align: Option<Alignment>,
    #[serde(default, deserialize_with = "present")]
    anchor: Option<Anchor>,
    #[serde(default, deserialize_with = "present")]
    margin: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddCaptionTrack {
    id: String,
    name: String,
    #[serde(default = "undefined_language")]
    language: String,
}

fn undefined_language() -> String {
    "und".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetCaptionTrack {
    id: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    language: Option<String>,
    #[serde(default, deserialize_with = "present")]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    locked: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    style: Option<StylePatch>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddCaption {
    track: String,
    id: String,
    start: u32,
    end: u32,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetCaption {
    track: String,
    id: String,
    #[serde(default, deserialize_with = "present")]
    start: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    end: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportCaptions {
    track: String,
    name: String,
    #[serde(default = "undefined_language")]
    language: String,
    format: CaptionFormat,
    source: String,
}

impl CaptionTracks {
    fn validate(&self, frames: u32) -> Result<(), String> {
        if self.tracks.len() > MAX_CAPTION_TRACKS {
            return Err(format!("video exceeds {MAX_CAPTION_TRACKS} caption tracks"));
        }
        let mut track_ids = HashSet::new();
        let mut count = 0;
        for track in &self.tracks {
            count += track.cues.len();
            if !valid_layer_id(&track.id) || !track_ids.insert(&track.id) {
                return Err("caption track IDs must be valid and unique".into());
            }
            if track.name.trim().is_empty()
                || track.name.len() > 128
                || track.name.chars().any(char::is_control)
            {
                return Err("caption track name requires 1 to 128 bytes without controls".into());
            }
            if track.language.is_empty()
                || track.language.len() > 35
                || track.language.split('-').any(|part| {
                    part.is_empty()
                        || part.len() > 8
                        || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
            {
                return Err(
                    "caption track language requires a short language tag, such as en or pt-BR"
                        .into(),
                );
            }
            track.style.validate()?;
            let mut cue_ids = HashSet::new();
            let mut end = 0;
            for cue in &track.cues {
                if !valid_layer_id(&cue.id) || !cue_ids.insert(&cue.id) {
                    return Err(format!(
                        "caption IDs on {} must be valid and unique",
                        track.id
                    ));
                }
                if cue.start >= cue.end || cue.end > frames {
                    return Err(format!(
                        "caption {} must have a nonempty frame range within 0..{frames}",
                        cue.id
                    ));
                }
                if cue.start < end {
                    return Err(format!(
                        "caption {} overlaps another cue on {}",
                        cue.id, track.id
                    ));
                }
                validate_text(&cue.text)?;
                end = cue.end;
            }
        }
        if count > MAX_CAPTION_CUES {
            return Err(format!("video exceeds {MAX_CAPTION_CUES} caption cues"));
        }
        Ok(())
    }

    pub(crate) fn font_ids(&self) -> impl Iterator<Item = &str> {
        self.tracks
            .iter()
            .filter_map(|track| track.style.font.as_deref())
    }

    fn find(&self, id: &str) -> Result<usize, String> {
        self.tracks
            .iter()
            .position(|track| track.id == id)
            .ok_or_else(|| format!("unknown caption track {id:?}"))
    }
}

impl Track {
    fn find(&self, id: &str) -> Result<usize, String> {
        self.cues
            .iter()
            .position(|cue| cue.id == id)
            .ok_or_else(|| format!("unknown caption {id:?} on {}", self.id))
    }
}

impl Style {
    fn validate(&self) -> Result<(), String> {
        if !(0.015..=0.15).contains(&self.size) || !(0.0..=0.4).contains(&self.margin) {
            return Err(
                "caption size must be 0.015 to 0.15 and margin 0 to 0.4 of board height".into(),
            );
        }
        if self.font.as_ref().is_some_and(|font| {
            font.len() != 64 || !font.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            return Err("caption font requires an embedded font ID, or an empty string to restore the default".into());
        }
        for color in [&self.fill, &self.background] {
            if !matches!(color.len(), 7 | 9)
                || !color.starts_with('#')
                || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            {
                return Err("caption colors require #rrggbb or #rrggbbaa".into());
            }
        }
        Ok(())
    }
}

fn validate_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty()
        || text.chars().count() > MAX_CAPTION_TEXT
        || text.lines().count() > 4
        || text.split('\n').any(|line| line.trim().is_empty())
        || text.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(format!(
            "caption text requires 1 to 4 nonempty lines and no controls, up to {MAX_CAPTION_TEXT} characters"
        ));
    }
    Ok(())
}

impl CaptionTracks {
    pub(super) fn cues_count_after(&self, frame: u32) -> usize {
        self.tracks
            .iter()
            .flat_map(|track| &track.cues)
            .filter(|cue| cue.end > frame)
            .count()
    }

    pub(super) fn has_cues_after(&self, frame: u32) -> bool {
        self.tracks
            .iter()
            .flat_map(|track| &track.cues)
            .any(|cue| cue.end > frame)
    }
}

impl Document {
    pub(crate) fn validate_captions(&self) -> Result<(), String> {
        if let Some(captions) = &self.captions {
            captions.validate(self.require_timeline()?.frames)?;
        }
        Ok(())
    }

    pub fn read_captions(&self) -> Result<Value, String> {
        let timeline = self.require_timeline()?;
        Ok(json!({"fps":timeline.fps, "frames":timeline.frames,
            "tracks":self.captions.as_ref().map_or(&[][..], |captions| &captions.tracks)}))
    }

    fn captions_mut(&mut self) -> &mut CaptionTracks {
        Arc::make_mut(
            self.captions
                .get_or_insert_with(|| Arc::new(CaptionTracks { tracks: vec![] })),
        )
    }

    fn caption_track(&self, id: &str) -> Result<&Track, String> {
        let captions = self
            .captions
            .as_ref()
            .ok_or_else(|| format!("unknown caption track {id:?}"))?;
        Ok(&captions.tracks[captions.find(id)?])
    }

    fn caption_track_mut(&mut self, id: &str) -> Result<&mut Track, String> {
        let captions = self.captions_mut();
        let index = captions.find(id)?;
        let track = &mut captions.tracks[index];
        if track.locked {
            return Err(format!("caption track {id:?} is locked"));
        }
        Ok(track)
    }

    pub(crate) fn add_caption_track(&mut self, input: AddCaptionTrack) -> Result<(), String> {
        self.require_timeline()?;
        self.captions_mut().tracks.push(Track {
            id: input.id,
            name: input.name,
            language: input.language,
            enabled: true,
            locked: false,
            style: Style::default(),
            cues: vec![],
        });
        self.validate_captions()
    }

    pub(crate) fn set_caption_track(&mut self, input: SetCaptionTrack) -> Result<(), String> {
        let captions = self.captions_mut();
        let index = captions.find(&input.id)?;
        let track = &mut captions.tracks[index];
        if track.locked
            && (input.name.is_some()
                || input.language.is_some()
                || input.enabled.is_some()
                || input.style.is_some())
        {
            return Err(format!("caption track {:?} is locked", input.id));
        }
        if let Some(name) = input.name {
            track.name = name;
        }
        if let Some(language) = input.language {
            track.language = language;
        }
        if let Some(enabled) = input.enabled {
            track.enabled = enabled;
        }
        if let Some(locked) = input.locked {
            track.locked = locked;
        }
        if let Some(style) = input.style {
            track.style = Style {
                size: style.size.unwrap_or(track.style.size),
                font: match style.font {
                    Some(font) if font.is_empty() => None,
                    Some(font) => Some(font),
                    None => track.style.font.clone(),
                },
                fill: style.fill.unwrap_or_else(|| track.style.fill.clone()),
                background: style
                    .background
                    .unwrap_or_else(|| track.style.background.clone()),
                align: style.align.unwrap_or(track.style.align),
                anchor: style.anchor.unwrap_or(track.style.anchor),
                margin: style.margin.unwrap_or(track.style.margin),
            };
        }
        self.validate_captions()
    }

    pub(crate) fn remove_caption_track(&mut self, id: &str) -> Result<(), String> {
        self.caption_track_mut(id)?;
        let captions = self.captions_mut();
        let index = captions.find(id)?;
        captions.tracks.remove(index);
        if captions.tracks.is_empty() {
            self.captions = None;
        }
        Ok(())
    }

    pub(crate) fn add_caption(&mut self, input: AddCaption) -> Result<(), String> {
        let track = self.caption_track_mut(&input.track)?;
        track.cues.push(Cue {
            id: input.id,
            start: input.start,
            end: input.end,
            text: input.text,
        });
        track.cues.sort_by_key(|cue| cue.start);
        self.validate_captions()
    }

    pub(crate) fn set_caption(&mut self, input: SetCaption) -> Result<(), String> {
        let track = self.caption_track_mut(&input.track)?;
        let index = track.find(&input.id)?;
        let cue = &mut track.cues[index];
        if let Some(start) = input.start {
            cue.start = start;
        }
        if let Some(end) = input.end {
            cue.end = end;
        }
        if let Some(text) = input.text {
            cue.text = text;
        }
        track.cues.sort_by_key(|cue| cue.start);
        self.validate_captions()
    }

    pub(crate) fn split_caption(
        &mut self,
        track: &str,
        id: &str,
        frame: u32,
        new_id: String,
    ) -> Result<(), String> {
        let track = self.caption_track_mut(track)?;
        let index = track.find(id)?;
        let cue = &mut track.cues[index];
        if frame <= cue.start || frame >= cue.end {
            return Err("split frame must be strictly inside the caption".into());
        }
        let right = Cue {
            id: new_id,
            start: frame,
            end: cue.end,
            text: cue.text.clone(),
        };
        cue.end = frame;
        track.cues.insert(index + 1, right);
        self.validate_captions()
    }

    pub(crate) fn merge_caption_with_next(&mut self, track: &str, id: &str) -> Result<(), String> {
        let track = self.caption_track_mut(track)?;
        let index = track.find(id)?;
        let next = track
            .cues
            .get(index + 1)
            .ok_or("No next cue on the selected caption track")?;
        let text = format!("{}\n{}", track.cues[index].text, next.text);
        validate_text(&text)?;
        let end = next.end;
        track.cues[index].end = end;
        track.cues[index].text = text;
        track.cues.remove(index + 1);
        Ok(())
    }

    pub(crate) fn duplicate_caption(
        &mut self,
        track: String,
        id: &str,
        new_id: String,
        start: u32,
    ) -> Result<(), String> {
        let source_track = self.caption_track(&track)?;
        let cue = &source_track.cues[source_track.find(id)?];
        let end = start
            .checked_add(cue.end - cue.start)
            .ok_or("Caption copy is outside the timeline")?;
        self.add_caption(AddCaption {
            track,
            id: new_id,
            start,
            end,
            text: cue.text.clone(),
        })
    }

    pub(crate) fn remove_caption(&mut self, track: &str, id: &str) -> Result<(), String> {
        let track = self.caption_track_mut(track)?;
        let index = track.find(id)?;
        track.cues.remove(index);
        Ok(())
    }

    pub(crate) fn import_captions(&mut self, input: ImportCaptions) -> Result<(), String> {
        let timeline = self.require_timeline()?;
        let mut cues = sidecar::parse(input.format, &input.source, timeline.fps)?;
        cues.sort_by_key(|cue| cue.start);
        self.captions_mut().tracks.push(Track {
            id: input.track,
            name: input.name,
            language: input.language,
            enabled: true,
            locked: false,
            style: Style::default(),
            cues,
        });
        self.validate_captions()
    }

    pub fn export_captions(&self, track: &str, format: CaptionFormat) -> Result<String, String> {
        let timeline = self.require_timeline()?;
        let track = self.caption_track(track)?;
        sidecar::write(format, &track.cues, timeline.fps)
    }
}

#[cfg(test)]
mod tests;
