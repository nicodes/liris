//! Named render settings for one catalog photo.
use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::{
    Crop, Development, Optics, Photo, PhotoLocalMask, PhotoToneCurve, bounded_list, check_id,
    check_name, deserialize_masks, development::EffectiveDevelopment, validate_masks,
};
use crate::Document;

/// Maximum number of named development variants on one catalog entry.
pub const PHOTO_MAX_DEVELOP_VARIANTS: usize = 16;
/// Maximum number of named development variants in one library.
pub const PHOTO_MAX_LIBRARY_DEVELOP_VARIANTS: usize = 256;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Variant {
    id: String,
    name: String,
    source: String,
    raw_source: Option<String>,
    settings: Settings,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub(super) global: Development,
    #[serde(deserialize_with = "deserialize_masks")]
    pub(super) masks: Vec<PhotoLocalMask>,
    pub(super) curve: Option<PhotoToneCurve>,
    pub(super) optics: Optics,
    pub(super) crop: Option<Crop>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Save {
        photo: String,
        id: String,
        name: String,
    },
    Restore {
        photo: String,
        id: String,
    },
    Rename {
        photo: String,
        id: String,
        name: String,
    },
    Remove {
        photo: String,
        id: String,
    },
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Variant>, D::Error> {
    bounded_list::<D, Variant, PHOTO_MAX_DEVELOP_VARIANTS>(d)
}

impl Settings {
    pub(super) fn saved(photo: &Photo) -> Self {
        Self {
            global: photo.development.unwrap_or(Development::NEUTRAL),
            masks: photo.local_masks.clone(),
            curve: photo.master_curve.clone(),
            optics: photo.optics.unwrap_or_default(),
            crop: photo.crop,
        }
    }

    pub(super) fn effective(&self) -> EffectiveDevelopment<'_> {
        EffectiveDevelopment {
            global: self.global,
            masks: &self.masks,
            curve: self.curve.as_ref(),
            optics: self.optics,
            crop: self.crop,
        }
    }

    pub(super) fn copy_effective(settings: &EffectiveDevelopment<'_>) -> Self {
        Self {
            global: settings.global,
            masks: settings.masks.to_vec(),
            curve: settings.curve.cloned(),
            optics: settings.optics,
            crop: settings.crop,
        }
    }

    fn validate(&self, photo: &Photo) -> Result<(), String> {
        self.global.validate()?;
        validate_masks(&self.masks)?;
        self.optics.validate()?;
        if self.curve.as_ref().is_some_and(PhotoToneCurve::is_empty) {
            return Err("A neutral saved master tone curve must be omitted".into());
        }
        if let Some(crop) = self.crop {
            crop.validate()?;
            if crop.source_size != photo.source_size() {
                return Err("Develop variant crop does not match the retained original".into());
            }
        }
        Ok(())
    }
}

impl Variant {
    fn check_source(&self, photo: &Photo) -> Result<(), String> {
        if self.source != photo.source_digest() || self.raw_source != photo.raw_asset {
            return Err("Develop variant source differs from the retained original".into());
        }
        Ok(())
    }
}

pub(super) fn validate(photo: &Photo) -> Result<(), String> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for variant in &photo.develop_variants {
        check_id(&variant.id)?;
        check_name(&variant.name, false)?;
        if !ids.insert(&variant.id) || !names.insert(variant.name.trim().to_lowercase()) {
            return Err("Develop variant IDs and names must be unique within a photo".into());
        }
        variant.check_source(photo)?;
        variant.settings.validate(photo)?;
    }
    Ok(())
}

fn check_label(photo: &Photo, name: &str, except: Option<&str>) -> Result<(), String> {
    check_name(name, false)?;
    let folded = name.trim().to_lowercase();
    if photo.develop_variants.iter().any(|variant| {
        Some(variant.id.as_str()) != except && variant.name.trim().to_lowercase() == folded
    }) {
        return Err(format!("A develop variant already uses the name {name:?}"));
    }
    Ok(())
}

fn index(photo: &Photo, id: &str) -> Result<usize, String> {
    photo
        .develop_variants
        .iter()
        .position(|item| item.id == id)
        .ok_or_else(|| format!("Unknown develop variant {id:?} on photo {:?}", photo.id))
}

impl Document {
    /// Lists a single catalog entry's saved development variants.
    pub fn photo_develop_variants(&self, id: &str) -> Result<Value, String> {
        let photo = &self.photo_library.photos[self.photo_library.photo_index(id)?];
        let current = Settings::saved(photo);
        let variants: Vec<_> = photo.develop_variants.iter().map(|item| {
            json!({"id":item.id, "name":item.name, "matches_current":item.settings==current})
        }).collect();
        Ok(json!({"photo":photo.id, "variants":variants}))
    }

    pub(crate) fn preview_develop_variant(&self, edit: &Edit) -> Result<Value, String> {
        let Edit::Restore { photo, id } = edit else {
            return Err("Only restoring a develop variant has a preview".into());
        };
        let photo = &self.photo_library.photos[self.photo_library.photo_index(photo)?];
        let variant = &photo.develop_variants[index(photo, id)?];
        variant.check_source(photo)?;
        let before = Settings::saved(photo);
        let after = &variant.settings;
        let image = self.render_photo_development(photo, &after.effective(), &mut 0, &mut 0)?;
        Ok(json!({
            "photo":photo.id, "id":id, "name":variant.name,
            "before":before, "after":after,
            "before_size":[photo.width,photo.height], "after_size":[image.width,image.height],
            "rendered_sha256":super::digest(&image.png),
            "changes_settings":before != *after,
        }))
    }

    pub(crate) fn edit_develop_variant(
        &mut self,
        edit: Edit,
        work: &mut u64,
        mask_work: &mut u64,
    ) -> Result<(), String> {
        let photo_id = match &edit {
            Edit::Save { photo, .. }
            | Edit::Restore { photo, .. }
            | Edit::Rename { photo, .. }
            | Edit::Remove { photo, .. } => photo,
        };
        let i = self.photo_library.photo_index(photo_id)?;
        let photo = &mut self.photo_library.photos[i];
        match edit {
            Edit::Save { id, name, .. } => {
                check_id(&id)?;
                check_label(photo, &name, None)?;
                if photo.develop_variants.len() >= PHOTO_MAX_DEVELOP_VARIANTS {
                    return Err(format!(
                        "A photo can retain at most {PHOTO_MAX_DEVELOP_VARIANTS} develop variants"
                    ));
                }
                if photo.develop_variants.iter().any(|item| item.id == id) {
                    return Err(format!("Duplicate develop variant ID {id:?}"));
                }
                let variant = Variant {
                    id,
                    name,
                    source: photo.source_digest().to_owned(),
                    raw_source: photo.raw_asset.clone(),
                    settings: Settings::saved(photo),
                };
                photo.develop_variants.push(variant);
            }
            Edit::Restore { id, .. } => {
                let variant = &photo.develop_variants[index(photo, &id)?];
                variant.check_source(photo)?;
                let settings = variant.settings.clone();
                if settings == Settings::saved(photo) {
                    return Err("The current development already matches this variant".into());
                }
                self.apply_photo_settings(i, settings, work, mask_work)?;
            }
            Edit::Rename { id, name, .. } => {
                let item = index(photo, &id)?;
                check_label(photo, &name, Some(&id))?;
                if photo.develop_variants[item].name == name {
                    return Err("The develop variant already has this name".into());
                }
                photo.develop_variants[item].name = name;
            }
            Edit::Remove { id, .. } => {
                let item = index(photo, &id)?;
                photo.develop_variants.remove(item);
            }
        }
        Ok(())
    }
}
