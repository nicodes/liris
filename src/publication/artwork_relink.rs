use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Document, ImportedImageCrop, Shape,
    groups::{Hierarchy, Matrix},
    raster::{
        Image, NativeImageGeometry, fit_native_publication_artwork, fit_publication_artwork,
        normalize_publication_artwork,
    },
};

use super::{CSS_PX_PER_MM, Publication, idml::IdmlLinkedAsset};

pub const PUBLICATION_ARTWORK_SOURCE_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ARTWORK_SLOTS: usize = 128;

pub(crate) mod batch;
pub(super) mod native;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtworkSlot {
    id: String,
    name: String,
    format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    match_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_group: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_cache: Option<native::Binding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<Frame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    visible_native_bounds_mm: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layer: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    page: String,
    x_mm: f64,
    y_mm: f64,
    width_mm: f64,
    height_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rotation_degrees: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image_quarter_turns: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image_crop: Option<ImportedImageCrop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_image_geometry: Option<NativeImageGeometry>,
}

impl Frame {
    fn valid(&self, layout: &Publication) -> bool {
        let [x, y, w, h] = [self.x_mm, self.y_mm, self.width_mm, self.height_mm];
        if ![x, y, w, h].into_iter().all(f64::is_finite)
            || ![w, h]
                .into_iter()
                .all(|size| (0.25..=2400.0).contains(&size))
            || layout.page_index(&self.page).is_err()
            || self.image_crop.is_some_and(|crop| !crop.valid())
            || self.native_image_geometry.as_ref().is_some_and(|geometry| {
                self.image_crop.is_some()
                    || self.image_quarter_turns.is_some()
                    || self.rotation_degrees.is_some()
                    || !geometry.valid()
            })
            || self
                .image_quarter_turns
                .is_some_and(|turns| !(1..=3).contains(&turns))
            || self
                .rotation_degrees
                .is_some_and(|rotation| !rotation.is_finite() || rotation.abs() > 180.0)
        {
            return false;
        }
        if self.rotation_degrees.is_none()
            && self.image_quarter_turns.is_none()
            && self.image_crop.is_none()
        {
            return (0.0..layout.width_mm).contains(&(x + w * 0.5))
                && (0.0..layout.height_mm).contains(&(y + h * 0.5));
        }
        let (sin, cos) = self.rotation_degrees.unwrap_or(0.0).to_radians().sin_cos();
        const EPSILON_MM: f64 = 0.000_1;
        [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
            .into_iter()
            .all(|(dx, dy)| {
                let page_x = x + cos * dx - sin * dy;
                let page_y = y + sin * dx + cos * dy;
                (-EPSILON_MM..=layout.width_mm + EPSILON_MM).contains(&page_x)
                    && (-EPSILON_MM..=layout.height_mm + EPSILON_MM).contains(&page_y)
            })
    }

    fn fit(&self) -> &'static str {
        match self.native_image_geometry {
            Some(NativeImageGeometry::Verified { .. }) => "verified-native-crop",
            Some(NativeImageGeometry::VerifiedClipping { .. }) => "verified-native-clipping",
            Some(NativeImageGeometry::UnsupportedClipping) => "unsupported-native-clipping",
            None if self.image_crop.is_some() => "verified-idml-crop",
            None => "centered-cover",
        }
    }

