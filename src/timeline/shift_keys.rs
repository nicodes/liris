use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Document, KeyProperty, Keyframe};

/// Maximum number of independently selected key channels in one edit.
pub const MAX_SHIFT_DRAW_KEYS: usize = 512;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DrawKeyShift {
    pub id: String,
    pub by: i32,
    keys: Vec<Selection>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    frame: u32,
    property: KeyProperty,
}

#[derive(Debug, Serialize)]
struct KeyMove {
    frame: u32,
    to: u32,
    property: KeyProperty,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Limit {
    Key { frame: u32, property: KeyProperty },
    Boundary { frame: u32 },
}

/// A revision-independent movement plan computed from a particular snapshot.
#[derive(Debug, Serialize)]
pub struct DrawKeyShiftReport {
    pub id: String,
    pub scene: Option<String>,
    pub requested: i32,
    pub applied: i32,
    pub minimum: i32,
    pub maximum: i32,
    minimum_limit: Option<Limit>,
    maximum_limit: Option<Limit>,
    moves: Vec<KeyMove>,
}

fn has(key: &Keyframe, property: KeyProperty) -> bool {
    match property {
        KeyProperty::Shape => key.shape.is_some(),
        _ => property.get(key).is_some(),
    }
}

impl Document {
    /// Previews a common shift for selected Draw key channels in the project
    /// timeline or one owned scene's local timeline.
    pub fn preview_draw_key_shift(
        &self,
        scene: Option<&str>,
        edit: &DrawKeyShift,
    ) -> Result<DrawKeyShiftReport, String> {
        if let Some(scene) = scene {
            let mut report = self
                .draw_scene_scope_for_shift(scene)?
                .plan_draw_key_shift(edit)?;
            report.scene = Some(scene.to_owned());
            return Ok(report);
        }
        self.plan_draw_key_shift(edit)
    }

    fn plan_draw_key_shift(&self, edit: &DrawKeyShift) -> Result<DrawKeyShiftReport, String> {
        let index = self.unlocked_index(&edit.id)?;
        let timeline = self.require_timeline()?;
        let keys = &self.layers[index].keyframes;
        if edit.keys.is_empty() || edit.keys.len() > MAX_SHIFT_DRAW_KEYS {
            return Err(format!(
                "Select 1 to {MAX_SHIFT_DRAW_KEYS} Draw key channels"
            ));
        }
        let selected: BTreeSet<_> = edit.keys.iter().copied().collect();
        if selected.len() != edit.keys.len() {
            return Err("Draw key selection contains a duplicate channel and frame".into());
        }
        let channels: BTreeSet<_> = selected.iter().map(|key| key.property).collect();
        if channels.contains(&KeyProperty::Shape) && keys.iter().any(|key| !key.hints.is_empty()) {
            return Err("Shape keys with authored shape hints cannot be shifted together".into());
        }

        let mut minimum = i32::MIN;
        let mut maximum = i32::MAX;
        let (mut minimum_limit, mut maximum_limit) = (None, None);
        let mut stationary = BTreeMap::new();
        for property in channels {
            let frames: Vec<_> = keys
                .iter()
                .filter(|key| {
                    has(key, property)
                        && !selected.contains(&Selection {
                            frame: key.frame,
                            property,
                        })
                })
                .map(|key| key.frame)
                .collect();
            stationary.insert(property, frames);
        }
        for key in &selected {
            timeline.require_frame(key.frame)?;
            let index = keys
                .binary_search_by_key(&key.frame, |candidate| candidate.frame)
                .ok()
                .filter(|&index| has(&keys[index], key.property))
                .ok_or_else(|| {
                    format!(
                        "Layer {:?} has no {} key at frame {}",
                        edit.id,
                        key.property.name(),
                        key.frame
                    )
                })?;
            let frame = keys[index].frame;
            let neighbors = &stationary[&key.property];
            let after = neighbors.partition_point(|&other| other < frame);
            let previous = after.checked_sub(1).map(|i| neighbors[i]);
            let next = neighbors.get(after).copied();
            let first = previous.map_or(0, |other| other + 1);
            let last = next.map_or(timeline.frames - 1, |other| other - 1);
            let lower = first as i32 - frame as i32;
            let upper = last as i32 - frame as i32;
            let property = key.property;
            if lower > minimum {
                minimum = lower;
                minimum_limit =
                    Some(
                        previous.map_or(Limit::Boundary { frame: first }, |frame| Limit::Key {
                            frame,
                            property,
                        }),
                    );
            }
            if upper < maximum {
                maximum = upper;
                maximum_limit =
                    Some(
                        next.map_or(Limit::Boundary { frame: last }, |frame| Limit::Key {
                            frame,
                            property,
                        }),
                    );
            }
        }
        let applied = edit.by.clamp(minimum, maximum);
        let moves: Vec<_> = selected
            .into_iter()
            .map(|key| KeyMove {
                frame: key.frame,
                to: key.frame.saturating_add_signed(applied),
                property: key.property,
            })
            .collect();
        for movement in &moves {
            if applied != 0
                && matches!(movement.property, KeyProperty::X | KeyProperty::Y)
                && keys.iter().any(|key| {
                    key.motion_path.as_ref().is_some_and(|path| {
                        key.frame <= movement.frame.max(movement.to)
                            && key.frame + path.duration() >= movement.frame.min(movement.to)
                    })
                })
            {
                return Err("Cannot shift position keys through an authored motion path".into());
            }
        }
        Ok(DrawKeyShiftReport {
            id: edit.id.clone(),
            scene: None,
            requested: edit.by,
            applied,
            minimum,
            maximum,
            minimum_limit,
            maximum_limit,
            moves,
        })
    }

