//! Project-local names for ordered, target-independent raster adjustments.

use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, de};

use crate::{Change, Document, raster::Adjustment};

pub const MAX_ACTIONS: usize = 16;
pub const MAX_STEPS: usize = 12;
pub const MAX_PIXEL_STEPS: u64 = crate::raster::MAX_RASTER_EDIT_PIXELS;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Exposure { stops: f64 },
    Posterize { levels: u16 },
    Threshold { level: u8 },
    Desaturate {},
    Invert {},
}

impl Step {
    fn adjustment(self) -> Adjustment {
        match self {
            Self::Exposure { stops } => Adjustment::Exposure { stops },
            Self::Posterize { levels } => Adjustment::Posterize { levels },
            Self::Threshold { level } => Adjustment::Threshold { level },
            Self::Desaturate {} => Adjustment::Desaturate {},
            Self::Invert {} => Adjustment::Invert {},
        }
    }
}

fn bounded<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(
    source: D,
) -> Result<Vec<T>, D::Error> {
    struct Limited<T, const N: usize>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>, const N: usize> de::Visitor<'de> for Limited<T, N> {
        type Value = Vec<T>;

        fn expecting(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(fmt, "at most {N} items")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut source: A) -> Result<Vec<T>, A::Error> {
            let mut values = Vec::with_capacity(source.size_hint().unwrap_or(0).min(N));
            while values.len() < N {
                match source.next_element()? {
                    Some(next) => values.push(next),
                    None => return Ok(values),
                }
            }
            if source.next_element::<de::IgnoredAny>()?.is_some() {
                return Err(de::Error::invalid_length(N + 1, &self));
            }
            Ok(values)
        }
    }

    source.deserialize_seq(Limited::<T, N>(std::marker::PhantomData))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub version: u8,
    pub id: String,
    pub name: String,
    #[serde(deserialize_with = "bounded::<_, _, MAX_STEPS>")]
    pub steps: Vec<Step>,
}

