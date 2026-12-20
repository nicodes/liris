use serde::{Deserialize, Serialize};

use crate::{Document, JPEG_DEFAULT_QUALITY, JPEG_MAX_BYTES, jpeg_render::encode_jpeg, present};

use super::{
    Crop, Optics, Photo, PhotoCatalogCropEdit, PhotoOpticsEdit, PhotoToneCurve,
    develop_variants::Settings,
    digest,
    local_masks::{LocalExposure, PhotoLocalMask, optional_masks, validate_masks},
};
use crate::raster::{Image, MAX_RASTER_EDIT_PIXELS, decode_rgba, dng, encode_image};

fn enabled() -> bool {
    true
}

fn is_enabled(value: &bool) -> bool {
    *value
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Development {
    pub(super) exposure: f64,
    pub(super) temperature: u32,
    pub(super) tint: f64,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub(super) light_enabled: bool,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub(super) white_balance_enabled: bool,
}

impl Development {
    pub(super) const NEUTRAL: Self = Self {
        exposure: 0.0,
        temperature: 6500,
        tint: 0.0,
        light_enabled: true,
        white_balance_enabled: true,
    };

    pub(super) fn active(self) -> Self {
        let mut result = Self::NEUTRAL;
        if self.light_enabled {
            result.exposure = self.exposure;
        }
        if self.white_balance_enabled {
            result.temperature = self.temperature;
            result.tint = self.tint;
        }
        result
    }

    pub(super) fn validate(self) -> Result<(), String> {
        if !(-5.0..=5.0).contains(&self.exposure) {
            return Err("photo exposure must be between -5 and 5 EV".into());
        }
        if !(2000..=50_000).contains(&self.temperature) {
            return Err("photo temperature must be between 2000 and 50000 K".into());
        }
        if !(-150.0..=150.0).contains(&self.tint) {
            return Err("photo tint must be between -150 and 150".into());
        }
        Ok(())
    }
}

/// Partial, validated development settings for one library photo.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoDevelopmentEdit {
    pub(super) id: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) exposure: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) temperature: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) tint: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) light_enabled: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) white_balance_enabled: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) reset: Option<bool>,
    #[serde(
        default,
        deserialize_with = "optional_masks",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) masks: Option<Vec<PhotoLocalMask>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) master_curve: Option<PhotoToneCurve>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) optics: Option<PhotoOpticsEdit>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) crop: Option<PhotoCatalogCropEdit>,
}

pub(super) struct EffectiveDevelopment<'a> {
    pub(super) global: Development,
    pub(super) masks: &'a [PhotoLocalMask],
    pub(super) curve: Option<&'a PhotoToneCurve>,
    pub(super) optics: Optics,
    pub(super) crop: Option<Crop>,
}

impl PhotoDevelopmentEdit {
    /// Whether this patch explicitly changes a section's enabled state.
    pub fn changes_sections(&self) -> bool {
        self.light_enabled.is_some() || self.white_balance_enabled.is_some()
    }

    fn settings<'a>(&'a self, photo: &'a Photo) -> Result<EffectiveDevelopment<'a>, String> {
        let has_controls = self.exposure.is_some()
            || self.temperature.is_some()
            || self.tint.is_some()
            || self.changes_sections()
            || self.masks.is_some()
            || self.master_curve.is_some()
            || self.optics.is_some()
            || self.crop.is_some();
        if let Some(reset) = self.reset {
            if !reset || has_controls {
                return Err("photo development reset must be true and supplied by itself".into());
            }
            return Ok(EffectiveDevelopment {
                global: Development::NEUTRAL,
                masks: &[],
                curve: None,
                optics: Optics::default(),
                crop: None,
            });
        }
        if !has_controls {
            return Err(
                "photo development requires an exposure, temperature, tint, masks, a master curve, optics, a crop, a section enabled state or reset".into(),
            );
        }
        let current = photo.development.unwrap_or(Development::NEUTRAL);
        let next = Development {
            exposure: self.exposure.unwrap_or(current.exposure),
            temperature: self.temperature.unwrap_or(current.temperature),
            tint: self.tint.unwrap_or(current.tint),
            light_enabled: self.light_enabled.unwrap_or(current.light_enabled),
            white_balance_enabled: self
                .white_balance_enabled
                .unwrap_or(current.white_balance_enabled),
        };
        next.validate()?;
        let masks = self.masks.as_deref().unwrap_or(&photo.local_masks);
        validate_masks(masks)?;
        let curve = self
            .master_curve
            .as_ref()
            .or(photo.master_curve.as_ref())
            .filter(|curve| !curve.is_empty());
        let optics = photo.optics.unwrap_or_default();
        let optics = self.optics.map_or(Ok(optics), |edit| edit.apply(optics))?;
        let crop = self
            .crop
            .map_or(Ok(photo.crop), |edit| edit.resolve(photo.source_size()))?;
        Ok(EffectiveDevelopment {
            global: next,
            masks,
            curve,
            optics,
            crop,
        })
    }
}