    fn saved_fit_provenance(&self) -> Option<&'static str> {
        match self.native_image_geometry {
            Some(NativeImageGeometry::Verified { .. }) => Some("saved-native-viewport"),
            Some(NativeImageGeometry::VerifiedClipping { .. }) => Some("saved-native-clipping"),
            _ => None,
        }
    }

    fn check_supported_image(&self) -> Result<(), String> {
        if self.native_image_geometry == Some(NativeImageGeometry::UnsupportedClipping) {
            return Err(
                "This native image has an unsupported clipping path. Its frame stays unresolved."
                    .into(),
            );
        }
        Ok(())
    }

    fn fit_image(&self, image: &Image, pixels: &mut u64) -> Result<Image, String> {
        self.check_supported_image()?;
        if let Some((geometry, viewport)) = self
            .native_image_geometry
            .as_ref()
            .and_then(|geometry| geometry.viewport().map(|viewport| (geometry, viewport)))
        {
            fit_native_publication_artwork(image, viewport, geometry.clip(), pixels)
        } else {
            fit_publication_artwork(
                image,
                (self.width_mm * CSS_PX_PER_MM) / (self.height_mm * CSS_PX_PER_MM),
                self.image_quarter_turns.unwrap_or(0),
                self.image_crop,
            )
        }
    }

    fn verify_cache_image(
        &self,
        info: &crate::publication::idml::NativeCachedRasterInfo,
        bytes: Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let (width, height) = (info.width, info.height);
        let geometry = self.native_image_geometry.as_ref();
        let viewport = match geometry.and_then(NativeImageGeometry::viewport) {
            Some(viewport) => viewport,
            None if info.media_type == "image/jpeg" => return Ok(bytes),
            None => return Err("Cached TIFF placement requires a verified native crop. Recover the original stories again, or provide a reviewed PNG or JPEG".into()),
        };
        let png = if info.media_type == "image/tiff" {
            if viewport.source != [info.source_width, info.source_height] {
                return Err(
                    "Cached TIFF source dimensions do not match the verified native image".into(),
                );
            }
            crate::raster::normalize_cached_tiff_placement(&bytes, width, height, viewport)?
        } else if geometry.and_then(NativeImageGeometry::clip).is_some() {
            crate::raster::normalize_cached_clipped_jpeg(&bytes, width, height, viewport)?
        } else {
            if !viewport.matches_aspect(width, height) {
                return Err(
                    "Cached JPEG does not match the verified native image aspect ratio".into(),
                );
            }
            crate::raster::normalize_cached_jpeg_placement(&bytes, (width, height))?
        };
        if png.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES {
            return Err("Normalized native cache exceeds the 8 MiB placement limit".into());
        }
        Ok(png)
    }

    fn raster_transform(&self, x: f64, y: f64) -> Option<Matrix> {
        self.rotation_degrees.map(|degrees| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            Matrix([
                cos,
                sin,
                -sin,
                cos,
                x - cos * x + sin * y,
                y - sin * x - cos * y,
            ])
        })
    }

    fn fully_on_page(&self, layout: &Publication) -> bool {
        self.x_mm >= 0.0
            && self.y_mm >= 0.0
            && self.x_mm + self.width_mm <= layout.width_mm + 0.000_1
            && self.y_mm + self.height_mm <= layout.height_mm + 0.000_1
    }

    fn trim_native_to_page(&self, layout: &Publication) -> Option<Self> {
        let left = self.x_mm.max(0.0);
        let top = self.y_mm.max(0.0);
        let right = (self.x_mm + self.width_mm).min(layout.width_mm);
        let bottom = (self.y_mm + self.height_mm).min(layout.height_mm);
        self.crop_native_to_bounds([left, top, right - left, bottom - top])
    }

    fn bounds_mm(&self) -> [f64; 4] {
        [self.x_mm, self.y_mm, self.width_mm, self.height_mm]
    }

    fn crop_native_to_bounds(&self, [left, top, w, h]: [f64; 4]) -> Option<Self> {
        let [x, y, width, height] = self.bounds_mm();
        let (right, bottom) = (left + w, top + h);
        if ![left, top, right, bottom].into_iter().all(f64::is_finite)
            || left < x
            || top < y
            || right > x + width + 0.000_1
            || bottom > y + height + 0.000_1
            || [left, top, w, h] == self.bounds_mm()
            || !(0.25..=width + 0.000_1).contains(&w)
            || !(0.25..=height + 0.000_1).contains(&h)
        {
            return None;
        }
        let mut trimmed = self.clone();
        let viewport = match trimmed.native_image_geometry.as_mut()? {
            NativeImageGeometry::Verified { viewport }
            | NativeImageGeometry::VerifiedClipping { viewport, .. } => viewport,
            NativeImageGeometry::UnsupportedClipping => return None,
        };
        let [u0, v0, u1, v1] = viewport.rect;
        viewport.rect = [
            u0 + (left - x) / width * (u1 - u0),
            v0 + (top - y) / height * (v1 - v0),
            u1 - (x + width - right) / width * (u1 - u0),
            v1 - (y + height - bottom) / height * (v1 - v0),
        ];
        trimmed.x_mm = left;
        trimmed.y_mm = top;
        trimmed.width_mm = w;
        trimmed.height_mm = h;
        viewport.valid().then_some(trimmed)
    }
}

