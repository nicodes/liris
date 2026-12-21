use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, valid_layer_id};

pub mod presets;

const MAX_LABEL_EDIT: usize = 128;

macro_rules! label_colors {
    ($( $variant:ident => ($key:literal, $title:literal, $color:literal) ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
        #[serde(rename_all="lowercase")]
        pub(crate) enum ClipLabel { $($variant),+ }

        impl ClipLabel {
            fn parse(name: &str) -> Result<Self,String> {
                match name {
                    $($key => Ok(Self::$variant),)+
                    _ => Err("Unknown clip label. Use a named editorial label or none".into()),
                }
            }
        }

        pub(super) fn palette() -> Value {
            json!([$( {"id":$key,"name":$title,"color":$color} ),+])
        }
    }
}

label_colors! {
    Violet => ("violet","Violet","#9968d6"),
    Iris => ("iris","Iris","#7b78d9"),
    Caribbean => ("caribbean","Caribbean","#38a99f"),
    Lavender => ("lavender","Lavender","#b591d2"),
    Cerulean => ("cerulean","Cerulean","#539ad0"),
    Forest => ("forest","Forest","#54836a"),
    Rose => ("rose","Rose","#d9778c"),
    Mango => ("mango","Mango","#df9e50"),
    Purple => ("purple","Purple","#8c69b8"),
    Blue => ("blue","Blue","#638fe0"),
    Teal => ("teal","Teal","#45a9ba"),
    Magenta => ("magenta","Magenta","#cb68a6"),
    Tan => ("tan","Tan","#bc9576"),
    Green => ("green","Green","#7bb471"),
    Brown => ("brown","Brown","#a67c68"),
    Yellow => ("yellow","Yellow","#d2b14e"),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetClipLabel {
    clips: Vec<String>,
    label: LabelChoice,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LabelChoice {
    Color(ClipLabel),
    Clear(()),
}

enum Target {
    Video(usize),
    Audio(usize),
}

impl Document {
    pub(crate) fn set_clip_label(&mut self, edit: SetClipLabel) -> Result<(), String> {
        self.require_timeline()?;
        let label = match edit.label {
            LabelChoice::Color(label) => Some(label),
            LabelChoice::Clear(()) => None,
        };
        if edit.clips.is_empty() || edit.clips.len() > MAX_LABEL_EDIT {
            return Err(format!(
                "Supply 1–{MAX_LABEL_EDIT} distinct timeline clip IDs"
            ));
        }
        let mut ids = HashSet::new();
        let mut targets = Vec::with_capacity(edit.clips.len());
        for reference in &edit.clips {
            let (kind, id) = reference
                .split_once(':')
                .ok_or("Use video:ID or audio:ID for each clip")?;
            if !valid_layer_id(id) || !ids.insert(reference) {
                return Err(format!("Invalid or repeated timeline clip {reference:?}"));
            }
            match kind {
                "video" => {
                    self.require_root_layer(id, "label")?;
                    let index = self.unlocked_index(id)?;
                    let layer = &self.layers[index];
                    if layer.span.is_none() || layer.guide || layer.adjustment.is_some() {
                        return Err(format!("{reference:?} is not a timed picture clip"));
                    }
                    if layer.editorial_label != label {
                        targets.push(Target::Video(index));
                    }
                }
                "audio" => {
                    let audio = self
                        .audio
                        .as_ref()
                        .ok_or("The timeline has no audio clips")?;
                    let (index, current) = audio.clip_label_target(id)?;
                    if current != label {
                        targets.push(Target::Audio(index));
                    }
                }
                _ => return Err("Use video:ID or audio:ID for each clip".into()),
            }
        }
        if targets.is_empty() {
            return Err("The selected clips already have the requested label state".into());
        }
        for target in targets {
            match target {
                Target::Video(index) => self.layers[index].editorial_label = label,
                Target::Audio(index) => self
                    .audio
                    .as_mut()
                    .expect("checked Audio clip")
                    .set_clip_editorial_label(index, label),
            }
        }
        Ok(())
    }

    /// Returns labelled timeline instances, retaining a precise native clip reference.
    pub fn read_clip_labels(
        &self,
        label: Option<&str>,
        kind: Option<&str>,
    ) -> Result<Value, String> {
        if !matches!(kind, None | Some("video" | "audio")) {
            return Err("Choose video or audio for the clip kind".into());
        }
        let requested = label
            .map(|name| {
                if name == "none" {
                    Ok(None)
                } else {
                    ClipLabel::parse(name).map(Some)
                }
            })
            .transpose()?;
        let timeline = self.require_timeline()?;
        let (pictures, sound) = self.assigned_video_lanes(timeline)?;
        let filter = |value| requested.is_none_or(|label| label == value);
        let mut results = Vec::new();
        if kind != Some("audio") {
            let layers: HashMap<_, _> = self
                .layers
                .iter()
                .map(|layer| (layer.id.as_str(), layer))
                .collect();
            for item in pictures {
                let layer = layers[item.id];
                if layer.guide || layer.adjustment.is_some() || !filter(item.label) {
                    continue;
                }
                results.push((item.start,0,item.lane,item.id,json!({
                    "ref":format!("video:{}",item.id),"kind":"video","id":item.id,"name":layer.name.as_deref().unwrap_or(item.id),
                    "label":item.label,"lane":item.lane,"start_frame":item.start,"end_frame":item.end,
                    "locked":item.locked||item.track_locked,"visible":item.visible,
                })));
            }
        }
        if kind != Some("video") {
            for item in sound {
                if !filter(item.label) {
                    continue;
                }
                results.push((item.start,1,item.lane,item.id,json!({
                    "ref":format!("audio:{}",item.id),"kind":"audio","id":item.id,"name":item.name.unwrap_or(item.id),
                    "label":item.label,"lane":item.lane,"start_frame":item.start,"end_frame":item.end,
                    "start_sample":item.sample_start,"end_sample":item.sample_end,
                    "locked":item.locked||item.track_locked,"muted":item.muted,"linked_layer":item.linked_layer,"outside_picture_timeline":item.start>=timeline.frames,
                })));
            }
        }
        results.sort_by_key(|(frame, kind, lane, id, _)| (*frame, *kind, *lane, *id));
        let clips = results
            .into_iter()
            .map(|(_, _, _, _, item)| item)
            .collect::<Vec<_>>();
        let ids = clips
            .iter()
            .map(|item| item["ref"].as_str().expect("clip reference"))
            .collect::<Vec<_>>();
        Ok(json!({
            "order":"start frame, picture before sound, lane, ID", "ids":ids,"clips":clips,
            "matched":clips.len(),"palette":self.clip_label_palette(),
        }))
    }
}
