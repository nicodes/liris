use std::collections::BTreeSet;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, Shape, groups::Hierarchy};

use super::{CSS_PX_PER_MM, Publication, idml::IdmlLinkedAsset};

pub const PUBLICATION_ARTWORK_SOURCE_MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ARTWORK_SLOTS: usize = 128;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtworkSlot {
    id: String,
    name: String,
    format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<Frame>,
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
}

impl Frame {
    fn valid(&self, layout: &Publication) -> bool {
        let [x, y, w, h] = [self.x_mm, self.y_mm, self.width_mm, self.height_mm];
        [x, y, w, h].into_iter().all(f64::is_finite)
            && [w, h]
                .into_iter()
                .all(|size| (0.25..=2400.0).contains(&size))
            && layout.page_index(&self.page).is_ok()
            && (0.0..layout.width_mm).contains(&(x + w * 0.5))
            && (0.0..layout.height_mm).contains(&(y + h * 0.5))
    }
}

impl ArtworkSlot {
    pub(super) fn from_import(layout: &Publication, assets: &[IdmlLinkedAsset]) -> Vec<Self> {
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
                        )),
                    )
                } else {
                    (None, None)
                };
                let placement = position
                    .and_then(|(index, [x_mm, y_mm, width_mm, height_mm])| {
                        Some(Frame {
                            page: layout.pages.get(index.checked_sub(1)?)?.id.clone(),
                            x_mm,
                            y_mm,
                            width_mm,
                            height_mm,
                        })
                    })
                    .filter(|frame| frame.valid(layout));
                Self {
                    id: format!("imported-graphic-{}", index + 1),
                    name: asset.name.clone(),
                    format: asset.format.clone(),
                    source_frame,
                    placement,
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
            {
                return Err("Invalid imported artwork slot or replacement layer".into());
            }
        }
        Ok(())
    }

    fn report(&self) -> Value {
        let mut value = json!(self);
        value["status"] = json!(if self.layer.is_some() {
            "resolved"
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

    pub(super) fn uses_imported_artwork_page(&self, id: &str) -> bool {
        self.imported_artwork.iter().any(|slot| {
            slot.placement
                .as_ref()
                .is_some_and(|frame| frame.page == id)
        })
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
        pixels: &mut u64,
    ) -> Result<(), String> {
        if image_data.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES.div_ceil(3) * 4 {
            return Err("Replacement artwork exceeds 8 MiB".into());
        }
        let bytes = STANDARD
            .decode(image_data)
            .map_err(|_| "Invalid base64 replacement artwork")?;
        self.relink_publication_artwork(id, &bytes, pixels)
    }

    fn relink_publication_artwork(
        &mut self,
        id: &str,
        bytes: &[u8],
        pixels: &mut u64,
    ) -> Result<(), String> {
        if bytes.is_empty() || bytes.len() > PUBLICATION_ARTWORK_SOURCE_MAX_BYTES {
            return Err(
                "Replacement artwork must contain 1 byte to 8 MiB of PNG or JPEG data".into(),
            );
        }
        let slot = self.imported_artwork_slot(id)?;
        let frame = slot
            .placement
            .as_ref()
            .ok_or("This artwork has no verified rectangular frame")?;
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
        let raster = crate::raster::prepare_publication_artwork(bytes, w / h, pixels)?;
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
            self.append_publication_raster(layer.clone(), name, [x, y, w, h], raster)?;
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::{PreparedIdml, png_render::encode_png};

    fn package() -> Vec<u8> {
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
                let rotated = rectangle
                    .replace("source-rectangle", "rotated")
                    .replace("1 0 0 1 0 0", "0 1 -1 0 0 0")
                    .replace("image-data", "rotated-data")
                    .replace("local-link", "rotated-link");
                bytes = spread
                    .replace("</Spread>", &format!("{rectangle}{rotated}</Spread>"))
                    .into_bytes();
            }
            new.start_file(name, SimpleFileOptions::default()).unwrap();
            new.write_all(&bytes).unwrap();
        }
        new.finish().unwrap().into_inner()
    }

    #[test]
    fn recovered_artwork_is_explicit_guarded_by_frame_and_preserved_as_raster() {
        let prepared = PreparedIdml::read_with_recovery(&package(), true).unwrap();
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
}
