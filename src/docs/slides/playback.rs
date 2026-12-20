use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Slide};

pub(super) mod av;
mod painter;
pub use av::SLIDE_AV_MAX_BYTES;
pub(crate) use av::SlideAvEdit;
pub use painter::SlideTimingEdit;

const MAX_EFFECTS: usize = 32;
const MAX_DURATION_MS: u32 = 10_000;
const MAX_SLIDE_MS: u32 = 600_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum TransitionKind {
    #[default]
    None,
    Fade,
    WipeLeft,
    WipeRight,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Transition {
    pub(super) kind: TransitionKind,
    pub(super) duration_ms: u32,
    pub(super) on_click: bool,
    pub(super) advance_after_ms: Option<u32>,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::None,
            duration_ms: 0,
            on_click: true,
            advance_after_ms: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Start {
    #[default]
    OnClick,
    WithPrevious,
    AfterPrevious,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum EffectKind {
    Appear,
    FadeIn,
    FadeOut,
    Pulse,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Effect {
    pub(super) object: String,
    pub(super) kind: EffectKind,
    #[serde(default)]
    pub(super) start: Start,
    #[serde(default)]
    pub(super) delay_ms: u32,
    pub(super) duration_ms: u32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Playback {
    pub(super) transition: Transition,
    pub(super) effects: Vec<Effect>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Event<'a> {
    pub(super) object: &'a str,
    pub(super) kind: EffectKind,
    pub(super) group: usize,
    pub(super) at_ms: u32,
    pub(super) duration_ms: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Pose {
    pub(super) opacity: f32,
    pub(super) scale: f32,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            scale: 1.0,
        }
    }
}

impl Playback {
    pub(super) fn is_default(&self) -> bool {
        self.effects.is_empty()
            && self.transition.kind == TransitionKind::None
            && self.transition.on_click
            && self.transition.advance_after_ms.is_none()
            && self.transition.duration_ms == 0
    }

    pub(super) fn validate(&self, slide: &Slide) -> Result<(), String> {
        let t = &self.transition;
        if t.duration_ms > MAX_DURATION_MS
            || (t.kind == TransitionKind::None && t.duration_ms != 0)
            || t.advance_after_ms
                .is_some_and(|time| !(100..=MAX_SLIDE_MS).contains(&time))
            || (!t.on_click && t.advance_after_ms.is_none())
        {
            return Err("invalid slide transition duration or advance timing".into());
        }
        if self.effects.len() > MAX_EFFECTS {
            return Err("a slide supports up to 32 effects".into());
        }
        for effect in &self.effects {
            if !slide
                .objects
                .iter()
                .any(|object| object.id == effect.object)
            {
                return Err(format!(
                    "slide effect targets an unknown object {:?}",
                    effect.object
                ));
            }
            if effect.duration_ms > MAX_DURATION_MS
                || effect.delay_ms > MAX_DURATION_MS
                || (effect.kind == EffectKind::Appear && effect.duration_ms != 0)
                || (effect.kind != EffectKind::Appear && effect.duration_ms == 0)
            {
                return Err("effect timing requires a delay of 0–10000 ms and duration of 1–10000 ms (0 ms for appear)".into());
            }
        }
        Ok(())
    }

    pub(super) fn events(&self) -> Vec<Event<'_>> {
        let mut group = 0;
        let mut start = 0;
        let mut end = 0;
        self.effects
            .iter()
            .map(|effect| {
                let prior = match effect.start {
                    Start::OnClick => {
                        group += 1;
                        0
                    }
                    Start::WithPrevious => start,
                    Start::AfterPrevious => end,
                };
                start = prior + effect.delay_ms;
                end = start + effect.duration_ms;
                Event {
                    object: &effect.object,
                    kind: effect.kind,
                    group,
                    at_ms: start,
                    duration_ms: effect.duration_ms,
                }
            })
            .collect()
    }

    pub(super) fn groups(&self) -> Vec<u32> {
        let mut groups = vec![0];
        for event in self.events() {
            if event.group == groups.len() {
                groups.push(0);
            }
            groups[event.group] = groups[event.group].max(event.at_ms + event.duration_ms);
        }
        groups
    }

    pub(super) fn sample_duration(&self) -> u32 {
        let groups = self.groups();
        groups.iter().sum::<u32>() + (groups.len().saturating_sub(1) as u32) * 250
    }

    pub(super) fn sample(&self, time_ms: u32) -> BTreeMap<&str, Pose> {
        let groups = self.groups();
        let mut offset = 0;
        let offsets: Vec<_> = groups
            .iter()
            .map(|duration| {
                let at = offset;
                offset += *duration + 250;
                at
            })
            .collect();
        let events = self.events();
        let mut poses = BTreeMap::new();
        for e in &events {
            if e.kind != EffectKind::Pulse {
                poses.entry(e.object).or_insert(Pose {
                    opacity: if matches!(e.kind, EffectKind::Appear | EffectKind::FadeIn) {
                        0.0
                    } else {
                        1.0
                    },
                    ..Pose::default()
                });
            }
        }
        for event in events {
            let start = offsets[event.group] + event.at_ms;
            if time_ms < start {
                continue;
            }
            let time = time_ms - start;
            let factor = if event.duration_ms == 0 {
                1.0
            } else {
                (time as f32 / event.duration_ms as f32).min(1.0)
            };
            let pose = poses.entry(event.object).or_default();
            match event.kind {
                EffectKind::Appear | EffectKind::FadeIn => pose.opacity = factor,
                EffectKind::FadeOut => pose.opacity = 1.0 - factor,
                EffectKind::Pulse => pose.scale = 1.0 + 0.10 * (1.0 - (factor * 2.0 - 1.0).abs()),
            }
        }
        poses
    }
}

impl Document {
    pub(crate) fn set_slide_playback(
        &mut self,
        id: &str,
        playback: Playback,
    ) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let index = deck.index(id)?;
        let slide = &mut deck.slides[index];
        playback.validate(slide)?;
        slide.playback = playback;
        Ok(())
    }

    /// Reads a slide's presentation settings and its click-relative event groups.
    pub fn read_slide_playback(&self, id: &str) -> Result<Value, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(id)?];
        let h = &slide.playback;
        Ok(
            json!({"slide":id,"playback":h,"events":h.events(),"group_duration_ms":h.groups(),"clips":av::clips(slide)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PowerPointFormat, SlideGifOptions};

    fn deck() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"opening","layout":"blank"}),
            json!({"op":"add_slide","id":"build","layout":"blank","after":"opening"}),
            json!({"op":"edit_slide_media","edit":{
                "kind":"set-chart","slide":"build","id":"chart",
                "chart":{"categories":["Mar","Apr"],"series":[{"name":"North","values":[4,8]}]}}}),
            json!({"op":"set_slide_playback","id":"build","playback":{
                "transition":{"kind":"fade","duration_ms":450,"on_click":false,"advance_after_ms":1800},
                "effects":[{"object":"chart","kind":"fade-in","start":"on-click","duration_ms":360},
                {"object":"chart","kind":"pulse","start":"after-previous","delay_ms":120,"duration_ms":480}]
            }}),
        ]).unwrap();
        doc
    }

    #[test]
    fn slide_playback_builds_and_scales_deterministically() {
        let doc = deck();
        let slide = &doc.docs.as_ref().unwrap().deck.as_ref().unwrap().slides[1];
        assert_eq!(slide.playback.groups(), vec![0, 960]);
        assert_eq!(slide.playback.sample(200)["chart"].opacity, 0.0);
        assert_eq!(slide.playback.sample(430)["chart"].opacity, 0.5);
        assert_eq!(slide.playback.sample(970)["chart"].scale, 1.1);
        assert_eq!(slide.playback.sample(1500)["chart"].scale, 1.0);
        let opt = SlideGifOptions {
            width: 160,
            seconds_per_slide: 1.0,
            sample_fps: Some(10),
            once: true,
            ..Default::default()
        };
        let info = doc.slide_gif_info(opt).unwrap();
        assert_eq!((info.width, info.height, info.frames), (160, 90, 28));
        let gif = doc.export_slides_gif(opt).unwrap();
        assert_eq!(gif, doc.export_slides_gif(opt).unwrap());
    }

    #[test]
    fn slide_playback_roundtrips_powerpoint_and_removes_dead_targets() {
        let mut doc = deck();
        doc.edit(&[json!({
            "op":"set_slide_playback","id":"opening","playback":{
                "transition":{"kind":"wipe-left","duration_ms":0}
            }
        })])
        .unwrap();
        let file = doc
            .export_powerpoint(false, PowerPointFormat::Presentation)
            .unwrap();
        let reopened = Document::from_pptx(&file).unwrap();
        assert_eq!(
            doc.read_slide_playback("opening").unwrap()["playback"],
            reopened.read_slide_playback("slide-1").unwrap()["playback"]
        );
        assert_eq!(
            doc.read_slide_playback("build").unwrap()["playback"],
            reopened.read_slide_playback("slide-2").unwrap()["playback"]
        );
        doc.edit(&[json!({"op":"edit_slide_media","edit":{"kind":"remove-object","slide":"build","id":"chart"}})]).unwrap();
        assert_eq!(
            doc.read_slide_playback("build").unwrap()["events"],
            json!([])
        );
    }
}