impl ArtworkSlot {
    pub(super) fn from_import(
        layout: &Publication,
        assets: &[IdmlLinkedAsset],
        native_digest: Option<&str>,
    ) -> Vec<Self> {
        assets
            .iter()
            .take(MAX_ARTWORK_SLOTS)
            .enumerate()
            .map(|(index, asset)| {
                let (source_frame, position) = if let Some(place) = &asset.native_placement {
                    (
                        Some(format!("INDD frame {}", place.frame_uid)),
                        Some((
                            place.page,
                            [
                                place.clip_x_mm,
                                place.clip_y_mm,
                                place.clip_width_mm,
                                place.clip_height_mm,
                            ],
                            None,
                            None,
                            None,
                        )),
                    )
                } else if let Some(place) = &asset.idml_placement {
                    (
                        Some(place.frame.clone()),
                        Some((
                            place.page,
                            [
                                place.clip_x_mm,
                                place.clip_y_mm,
                                place.clip_width_mm,
                                place.clip_height_mm,
                            ],
                            place.rotation_degrees,
                            place.image_quarter_turns,
                            place.image_crop,
                        )),
                    )
                } else {
                    (None, None)
                };
                let placement = position
                    .and_then(
                        |(
                            index,
                            [x_mm, y_mm, width_mm, height_mm],
                            rotation_degrees,
                            image_quarter_turns,
                            image_crop,
                        )| {
                            Some(Frame {
                                page: layout.pages.get(index.checked_sub(1)?)?.id.clone(),
                                x_mm,
                                y_mm,
                                width_mm,
                                height_mm,
                                rotation_degrees,
                                image_quarter_turns,
                                image_crop,
                                native_image_geometry: asset.native_image_geometry.clone(),
                            })
                        },
                    )
                    .filter(|frame| frame.valid(layout));
                Self {
                    id: format!("imported-graphic-{}", index + 1),
                    name: asset.name.clone(),
                    format: asset.format.clone(),
                    source_frame,
                    match_name: Some(
                        asset
                            .match_name
                            .clone()
                            .filter(|name| batch::safe_name(name))
                            .unwrap_or_default(),
                    ),
                    source_group: asset.source_group,
                    native_cache: native::Binding::from_import(
                        layout,
                        placement.as_ref(),
                        asset,
                        native_digest,
                    ),
                    placement,
                    visible_native_bounds_mm: None,
                    layer: None,
                }
            })
            .collect()
    }

    pub(super) fn verify(layout: &Publication, document: &Document) -> Result<(), String> {
        if layout.imported_artwork.len() > MAX_ARTWORK_SLOTS {
            return Err("Too many imported artwork slots".into());
        }
        let mut ids = BTreeSet::new();
        let mut layers = BTreeSet::new();
        for slot in &layout.imported_artwork {
            let safe = |text: &str| text.len() <= 512 && !text.chars().any(char::is_control);
            if !crate::valid_layer_id(&slot.id)
                || slot.id.len() > 96
                || !ids.insert(&slot.id)
                || slot.name.is_empty()
                || !safe(&slot.name)
                || slot.name.contains(['/', '\\'])
                || !safe(&slot.format)
                || slot.source_frame.as_deref().is_some_and(|id| !safe(id))
                || slot
                    .match_name
                    .as_deref()
                    .is_some_and(|name| !name.is_empty() && !batch::safe_name(name))
                || slot.source_group == Some(0)
                || slot
                    .placement
                    .as_ref()
                    .is_some_and(|frame| !frame.valid(layout))
                || slot.layer.as_deref().is_some_and(|id| {
                    slot.placement.is_none()
                        || !layers.insert(id)
                        || !document
                            .layers
                            .iter()
                            .any(|layer| layer.id == id && matches!(layer.kind, Shape::Raster))
                })
                || slot.visible_native_bounds_mm.is_some_and(|bounds| {
                    slot.layer.is_none()
                        || slot
                            .placement
                            .as_ref()
                            .and_then(|frame| frame.crop_native_to_bounds(bounds))
                            .is_none()
                })
            {
                return Err("Invalid imported artwork slot or replacement layer".into());
            }
        }
        Ok(())
    }

    fn report(&self) -> Value {
        let mut value = json!(self);
        if let Some(map) = value.as_object_mut() {
            map.remove("match_name");
            map.remove("source_group");
            map.remove("native_cache");
            if let Some(frame) = &self.placement {
                map.insert("fit".into(), json!(frame.fit()));
                if let Some(provenance) = frame.saved_fit_provenance() {
                    map.insert("fit_provenance".into(), json!(provenance));
                }
            }
            if let Some(binding) = &self.native_cache {
                if binding.partial_page.is_some() {
                    map.insert("cached_artwork_requires_page_trim".into(), json!(true));
                } else {
                    map.insert("cached_artwork_format".into(), json!(binding.media_type));
                }
            }
        }
        value["status"] = json!(if self.layer.is_some() {
            "resolved"
        } else if self
            .placement
            .as_ref()
            .is_some_and(|frame| frame.check_supported_image().is_err())
        {
            "unsupported"
        } else if self.placement.is_some() {
            "missing"
        } else {
            "unverified"
        });
        value
    }
}