/// Format for a saved library photo export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoExportFormat {
    Png,
    Jpeg,
}

impl Document {
    pub(super) fn render_photo_development(
        &self,
        photo: &Photo,
        settings: &EffectiveDevelopment<'_>,
        work: &mut u64,
        mask_work: &mut u64,
    ) -> Result<Image, String> {
        let EffectiveDevelopment {
            global,
            masks,
            curve,
            optics,
            crop,
        } = *settings;
        let global = global.active();
        let [width, height] = photo.source_size();
        *work = work
            .checked_add(photo.render_cost(optics, crop))
            .filter(|&total| total <= MAX_RASTER_EDIT_PIXELS)
            .ok_or_else(|| {
                format!("photo development exceeds the {MAX_RASTER_EDIT_PIXELS} pixel batch limit")
            })?;
        let local = LocalExposure::new(width, height, masks, mask_work)?;
        let base = self
            .assets
            .image(photo.source_digest())
            .ok_or("missing original photo PNG")?;
        if global == Development::NEUTRAL
            && optics == Optics::default()
            && crop.is_none()
            && local.is_empty()
            && curve.is_none_or(PhotoToneCurve::is_identity)
        {
            return Ok(base.clone());
        }
        if photo.development.unwrap_or(Development::NEUTRAL).active() == global
            && photo.local_masks == masks
            && photo.master_curve.as_ref() == curve
            && photo.optics.unwrap_or_default() == optics
            && photo.crop == crop
        {
            return self
                .assets
                .image(&photo.asset)
                .cloned()
                .ok_or_else(|| "missing developed photo PNG".into());
        }
        let tone = curve
            .filter(|curve| !curve.is_identity())
            .map(PhotoToneCurve::prepare);
        let rgba = if let Some(raw) = &photo.raw_asset {
            dng::develop_local(
                self.raw_assets.bytes(raw)?,
                global.exposure,
                global.temperature,
                global.tint,
                &local,
                tone.as_ref(),
            )?
        } else {
            let (_, _, mut rgba) = decode_rgba(&base.png, true)?;
            dng::adjust_rgba_local(
                &mut rgba,
                (width, height),
                global.exposure,
                global.temperature,
                global.tint,
                &local,
                tone.as_ref(),
            )?;
            rgba
        };
        let rgba = optics.render(rgba, width, height)?;
        if let Some(crop) = crop {
            let [width, height] = crop.result_size();
            encode_image(width, height, crop.extract(&rgba)?)
        } else {
            encode_image(width, height, rgba)
        }
    }

    pub(crate) fn requires_photo_section_revision(&self, edit: &PhotoDevelopmentEdit) -> bool {
        edit.changes_sections()
            || self
                .photo_library
                .photo_index(&edit.id)
                .ok()
                .and_then(|index| self.photo_library.photos[index].development)
                .is_some_and(|settings| !settings.light_enabled || !settings.white_balance_enabled)
    }

    pub(crate) fn develop_photo(
        &mut self,
        edit: PhotoDevelopmentEdit,
        work: &mut u64,
        mask_work: &mut u64,
    ) -> Result<(), String> {
        let index = self.photo_library.photo_index(&edit.id)?;
        let photo = &self.photo_library.photos[index];
        let settings = edit.settings(photo)?;
        let image = self.render_photo_development(photo, &settings, work, mask_work)?;
        let settings = Settings::copy_effective(&settings);
        self.persist_photo_settings(index, settings, image);
        Ok(())
    }

    pub(super) fn apply_photo_settings(
        &mut self,
        index: usize,
        settings: Settings,
        work: &mut u64,
        mask_work: &mut u64,
    ) -> Result<(), String> {
        let image = self.render_photo_development(
            &self.photo_library.photos[index],
            &settings.effective(),
            work,
            mask_work,
        )?;
        self.persist_photo_settings(index, settings, image);
        Ok(())
    }

