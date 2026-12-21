use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ClipLabel, Document, palette, valid_layer_id};

pub const MAX_BYTES: usize = 16 * 1024;
const MAX_PRESETS: usize = 24;
const DEFAULT_ID: &str = "default";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Swatch {
    id: String,
    name: String,
    color: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LabelPreset {
    version: u32,
    id: String,
    name: String,
    swatches: Vec<Swatch>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabelPresets {
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<String>,
    presets: BTreeMap<String, LabelPreset>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Edit {
    Save {
        preset: LabelPreset,
        #[serde(default)]
        replace: bool,
    },
    Activate {
        id: String,
    },
    Delete {
        id: String,
    },
}

fn name_ok(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 120
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

impl LabelPreset {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.id.len() > 64
            || !valid_layer_id(&self.id)
            || self.id.eq_ignore_ascii_case(DEFAULT_ID)
            || self.id.eq_ignore_ascii_case("none")
            || !name_ok(&self.name)
        {
            return Err("Use a version 1 preset with a unique ID and display name. Default and none are reserved IDs.".into());
        }
        if self.swatches.len() > 16 {
            return Err("A preset has at most 16 editorial swatches".into());
        }
        let mut ids = BTreeSet::new();
        for swatch in &self.swatches {
            ClipLabel::parse(&swatch.id)?;
            if !ids.insert(&swatch.id) {
                return Err(format!("Repeated swatch ID {:?}", swatch.id));
            }
            if !name_ok(&swatch.name) {
                return Err(
                    "Swatch names must contain 1–120 bytes without outer whitespace or controls"
                        .into(),
                );
            }
            if swatch.color.len() != 7
                || !swatch.color.starts_with('#')
                || !swatch.color.as_bytes()[1..]
                    .iter()
                    .all(|byte| byte.is_ascii_hexdigit())
            {
                return Err("Use a hexadecimal #RRGGBB swatch color".into());
            }
        }
        let mut names = BTreeSet::new();
        for swatch in self.palette().as_array().expect("editorial palette") {
            if !names.insert(swatch["name"].as_str().expect("swatch name").to_lowercase()) {
                return Err("Swatch names must be distinct within the effective palette".into());
            }
        }
        Ok(())
    }

    fn canonicalize(&mut self) {
        self.swatches.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        for swatch in &mut self.swatches {
            swatch.color.make_ascii_lowercase();
        }
    }

    fn palette(&self) -> Value {
        let mut result = palette();
        for row in result.as_array_mut().expect("editorial palette") {
            if let Some(swatch) = self.swatches.iter().find(|swatch| row["id"] == swatch.id) {
                row["name"] = json!(swatch.name);
                row["color"] = json!(swatch.color);
            }
        }
        result
    }
}

impl LabelPresets {
    pub(crate) fn is_empty(&self) -> bool {
        self.presets.is_empty() && self.active.is_none()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.presets.len() > MAX_PRESETS {
            return Err(format!(
                "At most {MAX_PRESETS} project label presets are supported"
            ));
        }
        if self
            .active
            .as_ref()
            .is_some_and(|id| !self.presets.contains_key(id))
        {
            return Err("The active label preset is missing".into());
        }
        let mut names = BTreeSet::from(["default".to_owned()]);
        for (id, preset) in &self.presets {
            preset.validate()?;
            if id != &preset.id || !names.insert(preset.name.to_lowercase()) {
                return Err("Label preset IDs and display names must be unique".into());
            }
        }
        Ok(())
    }

    fn palette(&self) -> Value {
        self.active
            .as_ref()
            .and_then(|id| self.presets.get(id))
            .map_or_else(palette, LabelPreset::palette)
    }

    fn report(&self) -> Value {
        json!({"active":self.active.as_deref().unwrap_or(DEFAULT_ID),
               "palette":self.palette(),"default_palette":palette(),"presets":self.presets.values().collect::<Vec<_>>()})
    }

    fn edited(&self, edit: Edit) -> Result<Self, String> {
        let mut next = self.clone();
        match edit {
            Edit::Save {
                mut preset,
                replace,
            } => {
                preset.validate()?;
                preset.canonicalize();
                if next.presets.contains_key(&preset.id) != replace {
                    return Err(if replace {
                        "No saved preset with that ID to replace"
                    } else {
                        "A label preset already uses that ID"
                    }
                    .into());
                }
                next.presets.insert(preset.id.clone(), preset);
            }
            Edit::Activate { id } if id == DEFAULT_ID => next.active = None,
            Edit::Activate { id } => {
                if !next.presets.contains_key(&id) {
                    return Err("Unknown label preset".into());
                }
                next.active = Some(id);
            }
            Edit::Delete { id } => {
                if next.active.as_deref() == Some(&id) {
                    return Err("Activate another palette before deleting the active preset".into());
                }
                if next.presets.remove(&id).is_none() {
                    return Err("Choose a saved custom label preset to delete".into());
                }
            }
        }
        next.validate()?;
        if &next == self {
            return Err("The requested label preset state is already saved".into());
        }
        Ok(next)
    }
}

impl Document {
    pub(crate) fn clip_label_palette(&self) -> Value {
        self.clip_label_presets.palette()
    }

    pub fn read_label_presets(&self) -> Value {
        self.clip_label_presets.report()
    }

    pub fn export_label_preset(&self, id: &str) -> Result<&LabelPreset, String> {
        self.clip_label_presets
            .presets
            .get(id)
            .ok_or_else(|| "Choose a saved custom label preset to export".into())
    }

    pub fn preview_label_preset(&self, edit: Edit) -> Result<Value, String> {
        let next = self.clip_label_presets.edited(edit)?;
        let before = self.clip_label_palette();
        let after = next.palette();
        let mut counts = BTreeMap::<String, usize>::new();
        if before != after && self.timeline.is_some() {
            let clips = self.read_clip_labels(None, None)?;
            for clip in clips["clips"].as_array().expect("labelled clips") {
                if let Some(id) = clip["label"].as_str() {
                    *counts.entry(id.to_string()).or_default() += 1;
                }
            }
        }
        let slots=before.as_array().expect("palette").iter()
            .zip(after.as_array().expect("palette"))
            .filter(|(before,after)|before!=after)
            .map(|(before,after)|{
                let id=before["id"].as_str().expect("slot ID");
                json!({"id":id,"before":before,"after":after,"clips":counts.get(id).copied().unwrap_or(0)})
            }).collect::<Vec<_>>();
        Ok(json!({"before":self.read_label_presets(),"after":next.report(),"changed_slots":slots}))
    }

    pub(crate) fn edit_label_preset(&mut self, edit: Edit) -> Result<(), String> {
        self.clip_label_presets = std::sync::Arc::new(self.clip_label_presets.edited(edit)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(edit: Value) -> Value {
        json!({"op":"edit_label_preset","edit":edit})
    }

    #[test]
    fn preset_changes_only_display_settings_and_preserves_stable_label_ids() {
        let mut doc = Document::new(64, 48).unwrap();
        doc.edit(&[json!({"op":"set_timeline","fps":24,"frames":12}),
            json!({"op":"create","kind":"rectangle","id":"take","x":4,"y":6,"width":20,"height":20}),
            json!({"op":"set_span","id":"take","start":1,"end":10}),
            json!({"op":"set_clip_label","clips":["video:take"],"label":"rose"})]).unwrap();
        let before = doc.render_png(None, 1, None).unwrap();
        let save = change(
            json!({"kind":"save","preset":{"version":1,"id":"pickup","name":"Pickups","swatches":[
                {"id":"rose","name":"Check cut","color":"#399FF0"}
            ]}}),
        );
        doc.edit(&[save]).unwrap();
        assert_eq!(
            doc.read_clip_labels(Some("rose"), None).unwrap()["palette"],
            palette()
        );
        let activate = change(json!({"kind":"activate","id":"pickup"}));
        let plan = doc.preview_edit(activate.clone()).unwrap();
        assert_eq!(plan["changed_slots"][0]["clips"], 1);
        assert_eq!(plan["changed_slots"][0]["after"]["color"], "#399ff0");
        doc.edit(&[activate]).unwrap();
        assert_eq!(
            doc.read_clip_labels(Some("rose"), None).unwrap()["clips"][0]["label"],
            "rose"
        );
        assert_eq!(doc.render_png(None, 1, None).unwrap(), before);
        assert!(
            doc.edit(&[change(json!({"kind":"delete","id":"pickup"}))])
                .is_err()
        );
        let saved = serde_json::to_vec(&doc).unwrap();
        let reopened: Document = serde_json::from_slice(&saved).unwrap();
        assert_eq!(reopened.read_label_presets(), doc.read_label_presets());
        doc.edit(&[
            change(json!({"kind":"activate","id":"default"})),
            change(json!({"kind":"delete","id":"pickup"})),
        ])
        .unwrap();
        assert!(doc.clip_label_presets.is_empty());
    }

    #[test]
    fn preset_id_duplicate_and_invalid_swatches_are_refused() {
        let mut doc = Document::new(64, 48).unwrap();
        let create = change(
            json!({"kind":"save","preset":{"version":1,"id":"work","name":"Work",
            "swatches":[{"id":"iris","name":"Draft","color":"#203099"}]}}),
        );
        let before = doc.read_label_presets();
        let mut invalid = create.clone();
        invalid["edit"]["preset"]["swatches"][0]["color"] = json!("url(/external)");
        assert!(doc.edit(&[invalid]).is_err());
        assert_eq!(doc.read_label_presets(), before);
        doc.edit(std::slice::from_ref(&create)).unwrap();
        assert!(doc.edit(&[create]).is_err());
    }
}