impl Publication {
    pub(super) fn imported_artwork_report(&self) -> Vec<Value> {
        self.imported_artwork
            .iter()
            .map(ArtworkSlot::report)
            .collect()
    }

    pub(super) fn has_unsafe_package_artwork_names(&self) -> bool {
        self.imported_artwork.iter().any(|slot| {
            !batch::safe_name(&slot.name)
                || slot
                    .source_frame
                    .as_deref()
                    .is_some_and(|name| !batch::safe_name(name))
        })
    }

    pub(super) fn uses_imported_artwork_page(&self, id: &str) -> bool {
        self.imported_artwork.iter().any(|slot| {
            slot.placement
                .as_ref()
                .is_some_and(|frame| frame.page == id)
        })
    }

    pub(super) fn reserve_artwork_copy_ids(&self, ids: &mut BTreeSet<String>) {
        ids.extend(self.imported_artwork.iter().map(|slot| slot.id.clone()));
    }

    pub(super) fn duplicate_artwork_slots(
        &mut self,
        pages: &BTreeMap<String, String>,
        artwork: &BTreeMap<String, String>,
        ids: &mut super::duplicate::FreshIds,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut copies = Vec::new();
        let mut mapping = BTreeMap::new();
        for slot in &self.imported_artwork {
            let Some(frame) = &slot.placement else {
                return Err("An imported artwork slot has no verified page. Resolve its provenance before duplicating pages".into());
            };
            let Some(page) = pages.get(&frame.page) else {
                continue;
            };
            let layer = slot.layer.as_ref().and_then(|id| artwork.get(id))
                .ok_or_else(|| format!("Place or verify imported artwork {:?} on its original page before duplicating", slot.name))?;
            let mut copy = slot.clone();
            copy.id = ids.next("artwork");
            copy.layer = Some(layer.clone());
            copy.native_cache = None;
            copy.placement
                .as_mut()
                .expect("verified placement")
                .page
                .clone_from(page);
            mapping.insert(slot.id.clone(), copy.id.clone());
            copies.push(copy);
        }
        if self.imported_artwork.len() + copies.len() > MAX_ARTWORK_SLOTS {
            return Err("The copies would exceed the imported artwork slot limit".into());
        }
        self.imported_artwork.extend(copies);
        Ok(mapping)
    }

    pub(super) fn retain_artwork_layers(&mut self, document: &Document) {
        for slot in &mut self.imported_artwork {
            if slot.layer.as_ref().is_some_and(|id| {
                !document
                    .layers
                    .iter()
                    .any(|layer| &layer.id == id && matches!(layer.kind, Shape::Raster))
            }) {
                slot.layer = None;
                slot.visible_native_bounds_mm = None;
            }
        }
    }
}

impl Document {
    /// Lists recovered graphic identities, page placements and current resolution states.
    pub fn publication_imported_artwork(&self) -> Result<Value, String> {
        let layout = self.publication.as_ref().ok_or("No publication is open")?;
        Ok(json!({"artwork":layout.imported_artwork_report()}))
    }

    fn imported_artwork_slot(&self, id: &str) -> Result<&ArtworkSlot, String> {
        self.publication
            .as_ref()
            .ok_or("No publication is open")?
            .imported_artwork
            .iter()
            .find(|slot| slot.id == id)
            .ok_or_else(|| format!("Unknown imported artwork slot {id:?}"))
    }

    /// Renders the page after the same explicit replacement used by a saved edit.
    pub fn preview_publication_relink(&self, id: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let page = self
            .imported_artwork_slot(id)?
            .placement
            .as_ref()
            .ok_or("This artwork has no verified rectangular frame")?
            .page
            .clone();
        if bytes.is_empty() || bytes.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES {
            return Err(
                "Replacement artwork must contain 1 byte to 8 MiB of PNG or JPEG data".into(),
            );
        }
        let mut candidate = self.clone();
        candidate.edit(&[
            json!({"op":"relink_publication_artwork","id":id,"image_data":STANDARD.encode(bytes)}),
        ])?;
        candidate.render_png(Some(&page), 1, None)
    }

    pub(crate) fn relink_publication_artwork_base64(
        &mut self,
        id: &str,
        image_data: &str,
        trim_native_to_page: bool,
        pixels: &mut u64,
    ) -> Result<(), String> {
        if image_data.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES.div_ceil(3) * 4 {
            return Err("Replacement artwork exceeds 8 MiB".into());
        }
        let bytes = STANDARD
            .decode(image_data)
            .map_err(|_| "Invalid base64 replacement artwork")?;
        self.relink_publication_artwork(id, &bytes, trim_native_to_page, pixels)
    }

