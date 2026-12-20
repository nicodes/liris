use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::{Document, raster::MAX_RASTER_EDIT_PIXELS};

use super::{
    Photo, PhotoLocalMask, bounded_list, check_id, check_name, develop_variants::Settings,
    local_masks::LocalExposure,
};

pub const PHOTO_MASK_EFFECT_MAX_PRESETS: usize = 32;
pub const PHOTO_MASK_EFFECT_MAX_TARGETS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Field {
    Exposure,
    Saturation,
    Shadows,
}

impl Field {
    fn value(self, mask: &PhotoLocalMask) -> f64 {
        match self {
            Self::Exposure => mask.exposure,
            Self::Saturation => mask.saturation,
            Self::Shadows => mask.shadows,
        }
    }

    fn update(self, mask: &mut PhotoLocalMask, value: f64) {
        match self {
            Self::Exposure => mask.exposure = value,
            Self::Saturation => mask.saturation = value,
            Self::Shadows => mask.shadows = value,
        }
    }

    fn check(self, value: f64) -> Result<(), String> {
        let limit = match self {
            Self::Exposure => 5.0,
            Self::Saturation | Self::Shadows => 100.0,
        };
        if !(-limit..=limit).contains(&value) {
            return Err(format!(
                "Mask effect {self:?} must be between {} and {limit}",
                -limit
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Effect {
    id: String,
    name: String,
    settings: BTreeMap<Field, f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    photo: String,
    mask: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    Save {
        id: String,
        name: String,
        source: Target,
        #[serde(deserialize_with = "fields")]
        fields: Vec<Field>,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoMaskEffectApply {
    effect: String,
    #[serde(deserialize_with = "targets")]
    targets: Vec<Target>,
    #[serde(default, deserialize_with = "optional_fields")]
    fields: Option<Vec<Field>>,
}

fn fields<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Field>, D::Error> {
    bounded_list::<D, Field, 3>(d)
}

fn optional_fields<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Field>>, D::Error> {
    fields(d).map(Some)
}

fn targets<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Target>, D::Error> {
    bounded_list::<D, Target, PHOTO_MASK_EFFECT_MAX_TARGETS>(d)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Effect>, D::Error> {
    bounded_list::<D, Effect, PHOTO_MASK_EFFECT_MAX_PRESETS>(d)
}

fn unique_fields(fields: &[Field]) -> Result<(), String> {
    if fields.is_empty() || fields.iter().collect::<BTreeSet<_>>().len() != fields.len() {
        return Err("Choose one or more distinct effect fields".into());
    }
    Ok(())
}

pub(super) fn validate(effects: &[Effect]) -> Result<(), String> {
    if effects.len() > PHOTO_MASK_EFFECT_MAX_PRESETS {
        return Err("Too many saved Photo mask effects".into());
    }
    let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
    for effect in effects {
        check_id(&effect.id)?;
        check_name(&effect.name, false)?;
        if !ids.insert(&effect.id) || !names.insert(&effect.name) {
            return Err("Photo mask effect IDs and names must be unique".into());
        }
        if effect.settings.is_empty() {
            return Err("Save at least one mask setting in an effect".into());
        }
        for (&field, &value) in &effect.settings {
            field.check(value)?;
        }
    }
    Ok(())
}

fn mask_index(photo: &Photo, id: &str) -> Result<usize, String> {
    photo
        .local_masks
        .iter()
        .position(|mask| mask.id == id)
        .ok_or_else(|| format!("Photo {:?} has no saved local mask {id:?}", photo.id))
}

struct Plan {
    report: Value,
    patches: BTreeMap<usize, Settings>,
}

impl Document {
    /// Returns the project-local sparse effect definitions without editing the project.
    pub fn photo_mask_effects(&self) -> Value {
        json!({"effects":self.photo_library.mask_effects})
    }

    fn mask_effect_index(&self, id: &str) -> Result<usize, String> {
        self.photo_library
            .mask_effects
            .iter()
            .position(|effect| effect.id == id)
            .ok_or_else(|| format!("Unknown saved mask effect {id:?}"))
    }

    pub(crate) fn edit_photo_mask_effect(&mut self, edit: Edit) -> Result<(), String> {
        match edit {
            Edit::Save {
                id,
                name,
                source,
                fields,
            } => {
                unique_fields(&fields)?;
                let photo =
                    &self.photo_library.photos[self.photo_library.photo_index(&source.photo)?];
                let mask = &photo.local_masks[mask_index(photo, &source.mask)?];
                let settings = fields
                    .into_iter()
                    .map(|field| (field, field.value(mask)))
                    .collect();
                self.photo_library
                    .mask_effects
                    .push(Effect { id, name, settings });
            }
            Edit::Rename { id, name } => {
                let index = self.mask_effect_index(&id)?;
                if self.photo_library.mask_effects[index].name == name {
                    return Err("The mask effect already has that name".into());
                }
                self.photo_library.mask_effects[index].name = name;
            }
            Edit::Delete { id } => {
                let index = self.mask_effect_index(&id)?;
                self.photo_library.mask_effects.remove(index);
            }
        }
        validate(&self.photo_library.mask_effects)
    }

    fn plan_photo_mask_effect(&self, request: &PhotoMaskEffectApply) -> Result<Plan, String> {
        if request.targets.is_empty()
            || request.targets.len() > PHOTO_MASK_EFFECT_MAX_TARGETS
            || request.targets.iter().collect::<BTreeSet<_>>().len() != request.targets.len()
        {
            return Err(format!(
                "Choose 1–{PHOTO_MASK_EFFECT_MAX_TARGETS} distinct photo and mask targets"
            ));
        }
        let effect = &self.photo_library.mask_effects[self.mask_effect_index(&request.effect)?];
        let fields = request
            .fields
            .clone()
            .unwrap_or_else(|| effect.settings.keys().copied().collect());
        unique_fields(&fields)?;
        if fields
            .iter()
            .any(|field| !effect.settings.contains_key(field))
        {
            return Err("A selected field is missing from the saved effect".into());
        }
        let mut patches = BTreeMap::new();
        let mut targets = Vec::new();
        let mut changed = 0;
        for target in &request.targets {
            let index = self.photo_library.photo_index(&target.photo)?;
            let photo = &self.photo_library.photos[index];
            let position = mask_index(photo, &target.mask)?;
            let original = &photo.local_masks[position];
            let mut differences = BTreeMap::new();
            for &field in &fields {
                let before = field.value(original);
                let after = effect.settings[&field];
                if before != after {
                    differences.insert(field, json!({"before":before,"after":after}));
                    let proposed = patches
                        .entry(index)
                        .or_insert_with(|| Settings::saved(photo));
                    field.update(&mut proposed.masks[position], after);
                }
            }
            changed += usize::from(!differences.is_empty());
            targets.push(
                json!({"photo":target.photo,"photo_name":photo.name,"mask":target.mask,
                "mask_name":original.name,"differences":differences}),
            );
        }
        let mut pixel_work = 0;
        let mut mask_work = 0;
        for (&index, settings) in &patches {
            let photo = &self.photo_library.photos[index];
            pixel_work += photo.render_cost(settings.optics, settings.crop);
            if pixel_work > MAX_RASTER_EDIT_PIXELS {
                return Err("Mask effect targets exceed the photo development pixel budget".into());
            }
            let [width, height] = photo.source_size();
            LocalExposure::new(width, height, &settings.masks, &mut mask_work)?;
        }
        let report = json!({"effect":effect,"fields":fields,"targets":targets,
            "changed_masks":changed,"changed_photos":patches.len(),"can_apply":changed!=0});
        Ok(Plan { report, patches })
    }

    /// Shows the exact settings that would change on each existing target mask.
    pub fn preview_photo_mask_effect(
        &self,
        request: &PhotoMaskEffectApply,
    ) -> Result<Value, String> {
        Ok(self.plan_photo_mask_effect(request)?.report)
    }

    /// Renders a saved or proposed catalog result for one reviewed target photo.
    pub fn render_photo_mask_effect_preview(
        &self,
        request: &PhotoMaskEffectApply,
        id: &str,
        before: bool,
    ) -> Result<Vec<u8>, String> {
        let plan = self.plan_photo_mask_effect(request)?;
        if !request.targets.iter().any(|target| target.photo == id) {
            return Err("Select a photo from the reviewed mask targets".into());
        }
        let index = self.photo_library.photo_index(id)?;
        if !before && let Some(settings) = plan.patches.get(&index) {
            let image = self.render_photo_development(
                &self.photo_library.photos[index],
                &settings.effective(),
                &mut 0,
                &mut 0,
            )?;
            return Ok(image.png.as_ref().clone());
        }
        self.export_photo(id, super::PhotoExportFormat::Png, None)
    }

    pub(crate) fn apply_photo_mask_effect(
        &mut self,
        request: &PhotoMaskEffectApply,
        pixels: &mut u64,
        masks: &mut u64,
    ) -> Result<(), String> {
        let plan = self.plan_photo_mask_effect(request)?;
        if plan.patches.is_empty() {
            return Err("The selected masks already match those saved effect fields".into());
        }
        for (index, settings) in plan.patches {
            self.apply_photo_settings(index, settings, pixels, masks)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Document {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let png = crate::png_render::encode_png(9, 9, [110, 154, 80, 255].repeat(81)).unwrap();
        let mut document = Document::new(9, 9).unwrap();
        let shape = json!({"kind":"linear","start":[0.2,0.5],"end":[0.8,0.5]});
        let radial =
            json!({"kind":"radial","center":[0.5,0.5],"rx":0.29,"ry":0.27,"angle":14,"feather":51});
        document.edit(&[
            json!({"op":"add_photo","id":"source","name":"Source","image_data":STANDARD.encode(&png)}),
            json!({"op":"add_photo","id":"target","name":"Target","image_data":STANDARD.encode(&png)}),
            json!({"op":"develop_photo","id":"source","masks":[{"id":"West","name":"West","exposure":0.5,"shadows":18,"components":[shape]}]}),
            json!({"op":"develop_photo","id":"target","temperature":4800,"masks":[{"id":"Ring","name":"Ring","exposure":-0.2,"saturation":-35,"shadows":-27,"components":[radial]}]}),
            json!({"op":"edit_photo_mask_effect","edit":{"action":"save","id":"light","name":"Light",
                "source":{"photo":"source","mask":"West"},"fields":["exposure","shadows"]}}),
        ]).unwrap();
        document
    }

    #[test]
    fn selected_fields_preserve_geometry_mask_values_and_camera_temperature() {
        let mut doc = fixture();
        let selection = json!({"effect":"light","targets":[{"photo":"target","mask":"Ring"}],"fields":["exposure"]});
        let request = serde_json::from_value(selection.clone()).unwrap();
        let before = serde_json::to_value(&doc.photo_library.photos[1].local_masks).unwrap();
        let before_image = doc
            .render_photo_mask_effect_preview(&request, "target", true)
            .unwrap();
        let expected = doc
            .render_photo_mask_effect_preview(&request, "target", false)
            .unwrap();
        let report = doc.preview_photo_mask_effect(&request).unwrap();
        assert_eq!(report["changed_masks"], 1);
        assert_eq!(
            report["targets"][0]["differences"],
            json!({"exposure":{"before":-0.2,"after":0.5}})
        );
        assert_ne!(before_image, expected);
        doc.edit(&[json!({"op":"apply_photo_mask_effect","request":selection})])
            .unwrap();
        let data = serde_json::to_vec(&doc).unwrap();
        let doc: Document = serde_json::from_slice(&data).unwrap();
        let photo = &doc.photo_library.photos[1];
        let mut want = before;
        want[0]["exposure"] = json!(0.5);
        assert_eq!(serde_json::to_value(&photo.local_masks).unwrap(), want);
        assert_eq!(photo.development.unwrap().temperature, 4800);
        assert_eq!(
            doc.export_photo("target", super::super::PhotoExportFormat::Png, None)
                .unwrap(),
            expected
        );
        assert!(
            !doc.preview_photo_mask_effect(&request).unwrap()["can_apply"]
                .as_bool()
                .unwrap()
        );
    }

    #[test]
    fn bad_target_or_effect_is_atomic_and_removal_does_not_delete_applied_settings() {
        let mut doc = fixture();
        let before = serde_json::to_vec(&doc).unwrap();
        for request in [
            json!({"effect":"light","targets":[{"photo":"target","mask":"Ring"},{"photo":"target","mask":"missing"}]}),
            json!({"effect":"light","targets":[{"photo":"target","mask":"Ring"}],"fields":["saturation"]}),
            json!({"effect":"light","targets":[{"photo":"target","mask":"Ring"},{"photo":"target","mask":"Ring"}]}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"apply_photo_mask_effect","request":request})])
                    .is_err()
            );
            assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
        }
        doc.edit(&[json!({"op":"edit_photo_mask_effect","edit":{"action":"delete","id":"light"}})])
            .unwrap();
        assert_eq!(doc.photo_mask_effects()["effects"], json!([]));
        assert_eq!(doc.photo_library.photos[1].local_masks[0].saturation, -35.0);
    }
}