    fn persist_photo_settings(&mut self, index: usize, settings: Settings, image: Image) {
        let Settings {
            global,
            masks,
            curve,
            optics,
            crop,
        } = settings;
        let photo = &self.photo_library.photos[index];
        let asset = digest(&image.png);
        let source = photo.source_digest().to_owned();
        let (width, height) = (image.width, image.height);
        self.assets.insert(asset.clone(), image);
        let photo = &mut self.photo_library.photos[index];
        photo.source_asset = (source != asset).then_some(source);
        photo.asset = asset;
        photo.width = width;
        photo.height = height;
        photo.crop = crop;
        photo.local_masks = masks;
        photo.master_curve = curve;
        photo.development = (global != Development::NEUTRAL).then_some(global);
        photo.optics = (optics != Optics::default()).then_some(optics);
    }

    /// Previews an adjustment from the photo's original pixels without editing the document.
    pub fn preview_development(&self, edit: PhotoDevelopmentEdit) -> Result<Vec<u8>, String> {
        let photo = &self.photo_library.photos[self.photo_library.photo_index(&edit.id)?];
        let settings = edit.settings(photo)?;
        let image = self.render_photo_development(photo, &settings, &mut 0, &mut 0)?;
        Ok(image.png.as_ref().clone())
    }

    /// Exports the committed library photo. JPEG composites transparency onto white.
    pub fn export_photo(
        &self,
        id: &str,
        format: PhotoExportFormat,
        quality: Option<u8>,
    ) -> Result<Vec<u8>, String> {
        let quality = photo_export_quality(format, quality)?;
        let photo = &self.photo_library.photos[self.photo_library.photo_index(id)?];
        let image = self
            .assets
            .image(&photo.asset)
            .ok_or("missing committed photo PNG")?;
        if format == PhotoExportFormat::Png {
            return Ok(image.png.as_ref().clone());
        }

        let (width, height, rgba) = decode_rgba(&image.png, true)?;
        encode_photo_jpeg(width, height, rgba, quality)
    }
}

pub(super) fn photo_export_quality(
    format: PhotoExportFormat,
    quality: Option<u8>,
) -> Result<u8, String> {
    if format == PhotoExportFormat::Png && quality.is_some() {
        return Err("photo export quality applies only to JPEG".into());
    }
    let quality = quality.unwrap_or(JPEG_DEFAULT_QUALITY);
    if !(1..=100).contains(&quality) {
        return Err("JPEG quality must be an integer from 1 to 100".into());
    }
    Ok(quality)
}

