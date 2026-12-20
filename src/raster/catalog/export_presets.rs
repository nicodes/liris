use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::{Document, PhotoCollectionSpec, PhotoExportFormat};

use super::{bounded_list, check_id, check_name, collection_export::validate_export_defaults};

pub const PHOTO_EXPORT_MAX_PRESETS: usize = 32;

/// Portable numbered export defaults with no selection or destination.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoExportDefaults {
    prefix: String,
    start: u32,
    padding: u8,
    max_edge: u32,
    format: PhotoExportFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality: Option<u8>,
}

impl PhotoExportDefaults {
    fn validate(&self) -> Result<(), String> {
        validate_export_defaults(
            &self.prefix,
            self.start,
            self.padding,
            self.max_edge,
            self.format,
            self.quality,
        )?;
        Ok(())
    }

    fn resolve(&self, ids: Vec<String>) -> PhotoCollectionSpec {
        PhotoCollectionSpec {
            ids,
            prefix: self.prefix.clone(),
            start: self.start,
            padding: self.padding,
            max_edge: self.max_edge,
            format: self.format,
            quality: self.quality,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preset {
    id: String,
    name: String,
    settings: PhotoExportDefaults,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Save {
        id: String,
        name: String,
        settings: PhotoExportDefaults,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Preset>, D::Error> {
    bounded_list::<D, Preset, PHOTO_EXPORT_MAX_PRESETS>(d)
}

pub(super) fn validate(presets: &[Preset]) -> Result<(), String> {
    if presets.len() > PHOTO_EXPORT_MAX_PRESETS {
        return Err(format!(
            "Save up to {PHOTO_EXPORT_MAX_PRESETS} Photo export presets"
        ));
    }
    let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
    for preset in presets {
        check_id(&preset.id)?;
        check_name(&preset.name, false)?;
        if !ids.insert(&preset.id) || !names.insert(&preset.name) {
            return Err("Photo export preset IDs and names must be unique".into());
        }
        preset.settings.validate()?;
    }
    Ok(())
}

impl Document {
    fn export_preset_index(&self, id: &str) -> Result<usize, String> {
        self.photo_library
            .export_presets
            .iter()
            .position(|preset| preset.id == id)
            .ok_or_else(|| format!("Unknown Photo export preset {id:?}"))
    }

    /// Reports saved defaults and their stable IDs without inspecting any destination.
    pub fn photo_export_presets(&self, id: Option<&str>) -> Result<Value, String> {
        let presets = &self.photo_library.export_presets;
        match id {
            Some(id) => Ok(json!({"preset":presets[self.export_preset_index(id)?]})),
            None => Ok(json!({"presets":presets})),
        }
    }

    /// Combines a saved preset with the ordered selection for one export.
    pub fn photo_collection_from_preset(
        &self,
        id: &str,
        ids: Vec<String>,
    ) -> Result<PhotoCollectionSpec, String> {
        let preset = &self.photo_library.export_presets[self.export_preset_index(id)?];
        Ok(preset.settings.resolve(ids))
    }

    pub(crate) fn edit_photo_export_preset(&mut self, edit: Edit) -> Result<(), String> {
        match edit {
            Edit::Save { id, name, settings } => {
                self.photo_library
                    .export_presets
                    .push(Preset { id, name, settings })
            }
            Edit::Rename { id, name } => {
                let index = self.export_preset_index(&id)?;
                if self.photo_library.export_presets[index].name == name {
                    return Err("The Photo export preset already has that name".into());
                }
                self.photo_library.export_presets[index].name = name;
            }
            Edit::Delete { id } => {
                let index = self.export_preset_index(&id)?;
                self.photo_library.export_presets.remove(index);
            }
        }
        validate(&self.photo_library.export_presets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_round_trip_is_sparse_and_cannot_store_targets() {
        let mut doc = Document::new(60, 50).unwrap();
        let mut settings = json!({"prefix":"proof","start":7,"padding":3,"max_edge":36,"format":"jpeg","quality":85});
        let save = |settings: &Value| {
            json!({"op":"edit_photo_export_preset","edit":{
                "action":"save","id":"review","name":"Proof review","settings":settings
            }})
        };
        settings["directory"] = json!("/local/private");
        assert!(doc.edit(&[save(&settings)]).is_err());
        settings.as_object_mut().unwrap().remove("directory");
        doc.edit(&[save(&settings)]).unwrap();
        let report = doc.photo_export_presets(Some("review")).unwrap();
        assert_eq!(report["preset"]["settings"], settings);
        let bytes = serde_json::to_vec(&doc).unwrap();
        let doc: Document = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc.photo_export_presets(Some("review")).unwrap(), report);
        let resolved = doc
            .photo_collection_from_preset("review", vec!["later".into(), "first".into()])
            .unwrap();
        assert_eq!(resolved.ids, ["later", "first"]);
        assert_eq!(resolved.prefix, "proof");
        assert_eq!(resolved.quality, Some(85));
    }
}