    fn relink_publication_artwork(
        &mut self,
        id: &str,
        bytes: &[u8],
        trim_native_to_page: bool,
        pixels: &mut u64,
    ) -> Result<(), String> {
        if bytes.is_empty() || bytes.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES {
            return Err(
                "Replacement artwork must contain 1 byte to 8 MiB of PNG or JPEG data".into(),
            );
        }
        self.install_publication_artwork(id, trim_native_to_page, |frame| {
            let image = normalize_publication_artwork(bytes, pixels)?;
            frame.fit_image(&image, pixels)
        })
    }

    fn install_publication_artwork(
        &mut self,
        id: &str,
        trim_native_to_page: bool,
        replacement: impl FnOnce(&Frame) -> Result<Image, String>,
    ) -> Result<(), String> {
        let slot = self.imported_artwork_slot(id)?;
        let frame = slot
            .placement
            .as_ref()
            .ok_or("This artwork has no verified rectangular frame")?;
        frame.check_supported_image()?;
        let trimmed = if trim_native_to_page {
            if slot.layer.is_some() {
                return Err(
                    "Remove the replacement before restoring a partial native frame".into(),
                );
            }
            let layout = self.publication.as_ref().expect("publication exists");
            let trimmed = slot
                .native_cache
                .as_ref()
                .and_then(|binding| binding.partial_frame(layout, frame))
                .ok_or("The original native page intersection could not be verified")?;
            Some(trimmed)
        } else {
            slot.visible_native_bounds_mm
                .map(|bounds| {
                    frame
                        .crop_native_to_bounds(bounds)
                        .ok_or("Invalid saved native page intersection")
                })
                .transpose()?
        };
        let frame = trimmed.as_ref().unwrap_or(frame);
        let boards = self.artboards();
        let board = boards
            .iter()
            .find(|board| board.id == frame.page)
            .ok_or("Missing artwork page")?;
        let [x, y, w, h] = [
            board.x + frame.x_mm * CSS_PX_PER_MM,
            board.y + frame.y_mm * CSS_PX_PER_MM,
            frame.width_mm * CSS_PX_PER_MM,
            frame.height_mm * CSS_PX_PER_MM,
        ];
        let name = slot.name.clone();
        let existing = slot.layer.clone();
        if let Some(layer) = &existing {
            let hierarchy = Hierarchy::new(self)?;
            let mut root = layer.as_str();
            hierarchy.unlocked(self, root)?;
            while let Some(&index) = hierarchy.parents.get(root) {
                root = &self.groups[index].id;
                hierarchy.unlocked(self, root)?;
            }
            let layout = self.publication.as_ref().expect("publication exists");
            let scene = super::scene::PublicationScene::new(self, layout)?;
            if !scene.roots(&frame.page).contains(&root) {
                return Err("The replacement was moved off its source page. Move it back or remove it to restore the recovered frame.".into());
            }
        }
        let transform = frame.raster_transform(x, y);
        let raster = replacement(frame)?;
        let layer = if let Some(layer) = existing {
            self.replace_publication_raster(&layer, raster)?;
            layer
        } else {
            let layer = (1..)
                .map(|n| format!("publication-artwork-{n}"))
                .find(|id| {
                    !self.layers.iter().any(|layer| &layer.id == id)
                        && !self.groups.iter().any(|group| &group.id == id)
                })
                .expect("publication layer IDs are bounded");
            self.append_publication_raster(layer.clone(), name, [x, y, w, h], transform, raster)?;
            layer
        };
        let slot = self
            .publication
            .as_mut()
            .expect("publication exists")
            .imported_artwork
            .iter_mut()
            .find(|slot| slot.id == id)
            .expect("slot exists");
        slot.layer = Some(layer);
        slot.visible_native_bounds_mm = trimmed.as_ref().map(Frame::bounds_mm);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::{PreparedIdml, png_render::encode_png};

    #[test]
    fn native_crop_at_page_edges_preserves_the_visible_source_coordinates() {
        let mut doc = Document::new(100, 100).unwrap();
        doc.edit(&[
            json!({"op":"publication","edit":{"action":"start","width_mm":70,"height_mm":55}}),
        ])
        .unwrap();
        let layout = doc.publication.as_ref().unwrap();
        let mut frame = Frame {
            page: layout.pages[0].id.clone(),
            x_mm: -10.0,
            y_mm: 40.0,
            width_mm: 50.0,
            height_mm: 20.0,
            rotation_degrees: None,
            image_quarter_turns: None,
            image_crop: None,
            native_image_geometry: Some(NativeImageGeometry::Verified {
                viewport: crate::raster::NativeImageViewport {
                    source: [800, 400],
                    rect: [0., 0., 1., 1.],
                },
            }),
        };
        assert!(frame.valid(layout));
        assert!(!frame.fully_on_page(layout));
        let clipped = frame.trim_native_to_page(layout).unwrap();
        assert_eq!(clipped.bounds_mm(), [0., 40., 40., 15.]);
        assert_eq!(
            clipped
                .native_image_geometry
                .unwrap()
                .viewport()
                .unwrap()
                .rect,
            [0.2, 0., 1., 0.75]
        );
        assert!(
            frame
                .crop_native_to_bounds([-11.0, 40.0, 40.0, 15.0])
                .is_none()
        );
        frame.native_image_geometry = Some(NativeImageGeometry::UnsupportedClipping);
        assert!(frame.trim_native_to_page(layout).is_none());
    }

    fn package(extra: &str) -> Vec<u8> {
        let mut doc = Document::new(100, 100).unwrap();
        doc.edit(&[
            json!({"op":"publication","edit":{"action":"start","width_mm":70,"height_mm":55}}),
        ])
        .unwrap();
        let (source, _) = doc.export_idml(true).unwrap();
        let mut original = ZipArchive::new(Cursor::new(source)).unwrap();
        let mut new = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..original.len() {
            let mut entry = original.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name.starts_with("Spreads/") {
                let spread = String::from_utf8(bytes).unwrap();
                let rectangle = r#"<Rectangle Self="source-rectangle" ItemTransform="1 0 0 1 0 0">
                  <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
                    <PathPointType Anchor="20 -50"/><PathPointType Anchor="60 -50"/>
                    <PathPointType Anchor="60 -10"/><PathPointType Anchor="20 -10"/>
                  </PathPointArray></GeometryPathType></PathGeometry></Properties>
                  <Image Self="image-data"><Link Self="local-link" LinkResourceURI="file:///unopened/customer/artwork.png" LinkResourceFormat="$ID/PNG"/></Image>
                </Rectangle>"#;
                let sheared = rectangle
                    .replace("source-rectangle", "sheared")
                    .replace("1 0 0 1 0 0", "1 0.25 0 1 0 0")
                    .replace("image-data", "sheared-data")
                    .replace("local-link", "sheared-link");
                bytes = spread
                    .replace(
                        "</Spread>",
                        &format!("{rectangle}{sheared}{extra}</Spread>"),
                    )
                    .into_bytes();
            }
            new.start_file(name, SimpleFileOptions::default()).unwrap();
            new.write_all(&bytes).unwrap();
        }
        new.finish().unwrap().into_inner()
    }

    #[test]
    fn recovered_artwork_is_explicit_guarded_by_frame_and_preserved_as_raster() {
        let prepared = PreparedIdml::read_with_recovery(&package(""), true).unwrap();
        let report = prepared.report();
        assert_eq!(report.linked_assets.len(), 2);
        assert_eq!(report.linked_assets[0].name, "artwork.png");
        assert!(report.linked_assets[0].idml_placement.is_some());
        assert!(report.linked_assets[1].idml_placement.is_none());
        let mut doc = prepared.document(true).unwrap();
        let view = doc.publication_imported_artwork().unwrap();
        assert_eq!(view["artwork"][0]["status"], "missing");
        assert_eq!(view["artwork"][1]["status"], "unverified");
        let id = "imported-graphic-1";
        let [width, height] = [12, 6];
        let image = encode_png(
            width,
            height,
            (0..width * height)
                .flat_map(|index| {
                    if (3..9).contains(&(index % width)) {
                        [40, 200, 80, 255]
                    } else {
                        [225, 65, 30, 255]
                    }
                })
                .collect(),
        )
        .unwrap();
        let unplaced = doc.render_png(Some("page-1"), 1, None).unwrap();
        let proof = doc.preview_publication_relink(id, &image).unwrap();
        assert_ne!(proof, unplaced);
        assert_eq!(doc.render_png(Some("page-1"), 1, None).unwrap(), unplaced);
        assert!(
            doc.preview_publication_relink("imported-graphic-2", &image)
                .unwrap_err()
                .contains("verified rectangular frame")
        );
        doc.edit(&[
            json!({"op":"relink_publication_artwork","id":id,"image_data":STANDARD.encode(&image)}),
        ])
        .unwrap();
        assert_eq!(doc.render_png(Some("page-1"), 1, None).unwrap(), proof);
        assert_eq!(doc.layers[0].raster.as_ref().unwrap().width, 6);
        assert_eq!(doc.layers[0].raster.as_ref().unwrap().height, 6);
        let layer = doc.layers[0].id.clone();
        let placement = [
            doc.layers[0].x,
            doc.layers[0].y,
            doc.layers[0].width,
            doc.layers[0].height,
        ];
        let version = serde_json::to_value(&doc).unwrap();
        let mut doc: Document = serde_json::from_value(version).unwrap();
        assert_eq!(
            doc.publication_imported_artwork().unwrap()["artwork"][0]["status"],
            "resolved"
        );
        let alternate = encode_png(5, 5, [0, 90, 250, 255].repeat(25)).unwrap();
        doc.edit(&[json!({"op":"relink_publication_artwork","id":id,"image_data":STANDARD.encode(alternate)})]).unwrap();
        assert_eq!(doc.layers[0].id, layer);
        assert_eq!(
            [
                doc.layers[0].x,
                doc.layers[0].y,
                doc.layers[0].width,
                doc.layers[0].height
            ],
            placement
        );
        assert_ne!(doc.render_png(Some("page-1"), 1, None).unwrap(), proof);
        doc.edit(&[json!({"op":"delete","id":layer})]).unwrap();
        assert_eq!(
            doc.publication_imported_artwork().unwrap()["artwork"][0]["status"],
            "missing"
        );
        assert_eq!(
            doc.publication_imported_artwork().unwrap()["artwork"][1]["status"],
            "unverified"
        );
    }

    #[test]
    fn rotated_idml_relative_orientation_survives_preview_and_reopen() {
        let graphic = r#"<Group Self="graphic-group" ItemTransform="0 1 -1 0 90 -60">
          <Rectangle Self="portrait-frame" ItemTransform="1 0 0 1 6 5">
            <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
              <PathPointType Anchor="0 0"/><PathPointType Anchor="42 0"/>
              <PathPointType Anchor="42 30"/><PathPointType Anchor="0 30"/>
            </PathPointArray></GeometryPathType></PathGeometry></Properties>
            <Image Self="portrait" ItemTransform="0 2 -3 0 15 -6"><Link Self="portrait-link" LinkResourceURI="file:///unopened/portrait.png" LinkResourceFormat="$ID/PNG"/></Image>
          </Rectangle>
        </Group>"#;
        let wrong_page = graphic
            .replace("graphic-group", "other-group")
            .replace("portrait", "other")
            .replace("other-frame\"", "other-frame\" ParentPage=\"not-the-page\"");
        let curved = graphic
            .replace("graphic-group", "curved-group")
            .replace("portrait", "curved")
            .replace("Anchor=\"42 0\"", "Anchor=\"42 0\" LeftDirection=\"41 1\"");
        let mixed = format!("{graphic}{wrong_page}{curved}");
        let input = PreparedIdml::read_with_recovery(&package(&mixed), true).unwrap();
        let report = input.report();
        assert!(
            report.linked_assets[1].idml_placement.is_none(),
            "sheared reference accepted"
        );
        let placement = report.linked_assets[2].idml_placement.as_ref().unwrap();
        assert_eq!(placement.page, 1);
        assert_eq!(placement.rotation_degrees, Some(90.0));
        assert_eq!(placement.image_quarter_turns, Some(1));
        assert!(
            report.linked_assets[3].idml_placement.is_none(),
            "wrong page accepted"
        );
        assert!(
            report.linked_assets[4].idml_placement.is_none(),
            "curved frame accepted"
        );
        let mut doc = input.document(true).unwrap();
        let source_colors = [
            [208, 52, 58, 255],
            [45, 151, 104, 255],
            [79, 109, 207, 255],
            [219, 169, 64, 255],
        ];
        let image = encode_png(
            30,
            42,
            (0..42)
                .flat_map(|y| {
                    (0..30).flat_map(move |x| {
                        source_colors[usize::from(x >= 15) + 2 * usize::from(y >= 21)]
                    })
                })
                .collect(),
        )
        .unwrap();
        let slot = "imported-graphic-3";
        let preview = doc.preview_publication_relink(slot, &image).unwrap();
        let unplaced = doc.render_png(Some("page-1"), 1, None).unwrap();
        assert_ne!(preview, unplaced);
        let mut reader = png::Decoder::new(Cursor::new(&preview))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let size = reader.next_frame(&mut pixels).unwrap();
        // 90° group rotation maps the local top-left to (85, -54) points.
        // The page's vertical trim starts at half its height above y=0.
        let page_top: f64 = -(55.0 * 72.0 / 25.4) / 2.0;
        for ((local_x, local_y), color) in [
            ((10.0, 7.0), source_colors[2]),
            ((32.0, 7.0), source_colors[0]),
            ((10.0, 23.0), source_colors[3]),
            ((32.0, 23.0), source_colors[1]),
        ] {
            let x = ((85.0 - local_y) * 4.0_f64 / 3.0).round() as usize;
            let y = ((-54.0 + local_x - page_top) * 4.0 / 3.0).round() as usize;
            let at = (y * size.width as usize + x) * 4;
            assert_eq!(pixels[at..at + 4], color);
        }
        doc.edit(&[json!({"op":"relink_publication_artwork","id":slot,"image_data":STANDARD.encode(&image)})]).unwrap();
        let saved = serde_json::to_value(&doc).unwrap();
        let mut reopened: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(
            reopened.render_png(Some("page-1"), 1, None).unwrap(),
            preview
        );
        let original = reopened.layers[0].transform;
        let alternate = encode_png(30, 42, [17, 78, 130, 255].repeat(30 * 42)).unwrap();
        reopened.edit(&[json!({"op":"relink_publication_artwork","id":slot,"image_data":STANDARD.encode(alternate)})]).unwrap();
        assert_eq!(reopened.layers[0].transform, original);
    }
    #[test]
    fn verified_offset_crop_rotates_source_pixels_and_requires_compatible_shape() {
        let graphic = r#"<Rectangle Self="asymmetric-frame" ItemTransform="1 0 0 1 20 -50" ContentType="GraphicType">
          <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray>
            <PathPointType Anchor="8 3"/><PathPointType Anchor="72 3"/>
            <PathPointType Anchor="72 51"/><PathPointType Anchor="8 51"/>
          </PathPointArray></GeometryPathType></PathGeometry></Properties>
          <Image Self="asymmetric-image" ItemTransform="0 2 -2 0 148 -37">
            <Properties><GraphicBounds Left="10" Top="20" Right="90" Bottom="80"/></Properties>
            <Link Self="asymmetric-link" LinkResourceURI="file:///unopened/panel.png" LinkResourceFormat="$ID/PNG"/>
          </Image>
        </Rectangle>"#;
        let input = PreparedIdml::read_with_recovery(&package(graphic), true).unwrap();
        let placement = input.report().linked_assets[2]
            .idml_placement
            .clone()
            .unwrap();
        let crop = placement.image_crop.unwrap();
        assert_eq!(crop.source_aspect, 4.0 / 3.0);
        for (actual, expected) in crop.normalized_rect.into_iter().zip([
            20.0 / 120.0,
            20.0 / 160.0,
            84.0 / 120.0,
            68.0 / 160.0,
        ]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        let mut doc = input.document(true).unwrap();
        let slot = "imported-graphic-3";
        let report = doc.publication_imported_artwork().unwrap();
        assert_eq!(report["artwork"][0]["fit"], "centered-cover");
        assert_eq!(report["artwork"][2]["fit"], "verified-idml-crop");
        let check = |width, height| {
            encode_png(
                width,
                height,
                (0..height)
                    .flat_map(|y| {
                        (0..width).flat_map(move |x| {
                            [
                                x as u8,
                                y as u8,
                                190,
                                if x == 10 && y == 49 { 123 } else { 255 },
                            ]
                        })
                    })
                    .collect(),
            )
            .unwrap()
        };
        let wrong = check(80, 80);
        assert!(
            doc.preview_publication_relink(slot, &wrong)
                .unwrap_err()
                .contains("aspect")
        );
        let image = check(80, 60);
        let preview = doc.preview_publication_relink(slot, &image).unwrap();
        doc.edit(&[json!({"op":"relink_publication_artwork","id":slot,"image_data":STANDARD.encode(image)})]).unwrap();
        let raster = doc.layers.last().unwrap().raster.as_ref().unwrap();
        assert_eq!((raster.width, raster.height), (32, 24));
        let (width, height, pixels) =
            crate::raster::decode_rgba(doc.asset_png(&raster.asset).unwrap(), true).unwrap();
        assert_eq!((width, height), (32, 24));
        assert_eq!(&pixels[..4], &[10, 49, 190, 123]);
        assert_eq!(&pixels[pixels.len() - 4..], &[33, 18, 190, 255]);
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(
            reopened.render_png(Some("page-1"), 1, None).unwrap(),
            preview
        );
    }
}
