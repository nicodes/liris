use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::audio_keys::audio_levels;
use crate::{Document, ProjectError, ProjectFile, Snapshot};

pub const MAX_LEVEL_CONTROLS: usize = 16;
pub const MAX_LEVEL_CONTROL_ROWS: usize = 8192;
const MAX_LINK_VALUE: f64 = 1_000_000.0;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LevelControl {
    pub name: String,
    pub from: u32,
    pub fps: f64,
    pub levels: Vec<[f64; 3]>,
}

impl LevelControl {
    fn validate(&self, frames: u32) -> Result<(), String> {
        validate_name(&self.name)?;
        if !(1.0..=240.0).contains(&self.fps)
            || self.levels.is_empty()
            || self.levels.len() > super::audio_keys::AUDIO_KEY_MAX_FRAMES as usize
            || u64::from(self.from) + self.levels.len() as u64 > u64::from(frames)
        {
            return Err(
                "Audio level control samples must fit the saved timeline frame range".into(),
            );
        }
        if !self
            .levels
            .iter()
            .flatten()
            .all(|value| valid_level(*value))
        {
            return Err("Audio level samples must be between 0 and 100 percent".into());
        }
        Ok(())
    }

    fn at(&self, frame: u32, channel: usize) -> f64 {
        let offset = (frame.saturating_sub(self.from) as usize).min(self.levels.len() - 1);
        self.levels[offset][channel]
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum LevelProperty {
    X,
    Y,
    Opacity,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LevelLink {
    pub control: String,
    pub channel: super::audio_keys::AudioKeyChannel,
    pub silence: f64,
    pub full: f64,
}

impl LevelLink {
    pub(super) fn validate(&self, doc: &Document, property: LevelProperty) -> Result<(), String> {
        if !doc.level_controls.contains_key(&self.control) {
            return Err(format!("Unknown audio level control {:?}", self.control));
        }
        let range = if property == LevelProperty::Opacity {
            0.0..=1.0
        } else {
            -MAX_LINK_VALUE..=MAX_LINK_VALUE
        };
        if !range.contains(&self.silence) || !range.contains(&self.full) {
            return Err(format!(
                "Level link endpoints for {property:?} must be within {range:?}"
            ));
        }
        Ok(())
    }

    pub(super) fn value(&self, doc: &Document, frame: u32) -> f64 {
        let amount = doc.level_controls[&self.control].at(frame, self.channel.index()) / 100.0;
        self.silence * (1.0 - amount) + self.full * amount
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LevelCapture {
    pub id: String,
    pub name: String,
    pub from: u32,
    pub until: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum LevelControlEdit {
    Capture(LevelCapture),
    Rename {
        id: String,
        name: String,
    },
    Remove {
        id: String,
    },
    Sample {
        id: String,
        frame: u32,
        channel: super::audio_keys::AudioKeyChannel,
        value: f64,
    },
    Link {
        layer: String,
        property: LevelProperty,
        link: LevelLink,
        #[serde(default)]
        replace: bool,
    },
    Unlink {
        layer: String,
        property: LevelProperty,
    },
}

fn valid_level(value: f64) -> bool {
    (0.0..=100.0).contains(&value)
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 160 || name.chars().any(char::is_control) {
        return Err(
            "Audio level control name must contain 1–160 bytes without control characters".into(),
        );
    }
    Ok(())
}

impl ProjectFile {
    pub fn read_level_controls(&self, expected: u64) -> Result<Value, ProjectError> {
        let snapshot = self.level_snapshot(expected)?;
        let links: std::collections::BTreeMap<_, _> = snapshot
            .document
            .expressions
            .iter()
            .filter(|(_, expression)| expression.has_level_links())
            .map(|(id, expression)| (id, expression.level_links()))
            .collect();
        Ok(
            json!({"revision":snapshot.revision,"controls":snapshot.document.level_controls.as_ref(),"links":links}),
        )
    }

    pub fn preview_level_control(
        &self,
        expected: u64,
        capture: &LevelCapture,
    ) -> Result<LevelControl, ProjectError> {
        let snapshot = self.level_snapshot(expected)?;
        snapshot
            .document
            .prepare_level_control(capture)
            .map_err(ProjectError::InvalidEdit)
    }

    fn level_snapshot(&self, expected: u64) -> Result<Snapshot, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != expected {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        Ok(snapshot)
    }
}

impl Document {
    fn prepare_level_control(&self, capture: &LevelCapture) -> Result<LevelControl, String> {
        if !crate::valid_layer_id(&capture.id) || capture.id.len() > 64 {
            return Err(
                "Audio level control requires a stable ID of at most 64 ASCII characters".into(),
            );
        }
        validate_name(&capture.name)?;
        if self.level_controls.contains_key(&capture.id) {
            return Err(format!(
                "Audio level control {:?} already exists",
                capture.id
            ));
        }
        let timeline = self.require_timeline()?;
        let rows = capture.until.saturating_sub(capture.from) as usize;
        let total: usize = self
            .level_controls
            .values()
            .map(|control| control.levels.len())
            .sum();
        if self.level_controls.len() >= MAX_LEVEL_CONTROLS
            || rows > MAX_LEVEL_CONTROL_ROWS.saturating_sub(total)
        {
            return Err("Audio level control count or sample budget exceeded".into());
        }
        let levels = audio_levels(self, capture.from..capture.until, true)?;
        Ok(LevelControl {
            name: capture.name.clone(),
            from: capture.from,
            fps: timeline.fps,
            levels,
        })
    }

    pub(crate) fn edit_level_controls(&mut self, edit: LevelControlEdit) -> Result<(), String> {
        match edit {
            LevelControlEdit::Capture(capture) => {
                let control = self.prepare_level_control(&capture)?;
                std::sync::Arc::make_mut(&mut self.level_controls).insert(capture.id, control);
            }
            LevelControlEdit::Rename { id, name } => {
                validate_name(&name)?;
                self.level_control_mut(&id)?.name = name;
            }
            LevelControlEdit::Remove { id } => {
                if self
                    .expressions
                    .values()
                    .any(|expression| expression.uses_control(&id))
                {
                    return Err(format!(
                        "Audio level control {id:?} is in use. Unlink its properties before removing it."
                    ));
                }
                std::sync::Arc::make_mut(&mut self.level_controls)
                    .remove(&id)
                    .ok_or_else(|| format!("Unknown audio level control {id:?}"))?;
            }
            LevelControlEdit::Sample {
                id,
                frame,
                channel,
                value,
            } => {
                if !valid_level(value) {
                    return Err("Audio level sample must be between 0 and 100 percent".into());
                }
                let control = self.level_control_mut(&id)?;
                let sample = frame
                    .checked_sub(control.from)
                    .and_then(|offset| control.levels.get_mut(offset as usize))
                    .ok_or("This frame is outside the stored audio level range")?;
                sample[channel.index()] = value;
            }
            LevelControlEdit::Link {
                layer,
                property,
                link,
                replace,
            } => {
                self.unlocked_index(&layer)?;
                self.require_root_layer(&layer, "link audio levels to")?;
                link.validate(self, property)?;
                let state = std::sync::Arc::make_mut(&mut self.expressions)
                    .entry(layer)
                    .or_default();
                state.link_level(property, link, replace)?;
            }
            LevelControlEdit::Unlink { layer, property } => {
                self.unlocked_index(&layer)?;
                let states = std::sync::Arc::make_mut(&mut self.expressions);
                states
                    .get_mut(&layer)
                    .ok_or("This layer has no audio level links")?
                    .unlink_level(property)?;
                states.retain(|_, state| !state.is_empty());
            }
        }
        self.validate_level_controls()?;
        self.validate_expressions()
    }

    fn level_control_mut(&mut self, id: &str) -> Result<&mut LevelControl, String> {
        std::sync::Arc::make_mut(&mut self.level_controls)
            .get_mut(id)
            .ok_or_else(|| format!("Unknown audio level control {id:?}"))
    }

    pub(crate) fn validate_level_controls(&self) -> Result<(), String> {
        if self.level_controls.is_empty() {
            return Ok(());
        }
        let timeline = self.require_timeline()?;
        if self.level_controls.len() > MAX_LEVEL_CONTROLS
            || self
                .level_controls
                .values()
                .map(|control| control.levels.len())
                .sum::<usize>()
                > MAX_LEVEL_CONTROL_ROWS
        {
            return Err("Audio level control count or sample budget exceeded".into());
        }
        for (id, control) in self.level_controls.iter() {
            if !crate::valid_layer_id(id) || id.len() > 64 {
                return Err(format!("Invalid audio level control ID {id:?}"));
            }
            control.validate(timeline.frames)?;
        }
        Ok(())
    }
}
