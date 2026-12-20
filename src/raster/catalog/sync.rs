use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Photo, PhotoDevelopmentEdit, bounded_list, development::Development, local_masks::LocalExposure,
};
use crate::{Document, raster::MAX_RASTER_EDIT_PIXELS};

pub const PHOTO_SYNC_MAX_TARGETS: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Group {
    Exposure,
    WhiteBalance,
    Masks,
}

/// Selected saved development groups to transfer within one photo catalog.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoCatalogSync {
    source: String,
    #[serde(deserialize_with = "targets")]
    targets: Vec<String>,
    #[serde(deserialize_with = "groups")]
    groups: Vec<Group>,
}

fn targets<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    bounded_list::<D, String, PHOTO_SYNC_MAX_TARGETS>(d)
}

fn groups<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Group>, D::Error> {
    bounded_list::<D, Group, 3>(d)
}

fn settings(photo: &Photo, group: Group) -> Value {
    let development = photo.development.unwrap_or(Development::NEUTRAL);
    match group {
        Group::Exposure => json!(development.exposure),
        Group::WhiteBalance => {
            json!({"temperature":development.temperature, "tint":development.tint})
        }
        Group::Masks => json!(photo.local_masks),
    }
}

fn enabled(photo: &Photo, group: Group) -> Option<bool> {
    let saved = photo.development.unwrap_or(Development::NEUTRAL);
    match group {
        Group::Exposure => Some(saved.light_enabled),
        Group::WhiteBalance => Some(saved.white_balance_enabled),
        Group::Masks => None,
    }
}

impl Document {
    fn plan_photo_catalog_sync(
        &self,
        selection: PhotoCatalogSync,
    ) -> Result<(Value, Vec<PhotoDevelopmentEdit>), String> {
        let PhotoCatalogSync {
            source,
            targets,
            groups,
        } = selection;
        if targets.is_empty() || groups.is_empty() {
            return Err("Select at least one destination photo and one development group".into());
        }
        if groups.iter().collect::<HashSet<_>>().len() != groups.len() {
            return Err("Development groups must be unique".into());
        }
        if targets.iter().collect::<HashSet<_>>().len() != targets.len() {
            return Err("Destination photos must be unique".into());
        }
        if targets.contains(&source) {
            return Err("The source photo cannot also be a destination".into());
        }
        let lookup = |id: &str| {
            self.photo_library
                .photo_index(id)
                .map(|index| &self.photo_library.photos[index])
        };
        let from = lookup(&source)?;
        let source_values: Vec<_> = groups.iter().map(|&group| settings(from, group)).collect();
        let mut edits = Vec::new();
        let mut rows = Vec::new();
        let mut pixels = 0;
        let mut mask_work = 0;
        for target in targets {
            let photo = lookup(&target)?;
            let mut differences = Vec::new();
            let mut patch = Map::new();
            for (&group, after) in groups.iter().zip(&source_values) {
                let before = settings(photo, group);
                let before_enabled = enabled(photo, group);
                let after_enabled = enabled(from, group);
                if &before == after && before_enabled == after_enabled {
                    continue;
                }
                let mut difference = json!({"group":group,"before":before,"after":after});
                if before_enabled == Some(false) || after_enabled == Some(false) {
                    difference["before_enabled"] = json!(before_enabled);
                    difference["after_enabled"] = json!(after_enabled);
                }
                differences.push(difference);
                match group {
                    Group::Exposure => {
                        patch.insert("exposure".into(), after.clone());
                        patch.insert("light_enabled".into(), json!(after_enabled));
                    }
                    Group::WhiteBalance => {
                        patch.insert("temperature".into(), after["temperature"].clone());
                        patch.insert("tint".into(), after["tint"].clone());
                        patch.insert("white_balance_enabled".into(), json!(after_enabled));
                    }
                    Group::Masks => {
                        patch.insert("masks".into(), after.clone());
                    }
                }
            }
            if !patch.is_empty() {
                pixels += photo.render_cost(photo.optics.unwrap_or_default(), photo.crop);
                if pixels > MAX_RASTER_EDIT_PIXELS {
                    return Err(format!(
                        "Photo catalog sync exceeds the {MAX_RASTER_EDIT_PIXELS} pixel batch limit"
                    ));
                }
                let masks = if patch.contains_key("masks") {
                    &from.local_masks
                } else {
                    &photo.local_masks
                };
                let [width, height] = photo.source_size();
                LocalExposure::new(width, height, masks, &mut mask_work)?;
                patch.insert("id".into(), json!(target));
                // Use the ordinary development patch decoder so future unselected fields are omitted.
                edits.push(
                    serde_json::from_value(Value::Object(patch))
                        .map_err(|error| error.to_string())?,
                );
            }
            rows.push(json!({"id":target,"name":photo.name,"differences":differences}));
        }
        Ok((
            json!({
                "source":{"id":source,"name":from.name},
                "groups":groups,
                "targets":rows,
                "changed_targets":edits.len()
            }),
            edits,
        ))
    }

    /// Reviews the saved settings that a catalog transfer would update.
    pub fn preview_photo_catalog_sync(&self, selection: PhotoCatalogSync) -> Result<Value, String> {
        self.plan_photo_catalog_sync(selection)
            .map(|(preview, _)| preview)
    }

    pub(crate) fn sync_photo_catalog(
        &mut self,
        selection: PhotoCatalogSync,
        work: &mut u64,
        mask_work: &mut u64,
    ) -> Result<(), String> {
        let (_, edits) = self.plan_photo_catalog_sync(selection)?;
        if edits.is_empty() {
            return Err("The selected photos already match the source for these groups".into());
        }
        for edit in edits {
            self.develop_photo(edit, work, mask_work)?;
        }
        Ok(())
    }
}