impl Definition {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 || !crate::valid_layer_id(&self.id) || self.id.len() > 48 {
            return Err("Use Photo action version 1 and an ID of at most 48 bytes".into());
        }
        if self.name.trim() != self.name
            || self.name.is_empty()
            || self.name.len() > 96
            || self.name.chars().any(char::is_control)
        {
            return Err("A Photo action name takes 1 to 96 bytes without surrounding space".into());
        }
        if !(1..=MAX_STEPS).contains(&self.steps.len()) {
            return Err(format!("A Photo action requires 1 to {MAX_STEPS} steps"));
        }
        for (index, step) in self.steps.iter().enumerate() {
            step.adjustment()
                .validate()
                .map_err(|error| format!("Photo action step {}: {error}", index + 1))?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct Library(
    #[serde(deserialize_with = "bounded::<_, _, MAX_ACTIONS>")] Vec<Definition>,
);

impl Library {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.0.len() > MAX_ACTIONS {
            return Err(format!(
                "A project can save up to {MAX_ACTIONS} Photo actions"
            ));
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for action in &self.0 {
            action.validate()?;
            if !ids.insert(action.id.as_str()) || !names.insert(action.name.to_lowercase()) {
                return Err("Photo action IDs and names must be unique".into());
            }
        }
        Ok(())
    }
}

pub enum Edit {
    Save { action: Definition, replace: bool },
    Remove { id: String },
    Replay { id: String, target: String },
}

impl Document {
    pub fn photo_action_definitions(&self) -> &[Definition] {
        &self.photo_actions.0
    }

    pub fn photo_action_definition(&self, id: &str) -> Result<&Definition, String> {
        self.photo_action_definitions()
            .iter()
            .find(|action| action.id == id)
            .ok_or_else(|| format!("Unknown Photo action {id:?}"))
    }

    fn photo_action_target(&self, target: &str) -> Result<&crate::raster::Raster, String> {
        let index = self.unlocked_index(target)?;
        let raster = self.layers[index]
            .raster
            .as_ref()
            .ok_or("Choose an editable raster layer")?;
        raster.require_editable_pixels()?;
        Ok(raster)
    }

    pub fn photo_action_target_png(&self, target: &str) -> Result<&[u8], String> {
        let raster = self.photo_action_target(target)?;
        self.asset_png(&raster.asset)
            .ok_or_else(|| "Missing raster pixels for Photo action".into())
    }

    /// Evaluates a candidate with the same atomic edit pass and pixel budget as replay.
    pub fn preview_photo_action(&self, id: &str, target: &str) -> Result<Self, String> {
        let raster = self.photo_action_target(target)?;
        let action = self.photo_action_definition(id)?;
        if raster.pixels() > MAX_PIXEL_STEPS / action.steps.len() as u64 {
            return Err(format!(
                "Photo action exceeds {MAX_PIXEL_STEPS} adjusted source pixels"
            ));
        }
        self.edited_changes(action.steps.iter().map(|step| {
            Ok(Change::Adjust {
                id: target.into(),
                adjustment: step.adjustment(),
            })
        }))
    }

    pub(crate) fn apply_photo_action_edit(&self, edit: Edit) -> Result<Self, String> {
        let mut candidate = self.clone();
        match edit {
            Edit::Save { action, replace } => {
                let list = &mut Arc::make_mut(&mut candidate.photo_actions).0;
                if let Some(current) = list.iter_mut().find(|item| item.id == action.id) {
                    if !replace {
                        return Err("Confirm replacement of the existing Photo action".into());
                    }
                    *current = action;
                } else {
                    if replace {
                        return Err("The Photo action being replaced no longer exists".into());
                    }
                    list.push(action);
                }
            }
            Edit::Remove { id } => {
                let list = &mut Arc::make_mut(&mut candidate.photo_actions).0;
                let index = list
                    .iter()
                    .position(|action| action.id == id)
                    .ok_or_else(|| format!("Unknown Photo action {id:?}"))?;
                list.remove(index);
            }
            Edit::Replay { id, target } => return self.preview_photo_action(&id, &target),
        }
        candidate.photo_actions.validate()?;
        Ok(candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn action() -> Definition {
        serde_json::from_value(json!({
            "version":1,"id":"proof","name":"Proof",
            "steps":[{"kind":"invert"},{"kind":"posterize","levels":4}]
        }))
        .unwrap()
    }

    #[test]
    fn named_photo_actions_reopen_and_prepare_the_same_native_edit_without_touching_the_source() {
        let raster = crate::png_render::encode_png(1, 1, vec![52, 101, 170, 213]).unwrap();
        let doc = Document::from_png(&raster, "raster").unwrap();
        assert!(
            !serde_json::to_value(&doc)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("photo_actions")
        );
        let doc = doc
            .apply_photo_action_edit(Edit::Save {
                action: action(),
                replace: false,
            })
            .unwrap();
        let archived = serde_json::to_vec(&doc).unwrap();
        let reopened: Document = serde_json::from_slice(&archived).unwrap();
        assert_eq!(
            reopened
                .photo_action_definition("proof")
                .unwrap()
                .steps
                .len(),
            2
        );
        let before = reopened.photo_action_target_png("raster").unwrap().to_vec();
        let preview = reopened.preview_photo_action("proof", "raster").unwrap();
        let mut direct = reopened.clone();
        direct
            .edit(&[
                json!({"op":"adjust","id":"raster","adjustment":{"kind":"invert"}}),
                json!({"op":"adjust","id":"raster","adjustment":{"kind":"posterize","levels":4}}),
            ])
            .unwrap();
        assert_ne!(preview.photo_action_target_png("raster").unwrap(), before);
        assert_eq!(
            preview.photo_action_target_png("raster").unwrap(),
            direct.photo_action_target_png("raster").unwrap()
        );
        assert_eq!(serde_json::to_vec(&reopened).unwrap(), archived);
    }

    #[test]
    fn invalid_defs_duplicate_names_missing_and_locked_targets_cannot_change_earlier_state() {
        let raster = crate::png_render::encode_png(1, 1, vec![62, 88, 100, 255]).unwrap();
        let doc = Document::from_png(&raster, "raster")
            .unwrap()
            .apply_photo_action_edit(Edit::Save {
                action: action(),
                replace: false,
            })
            .unwrap();
        let before = serde_json::to_vec(&doc).unwrap();
        let mut invalid = action();
        invalid.steps.push(Step::Posterize { levels: 1 });
        assert!(
            doc.apply_photo_action_edit(Edit::Save {
                action: invalid,
                replace: true
            })
            .is_err()
        );
        let mut duplicate = action();
        duplicate.id = "other".into();
        duplicate.name = "proof".into();
        assert!(
            doc.apply_photo_action_edit(Edit::Save {
                action: duplicate,
                replace: false
            })
            .is_err()
        );
        assert!(doc.preview_photo_action("proof", "missing").is_err());
        let mut enormous = doc.clone();
        let raster = enormous.layers[0].raster.as_mut().unwrap();
        raster.width = 5000;
        raster.height = 5000;
        let error = enormous
            .preview_photo_action("proof", "raster")
            .unwrap_err();
        assert!(error.contains("adjusted source pixels"));
        let mut locked = doc.clone();
        locked
            .edit(&[json!({"op":"set","id":"raster","locked":true})])
            .unwrap();
        assert!(locked.preview_photo_action("proof", "raster").is_err());
        assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
        let mut overflow = serde_json::to_value(action()).unwrap();
        overflow["steps"] = Value::Array(vec![json!({"kind":"invert"}); MAX_STEPS + 1]);
        assert!(serde_json::from_value::<Definition>(overflow).is_err());
        assert!(serde_json::from_value::<Definition>(json!({
            "version":1,"id":"proof","name":"Proof","steps":[{"kind":"read_file","path":"source.png"}]
        })).is_err());
    }
}