    pub(crate) fn shift_draw_keys(&mut self, edit: DrawKeyShift) -> Result<(), String> {
        let report = self.plan_draw_key_shift(&edit)?;
        if report.applied == 0 {
            return Err("The selected Draw keys cannot move in that direction".into());
        }
        let index = self.unlocked_index(&report.id)?;
        let layer = &mut self.layers[index];
        let mut keys: BTreeMap<_, _> = layer
            .keyframes
            .iter()
            .cloned()
            .map(|key| (key.frame, key))
            .collect();
        let mut moved = Vec::with_capacity(report.moves.len());
        for movement in report.moves {
            let key = keys.get_mut(&movement.frame).expect("planned key exists");
            let mut part = Keyframe {
                frame: movement.to,
                ..Default::default()
            };
            let property = movement.property;
            match property {
                KeyProperty::Shape => part.shape = key.shape.clone(),
                _ => *property.target(&mut part) = property.get(key),
            }
            if let Some(curve) = key
                .easing
                .as_deref()
                .and_then(|easing| property.curve(easing).as_ref().cloned())
            {
                *property.curve_mut(part.easing.get_or_insert_with(Default::default)) = Some(curve);
            }
            key.remove(property)?;
            moved.push(part);
        }
        keys.retain(|_, key| !key.is_empty());
        for part in moved {
            let frame = part.frame;
            if let Some(key) = keys.get_mut(&frame) {
                key.merge(part);
            } else {
                keys.insert(frame, part);
            }
        }
        layer.keyframes = keys.into_values().collect();
        layer.shape_cache.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rejects_shifting_position_through_motion_path_without_touching_the_track() {
        let mut document = Document::new(144, 96).unwrap();
        document.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":9}),
            json!({"op":"create","kind":"rectangle","id":"marker","x":8,"y":8,"width":12,"height":10,"fill":"#c84c36"}),
            json!({"op":"set_key","id":"marker","frame":3,"x":30,"rotation":12}),
            json!({"op":"set_motion_path","id":"marker","from":1,"to":7,"d":"M 8 8 L 66 8"}),
        ]).unwrap();
        let before = document.inspect()["layers"][0].clone();
        let edit: DrawKeyShift = serde_json::from_value(
            json!({"id":"marker","by":2,"keys":[{"frame":3,"property":"x"}]}),
        )
        .unwrap();
        assert!(
            document
                .preview_draw_key_shift(None, &edit)
                .unwrap_err()
                .contains("motion path")
        );
        assert!(document.shift_draw_keys(edit).is_err());
        assert_eq!(document.inspect()["layers"][0], before);
    }
}