pub(super) fn encode_photo_jpeg(
    width: u32,
    height: u32,
    mut rgba: Vec<u8>,
    quality: u8,
) -> Result<Vec<u8>, String> {
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
        pixel[3] = 255;
    }
    encode_jpeg(width, height, rgba, quality, JPEG_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};

    use crate::{EditBatch, ProjectEdit, ProjectError, ProjectFile, png_render::encode_png};

    fn dng_fixture() -> Vec<u8> {
        // Original 3×2, linear RGB, one uncompressed strip, little endian.
        let short = |value: u16| value.to_le_bytes().to_vec();
        let long = |value: u32| value.to_le_bytes().to_vec();
        let short_array = |values: &[u16]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let long_array = |values: &[u32]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let fields = [
            (256u16, 3u16, 1u32, short(3)),
            (257, 3, 1, short(2)),
            (258, 3, 3, short_array(&[16; 3])),
            (262, 3, 1, short(34892)),
            (273, 4, 1, long(0)),
            (277, 3, 1, short(3)),
            (279, 4, 1, long(36)),
            (50706, 1, 4, vec![1, 4, 0, 0]),
            (
                50721,
                10,
                9,
                long_array(&[1, 1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1]),
            ),
            (50728, 3, 3, short_array(&[1, 1, 1])),
        ];
        let count = fields.len();
        let mut bytes = b"II*\0\x08\0\0\0".to_vec();
        bytes.extend((count as u16).to_le_bytes());
        bytes.resize(14 + count * 12, 0);
        let mut strip_offset = 0;
        for (index, (tag, kind, count, data)) in fields.into_iter().enumerate() {
            let start = 10 + index * 12;
            bytes[start..start + 2].copy_from_slice(&tag.to_le_bytes());
            bytes[start + 2..start + 4].copy_from_slice(&kind.to_le_bytes());
            bytes[start + 4..start + 8].copy_from_slice(&count.to_le_bytes());
            if tag == 273 {
                strip_offset = start + 8;
            }
            if data.len() <= 4 {
                bytes[start + 8..start + 8 + data.len()].copy_from_slice(&data);
            } else {
                let offset = bytes.len() as u32;
                bytes[start + 8..start + 12].copy_from_slice(&offset.to_le_bytes());
                bytes.extend(data);
            }
        }
        let pixels = bytes.len() as u32;
        bytes[strip_offset..strip_offset + 4].copy_from_slice(&pixels.to_le_bytes());
        bytes.extend(short_array(
            &[3900, 4200, 5100, 5100, 4900, 4100, 2100, 3400, 4300].repeat(2),
        ));
        bytes
    }

    fn add(id: &str, bytes: &[u8]) -> Value {
        json!({"op":"add_photo","id":id,"name":id,"image_data":STANDARD.encode(bytes)})
    }

    fn patch(values: Value) -> PhotoDevelopmentEdit {
        let mut request = json!({"id":"shot"});
        request
            .as_object_mut()
            .unwrap()
            .extend(values.as_object().unwrap().clone());
        serde_json::from_value(request).unwrap()
    }

    fn edit(values: Value) -> Value {
        let mut operation = serde_json::to_value(patch(values)).unwrap();
        operation["op"] = json!("develop_photo");
        operation
    }

    fn photo(doc: &Document) -> Value {
        doc.inspect()["photo_library"]["photos"][0].clone()
    }

    #[test]
    fn catalog_crop_extracts_exact_rgba_and_keeps_virtual_copy_source_coordinates() {
        let mut doc = Document::new(30, 30).unwrap();
        let data = (0..77)
            .flat_map(|i| [i as u8, 100, 75, 20 + (i as u8) * 3])
            .collect::<Vec<_>>();
        let input = encode_png(11, 7, data).unwrap();
        doc.edit(&[add("shot", &input)]).unwrap();
        let original = doc
            .export_photo("shot", PhotoExportFormat::Png, None)
            .unwrap();
        let (_, _, pixels) = decode_rgba(&original, true).unwrap();
        let crop = json!({"crop":{"x":2,"y":1,"width":5,"height":3}});
        let preview = doc.preview_development(patch(crop.clone())).unwrap();
        let (w, h, cropped) = decode_rgba(&preview, true).unwrap();
        assert_eq!((w, h), (5, 3));
        assert_eq!(
            cropped,
            pixels
                .chunks_exact(44)
                .skip(1)
                .take(3)
                .flat_map(|row| row[8..28].iter().copied())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            original
        );
        doc.edit(&[edit(crop),json!({"op":"create_virtual_copy","source":"shot","id":"variant","name":"Different frame"}),
            json!({"op":"place_photo","id":"variant","layer":"placed"})]).unwrap();
        let saved = photo(&doc);
        assert_eq!(saved["crop"]["source_size"], json!([11, 7]));
        assert_eq!(saved["width"], 5);
        assert_eq!(saved["height"], 3);
        let placed = doc.inspect()["layers"][0].clone();
        assert_eq!(placed["raster"]["asset"], saved["asset"]);
        assert_eq!(placed["width"], 5.0);
        assert_eq!(placed["height"], 3.0);
        let mut doc: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(
            doc.export_photo("variant", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        doc.edit(&[edit(json!({"crop":{"reset":true}}))]).unwrap();
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            original
        );
        assert_eq!(
            doc.export_photo("variant", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        assert_eq!(photo(&doc)["width"], 11);
        for rect in [
            json!({"x":4294967295_u32,"y":0,"width":2,"height":1}),
            json!({"x":9,"y":0,"width":3,"height":1}),
            json!({"x":0,"y":0,"width":0,"height":1}),
            json!({"reset":false}),
        ] {
            assert!(doc.edit(&[edit(json!({"crop":rect}))]).is_err());
        }
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            original
        );
    }

    #[test]
    fn a_crop_keeps_masks_in_full_source_coordinates_and_applies_after_optics() {
        let mut doc = Document::new(20, 16).unwrap();
        let source = encode_png(
            17,
            13,
            (0..221)
                .flat_map(|i| [50 + (i % 80) as u8, 45, 25, 255])
                .collect(),
        )
        .unwrap();
        doc.edit(&[
            add("shot", &source),
            edit(json!({"optics":{"distortion":-30}})),
            edit(json!({"crop":{"x":2,"y":3,"width":9,"height":5}})),
        ])
        .unwrap();
        let masks = json!([{"id":"local","name":"Shade","exposure":0.6,"components":[
            {"kind":"linear","start":[0.75,0],"end":[1,0]}]}]);
        let full = doc
            .preview_development(patch(json!({"crop":{"reset":true},"masks":masks})))
            .unwrap();
        let crop = doc
            .preview_development(patch(json!({"masks":masks})))
            .unwrap();
        let (_, _, full) = decode_rgba(&full, true).unwrap();
        let (_, _, cropped) = decode_rgba(&crop, true).unwrap();
        assert_eq!(
            cropped,
            full.chunks_exact(68)
                .skip(3)
                .take(5)
                .flat_map(|row| row[8..44].iter().copied())
                .collect::<Vec<_>>()
        );
        doc.edit(&[edit(json!({"masks":masks}))]).unwrap();
        assert_eq!(photo(&doc)["optics"]["distortion"], -30.0);
        assert_eq!(photo(&doc)["crop"]["rect"]["x"], 2);
    }

    #[test]
    fn catalog_optics_preview_and_reset_preserve_original_frame_and_other_development() {
        let mut doc = Document::new(20, 16).unwrap();
        let source = encode_png(21, 15, [118, 118, 118, 137].repeat(21 * 15)).unwrap();
        doc.edit(&[add("shot", &source)]).unwrap();
        let original = photo(&doc);
        let positive = doc
            .preview_development(patch(json!({"optics":{"vignetting":45}})))
            .unwrap();
        let negative = doc
            .preview_development(patch(json!({"optics":{"vignetting":-45}})))
            .unwrap();
        let (w, h, light) = decode_rgba(&positive, true).unwrap();
        let (_, _, dark) = decode_rgba(&negative, true).unwrap();
        assert_eq!((w, h), (21, 15));
        assert_eq!(photo(&doc), original);
        let center = (7 * 21 + 10) * 4;
        assert_eq!(light[center..center + 4], [118, 118, 118, 137]);
        assert_eq!(dark[center..center + 4], [118, 118, 118, 137]);
        assert!(light[0] > 129 && dark[0] < 108);
        assert!(light.chunks_exact(4).all(|pixel| pixel[3] == 137));
        assert!(dark.chunks_exact(4).all(|pixel| pixel[3] == 137));

        let baseline = json!({"exposure":0.25,"master_curve":[[0,0],[0.35,0.40],[1,1]],"masks":[
            {"id":"color","name":"Local color","saturation":-25,
             "components":[{"kind":"radial","center":[0.4,0.45],"rx":0.2,"ry":0.2}]}]});
        doc.edit(&[edit(baseline)]).unwrap();
        let before = photo(&doc);
        let pixels = doc
            .export_photo("shot", PhotoExportFormat::Png, None)
            .unwrap();
        let all = json!({"optics":{"distortion":-35,"vignetting":45}});
        let preview = doc.preview_development(patch(all.clone())).unwrap();
        doc.edit(&[edit(all)]).unwrap();
        let current = photo(&doc);
        assert_eq!(
            current["optics"],
            json!({"distortion":-35., "vignetting":45.})
        );
        assert_eq!(current["source_asset"], original["asset"]);
        assert_eq!(current["master_curve"], before["master_curve"]);
        assert_eq!(current["local_masks"], before["local_masks"]);
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        for optics in [
            json!({"reset":true,"distortion":10}),
            json!({"distortion":101}),
            json!({}),
        ] {
            assert!(doc.edit(&[edit(json!({"optics":optics}))]).is_err());
            assert_eq!(photo(&doc), current);
        }
        let mut reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        reopened
            .edit(&[edit(json!({"optics":{"distortion":35}}))])
            .unwrap();
        assert_eq!(photo(&reopened)["optics"]["vignetting"], 45.0);
        assert_eq!(photo(&reopened)["width"], 21);
        assert_eq!(photo(&reopened)["height"], 15);
        reopened
            .edit(&[edit(json!({"optics":{"reset":true}}))])
            .unwrap();
        assert_eq!(photo(&reopened), before);
        assert_eq!(
            reopened
                .export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            pixels
        );
    }

    #[test]
    fn tone_curve_and_mask_color_are_nondestructive_patches_with_exact_preview() {
        let mut doc = Document::new(20, 16).unwrap();
        let source = encode_png(12, 8, [72, 40, 36, 127].repeat(96)).unwrap();
        doc.edit(&[add("shot", &source)]).unwrap();
        let original = photo(&doc);
        let mask = json!([{"id":"ring","name":"Ring","saturation":-100,"shadows":28,"components":[
            {"kind":"radial","center":[0.5,0.5],"rx":0.45,"ry":0.45},
            {"kind":"radial","op":"subtract","center":[0.5,0.5],"rx":0.12,"ry":0.12}
        ]}]);
        let controls = json!({"masks":mask});
        let preview = doc.preview_development(patch(controls.clone())).unwrap();
        let (_, _, rgba) = decode_rgba(&preview, true).unwrap();
        let pixel = |x: usize, y: usize| {
            let offset = (y * 12 + x) * 4;
            &rgba[offset..offset + 4]
        };
        assert_eq!(pixel(5, 3), [72, 40, 36, 127]);
        assert_eq!(pixel(0, 0), [72, 40, 36, 127]);
        assert_eq!(pixel(8, 3)[0], pixel(8, 3)[1]);
        assert_eq!(pixel(8, 3)[1], pixel(8, 3)[2]);
        assert!(pixel(8, 3)[0] > 46);
        doc.edit(&[edit(controls)]).unwrap();
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        let points = json!([[0., 0.], [0.2, 0.35], [0.8, 0.72], [1., 1.]]);
        let with_curve = json!({"master_curve":points});
        let both = doc.preview_development(patch(with_curve.clone())).unwrap();
        doc.edit(&[edit(with_curve)]).unwrap();
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            both
        );
        assert_eq!(photo(&doc)["master_curve"], points);
        assert_eq!(photo(&doc)["source_asset"], original["asset"]);
        let mut reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(photo(&reopened)["master_curve"], points);
        reopened.edit(&[edit(json!({"master_curve":[]}))]).unwrap();
        assert_eq!(
            reopened
                .export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        assert_eq!(photo(&reopened)["local_masks"][0]["saturation"], -100.0);
        reopened.edit(&[edit(json!({"reset":true}))]).unwrap();
        assert_eq!(photo(&reopened), original);
    }

    #[test]
    fn local_masks_replace_independently_and_roundtrip_without_touching_source() {
        let mut doc = Document::new(20, 16).unwrap();
        let source = encode_png(12, 8, [72, 40, 36, 127].repeat(96)).unwrap();
        doc.edit(&[add("shot", &source)]).unwrap();
        let original = photo(&doc);
        let masks = json!([{"id":"sky","name":"Sky","exposure":1.0,"components":[
            {"kind":"linear","start":[0.25,0.0],"end":[0.75,0.0]}
        ]}]);
        let controls = json!({"masks":masks});
        let preview = doc.preview_development(patch(controls.clone())).unwrap();
        assert_eq!(photo(&doc), original);
        let (_, _, rgba) = decode_rgba(&preview, true).unwrap();
        assert!(rgba[0] > 72);
        assert_eq!(rgba[44..48], [72, 40, 36, 127]);
        assert!(rgba.chunks_exact(4).all(|pixel| pixel[3] == 127));
        doc.edit(&[edit(controls)]).unwrap();
        assert_eq!(photo(&doc)["source_asset"], original["asset"]);
        assert_eq!(photo(&doc)["local_masks"], masks);
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        let mut doc: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(photo(&doc)["local_masks"], masks);
        doc.edit(&[edit(json!({"exposure":0.5}))]).unwrap();
        assert_eq!(photo(&doc)["local_masks"], masks);
        doc.edit(&[edit(json!({"masks":[]}))]).unwrap();
        assert!(photo(&doc).get("local_masks").is_none());
        assert_eq!(photo(&doc)["development"]["exposure"], 0.5);
        doc.edit(&[edit(json!({"reset":true}))]).unwrap();
        assert_eq!(photo(&doc), original);
    }

    #[test]
    fn local_exposure_on_raw_precedes_display_clipping() {
        let mut doc = Document::new(20, 16).unwrap();
        doc.edit(&[add("shot", &dng_fixture())]).unwrap();
        let original = doc
            .export_photo("shot", PhotoExportFormat::Png, None)
            .unwrap();
        let controls = json!({"exposure":5,"masks":[{"id":"cancel","name":"Cancel","exposure":-5,
            "components":[{"kind":"linear","start":[0.9,0.0],"end":[1.0,0.0]}]}]});
        assert_eq!(
            doc.preview_development(patch(controls.clone())).unwrap(),
            original
        );
        doc.edit(&[edit(controls)]).unwrap();
        assert_eq!(photo(&doc)["local_masks"][0]["id"], "cancel");
        assert!(photo(&doc).get("source_asset").is_none());
    }

    #[test]
    fn srgb_development_is_nondestructive_and_preview_is_exact() {
        let source = encode_png(12, 8, [72, 40, 36, 127].repeat(96)).unwrap();
        let mut doc = Document::new(20, 16).unwrap();
        doc.edit(&[
            add("shot", &source),
            json!({"op":"place_photo","id":"shot","layer":"before"}),
        ])
        .unwrap();
        let before = doc.inspect();
        let original = doc
            .export_photo("shot", PhotoExportFormat::Png, None)
            .unwrap();
        let preview = doc
            .preview_development(patch(json!({"exposure":1.0})))
            .unwrap();
        assert_ne!(preview, original);
        assert_eq!(doc.inspect(), before);
        doc.edit(&[edit(json!({"exposure":1.0}))]).unwrap();
        let first = photo(&doc);
        assert_eq!(
            first["source_asset"],
            before["photo_library"]["photos"][0]["asset"]
        );
        assert_eq!(
            first["development"],
            json!({"exposure":1.0,"temperature":6500,"tint":0.0})
        );
        assert_eq!(
            doc.export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        let (_, _, pixels) = decode_rgba(&preview, true).unwrap();
        assert!(pixels.chunks_exact(4).all(|pixel| pixel[3] == 127));
        doc.edit(&[
            edit(json!({"exposure":-1.0})),
            edit(json!({"exposure":1.0})),
            json!({"op":"place_photo","id":"shot","layer":"after"}),
        ])
        .unwrap();
        assert_eq!(photo(&doc), first);
        assert_eq!(
            doc.inspect()["layers"][0]["raster"]["asset"],
            first["source_asset"]
        );
        assert_eq!(
            doc.inspect()["layers"][1]["raster"]["asset"],
            first["asset"]
        );
        assert_eq!(
            doc.preview_development(patch(json!({"reset":true})))
                .unwrap(),
            original
        );
        doc.edit(&[edit(json!({"reset":true}))]).unwrap();
        assert_eq!(photo(&doc), before["photo_library"]["photos"][0]);
        assert_eq!(
            doc.inspect()["layers"][1]["raster"]["asset"],
            first["asset"]
        );
    }

    #[test]
    fn dng_redevelops_from_embedded_original_and_shares_records_in_history() {
        let bytes = dng_fixture();
        let raw = digest(&bytes);
        let mut doc = Document::new(20, 16).unwrap();
        doc.edit(&[
            add("shot", &bytes),
            json!({"op":"create_virtual_copy","source":"shot","id":"duplicate","name":"RAW alternate"}),
        ]).unwrap();
        assert_eq!(photo(&doc)["raw_asset"], raw);
        assert_eq!(
            doc.inspect()["photo_library"]["photos"][1]["raw_asset"],
            raw
        );
        assert!(doc.asset_png(&raw).is_none() && doc.inspect().get("raw_assets").is_none());
        let original = doc
            .export_photo("shot", PhotoExportFormat::Png, None)
            .unwrap();
        assert_eq!(
            doc.export_photo("duplicate", PhotoExportFormat::Png, None)
                .unwrap(),
            original,
        );
        let expected = dng::develop(&bytes, 1.25, 4300, -21.0).unwrap();
        let colors = patch(json!({"exposure":1.25,"temperature":4300,"tint":-21.0}));
        let preview = doc.preview_development(colors).unwrap();
        assert_eq!(decode_rgba(&preview, true).unwrap().2, expected);

        let dir = workspace();
        let path = dir.join("raw.json");
        let file = ProjectFile::new(&path);
        file.create(doc).unwrap();
        let batch =
            |operations: Vec<Value>| ProjectEdit::Batch(EditBatch::try_from(operations).unwrap());
        let committed = file
            .update(
                Some(0),
                batch(vec![edit(
                    json!({"exposure":1.25,"temperature":4300,"tint":-21.0}),
                )]),
            )
            .unwrap();
        assert_eq!(
            committed
                .document
                .export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        assert_eq!(
            committed
                .document
                .preview_development(patch(json!({"reset":true})))
                .unwrap(),
            original
        );
        assert!(committed.document.asset_png(&raw).is_none());
        let written = dir.join("saved.png");
        committed
            .write_photo(&written, "shot", PhotoExportFormat::Png, None)
            .unwrap();
        assert_eq!(std::fs::read(&written).unwrap(), preview);
        assert!(matches!(
            committed.write_photo_development(&written, patch(json!({"reset":true}))),
            Err(ProjectError::AlreadyExists(_))
        ));

        let removed = file
            .update(
                Some(1),
                batch(vec![
                    json!({"op":"remove_photo","id":"duplicate"}),
                    json!({"op":"remove_photo","id":"shot"}),
                ]),
            )
            .unwrap();
        assert!(removed.document.raw_assets.is_empty());
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["raw_assets"].as_array().unwrap().len(), 1);
        assert_eq!(
            STANDARD
                .decode(saved["raw_assets"][0]["dng"].as_str().unwrap())
                .unwrap(),
            bytes
        );
        assert!(saved["document"].get("raw_assets").is_none());
        let undone = file.update(Some(2), ProjectEdit::Undo).unwrap();
        assert_eq!(
            undone
                .document
                .export_photo("shot", PhotoExportFormat::Png, None)
                .unwrap(),
            preview
        );
        assert_eq!(
            undone
                .document
                .preview_development(patch(json!({"reset":true})))
                .unwrap(),
            original
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn workspace() -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "liris-photo-develop-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn refuses_corrupt_sources_and_bad_controls_with_no_partial_edit() {
        let bytes = dng_fixture();
        let mut doc = Document::new(10, 9).unwrap();
        doc.edit(&[add("shot", &bytes), edit(json!({"temperature":2900}))])
            .unwrap();
        let original = doc.inspect();
        for controls in [
            json!({"exposure":6}),
            json!({"temperature":1500}),
            json!({"tint":151}),
            json!({"reset":false}),
            json!({"reset":true,"exposure":0}),
            json!({}),
        ] {
            assert!(doc.preview_development(patch(controls.clone())).is_err());
            assert!(doc.edit(&[edit(controls)]).is_err());
            assert_eq!(doc.inspect(), original);
        }
        assert!(
            serde_json::from_value::<PhotoDevelopmentEdit>(json!({"id":"shot","tint":null}))
                .is_err()
        );
        assert!(
            serde_json::from_value::<PhotoDevelopmentEdit>(
                json!({"id":"shot","temperature":6500.5})
            )
            .is_err()
        );
        let untouched = serde_json::to_value(&doc).unwrap();
        for (pointer, value) in [
            ("/raw_assets", json!([])),
            ("/raw_assets/0/dng", json!("YQ==")),
            (
                "/photo_library/photos/0/source_asset",
                json!("a".repeat(64)),
            ),
            ("/photo_library/photos/0/raw_asset", json!("b".repeat(64))),
            ("/photo_library/photos/0/development/exposure", json!(1000)),
        ] {
            let mut corrupted = untouched.clone();
            *corrupted.pointer_mut(pointer).unwrap() = value;
            assert!(
                serde_json::from_value::<Document>(corrupted).is_err(),
                "{pointer}"
            );
        }
        let mut orphan = untouched;
        orphan["photo_library"]["photos"][0]
            .as_object_mut()
            .unwrap()
            .remove("raw_asset");
        assert!(serde_json::from_value::<Document>(orphan).is_err());
        let mut invalid_work = u64::MAX;
        assert!(
            doc.develop_photo(patch(json!({"reset":true})), &mut invalid_work, &mut 0)
                .is_err()
        );
        assert_eq!(doc.inspect(), original);
    }

    #[test]
    fn jpeg_export_is_opaque_with_white_matte_and_only_jpeg_accepts_quality() {
        let mut doc = Document::new(10, 9).unwrap();
        let transparent = encode_png(4, 3, [0, 120, 200, 0].repeat(12)).unwrap();
        doc.edit(&[add("shot", &transparent)]).unwrap();
        assert!(
            doc.export_photo("shot", PhotoExportFormat::Png, Some(90))
                .is_err()
        );
        assert!(
            doc.export_photo("shot", PhotoExportFormat::Jpeg, Some(0))
                .is_err()
        );
        let jpeg = doc
            .export_photo("shot", PhotoExportFormat::Jpeg, None)
            .unwrap();
        let still = Document::from_jpeg(&jpeg, "still").unwrap();
        let state = still.inspect();
        let asset = state["layers"][0]["raster"]["asset"].as_str().unwrap();
        let (width, height, pixels) = decode_rgba(still.asset_png(asset).unwrap(), true).unwrap();
        assert_eq!((width, height), (4, 3));
        assert!(pixels.iter().all(|&channel| channel == 255));
    }
}
