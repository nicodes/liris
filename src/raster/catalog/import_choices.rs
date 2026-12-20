//! Reviewed imports share the standard photo normalization and development path.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::{
    AddPhoto, Development, PHOTO_MAX_PHOTOS, Photo, PhotoDevelopmentEdit, PhotoImportWork,
    bounded_list, check_id, check_name, digest, valid_digest,
};
use crate::{Document, present};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DuplicatePolicy {
    Skip,
    Keep,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    #[serde(default, deserialize_with = "present")]
    exposure: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    temperature: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    tint: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choices {
    #[serde(deserialize_with = "inputs")]
    photos: Vec<AddPhoto>,
    duplicates: DuplicatePolicy,
    #[serde(default, deserialize_with = "present")]
    recipe: Option<Recipe>,
    #[serde(default, deserialize_with = "present")]
    if_batch: Option<String>,
}

fn inputs<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<AddPhoto>, D::Error> {
    bounded_list::<D, AddPhoto, PHOTO_MAX_PHOTOS>(d)
}

fn identity(photo: &Photo) -> (&'static str, &str) {
    photo.raw_asset.as_deref().map_or_else(
        || ("normalized_png", photo.source_digest()),
        |raw| ("retained_dng", raw),
    )
}

impl Choices {
    fn receipt(&self) -> Result<String, String> {
        if self.photos.is_empty() {
            return Err("Select at least one photo to review".into());
        }
        if let Some(recipe) = &self.recipe {
            if recipe.exposure.is_none() && recipe.temperature.is_none() && recipe.tint.is_none() {
                return Err("Supply a sparse recipe with at least one supported adjustment".into());
            }
            let neutral = Development::NEUTRAL;
            Development {
                exposure: recipe.exposure.unwrap_or(neutral.exposure),
                temperature: recipe.temperature.unwrap_or(neutral.temperature),
                tint: recipe.tint.unwrap_or(neutral.tint),
                ..neutral
            }
            .validate()?;
        }
        let stamps = self
            .photos
            .iter()
            .map(|photo| (&photo.id, &photo.name, digest(photo.image_data.as_bytes())))
            .collect::<Vec<_>>();
        let packet =
            serde_json::to_vec(&("photo-import-v1", self.duplicates, &self.recipe, stamps))
                .map_err(|error| error.to_string())?;
        Ok(digest(&packet))
    }
}

impl Document {
    pub(crate) fn preview_photo_import(&self, choice: Choices) -> Result<Value, String> {
        if choice.if_batch.is_some() {
            return Err(
                "Provide a reviewed batch digest only when applying the photo import".into(),
            );
        }
        let receipt = choice.receipt()?;
        let mut draft = self.clone();
        draft.process_photo_import(choice, receipt, &mut PhotoImportWork::default(), &mut 0)
    }

    pub(crate) fn import_photo_choices(
        &mut self,
        choice: Choices,
        work: &mut PhotoImportWork,
        pixels: &mut u64,
    ) -> Result<(), String> {
        let receipt = choice.receipt()?;
        let expected = choice
            .if_batch
            .as_deref()
            .filter(|value| valid_digest(value))
            .ok_or("Applying photo import choices requires the reviewed batch digest")?;
        if expected != receipt {
            return Err("Photo import batch differs from its preview; review it again".into());
        }
        let report = self.process_photo_import(choice, receipt, work, pixels)?;
        if report["can_apply"] != true {
            return Err(report["reason"]
                .as_str()
                .unwrap_or("Photo import cannot be applied")
                .into());
        }
        Ok(())
    }

    fn process_photo_import(
        &mut self,
        choice: Choices,
        receipt: String,
        work: &mut PhotoImportWork,
        pixels: &mut u64,
    ) -> Result<Value, String> {
        let existing_count = self.photo_library.photos.len();
        let existing_ids: HashSet<_> = self
            .photo_library
            .retained_photos()
            .map(|photo| photo.id.clone())
            .collect();
        let mut existing = BTreeMap::new();
        for photo in &self.photo_library.photos {
            let (kind, digest) = identity(photo);
            existing
                .entry((kind, digest.to_owned()))
                .or_insert_with(Vec::new)
                .push(photo.id.clone());
        }
        let mut seen_ids = BTreeMap::new();
        let mut seen_content = BTreeMap::new();
        let mut accepted_content = HashSet::new();
        let mut candidates = Vec::new();
        let mut added = Vec::new();
        let mut has_conflict = false;
        for (position, input) in choice.photos.into_iter().enumerate() {
            check_id(&input.id)?;
            check_name(&input.name, true)?;
            let photo = self.prepare_photo(input, work, pixels)?;
            let (kind, digest) = identity(&photo);
            let stamp = (kind, digest.to_owned());
            let existing_content = existing.get(&stamp);
            let existing_id = existing_ids.contains(&photo.id);
            let earlier_id = seen_ids.get(&photo.id).copied();
            let earlier_content = seen_content.get(&stamp).copied();
            let id_conflict = existing_id || earlier_id.is_some();
            let content_match = existing_content.is_some() || accepted_content.contains(&stamp);
            has_conflict |= id_conflict;
            let action = if id_conflict {
                "skip_id_conflict"
            } else if content_match && choice.duplicates == DuplicatePolicy::Skip {
                "skip_content_match"
            } else {
                "import"
            };
            let mut row = json!({
                "index":position,"id":photo.id,"name":photo.name,"action":action,
                "source":{"kind":kind,"sha256":digest,"size":photo.source_size()},
                "existing_id":existing_id,"earlier_id":earlier_id,
                "existing_content_ids":existing_content.into_iter().flatten().collect::<Vec<_>>(),
                "earlier_content":earlier_content,
            });
            seen_ids.entry(photo.id.clone()).or_insert(position);
            seen_content.entry(stamp.clone()).or_insert(position);
            if action == "import" {
                accepted_content.insert(stamp);
                let id = photo.id.clone();
                self.photo_library.photos.push(photo);
                if let Some(recipe) = &choice.recipe {
                    let edit = PhotoDevelopmentEdit {
                        id: id.clone(),
                        exposure: recipe.exposure,
                        temperature: recipe.temperature,
                        tint: recipe.tint,
                        light_enabled: None,
                        white_balance_enabled: None,
                        reset: None,
                        masks: None,
                        master_curve: None,
                        optics: None,
                        crop: None,
                    };
                    self.develop_photo(edit, pixels, &mut work.mask_work)?;
                }
                let accepted = self.photo_library.photos.last().expect("inserted photo");
                row["rendered_sha256"] = json!(accepted.asset);
                added.push(id);
            }
            candidates.push(row);
        }
        let reason = if choice.duplicates == DuplicatePolicy::Keep && has_conflict {
            Some("Keeping alternate photos requires distinct IDs that are unused in the library")
        } else if existing_count + added.len() > PHOTO_MAX_PHOTOS {
            Some("The reviewed imports exceed the 128-photo library limit")
        } else if added.is_empty() {
            Some("There are no new photo entries to import")
        } else {
            None
        };
        Ok(json!({
            "batch_sha256":receipt, "duplicates":choice.duplicates, "recipe":choice.recipe,
            "candidates":candidates,"added":added,"can_apply":reason.is_none(),"reason":reason
        }))
    }
}
