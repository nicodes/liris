use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    EpisodeGraphic, GraphicAnchor, GraphicBox, GraphicContent, GraphicKey, GraphicSpec,
    GraphicStyle, resolve,
};
use crate::{
    Document, SculptRenderOptions, Snapshot,
    raster::{Image, digest, normalized_png},
    valid_layer_id,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProductInsert {
    pub source_label: String,
    pub source_revision: u64,
    pub source_sha256: String,
    pub camera: String,
    pub projection: String,
    pub view: String,
    pub width: u32,
    pub height: u32,
    pub asset: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductRender {
    pub source_label: String,
    pub camera: String,
    pub width: u32,
    pub height: u32,
    #[serde(default = "material")]
    pub view: String,
}

fn material() -> String {
    "material".into()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductPlacement {
    pub id: String,
    pub anchor: GraphicAnchor,
    pub placement: Option<GraphicBox>,
    #[serde(default)]
    pub keys: Vec<GraphicKey>,
}

/// An independently rendered, normalized transparent Sculpt picture.
pub struct PreparedProduct {
    data: ProductInsert,
    image: Image,
}

fn valid_label(label: &str) -> bool {
    !label.trim().is_empty()
        && label.len() <= 160
        && !label
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
}

fn valid_digest(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|digit| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit))
}

fn valid_picture(width: u32, height: u32, view: &str) -> bool {
    (16..=1920).contains(&width)
        && (16..=1080).contains(&height)
        && matches!(view, "material" | "shaded" | "color")
}

impl ProductInsert {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !valid_label(&self.source_label)
            || self.camera.trim().is_empty()
            || self.camera.len() > 128
            || !matches!(self.projection.as_str(), "perspective" | "ortho")
            || !valid_picture(self.width, self.height, &self.view)
            || !valid_digest(&self.source_sha256)
            || !valid_digest(&self.asset)
        {
            return Err("Invalid saved product insert identity, camera or dimensions".into());
        }
        Ok(())
    }
}

impl PreparedProduct {
    pub fn render(snapshot: &Snapshot, request: &ProductRender) -> Result<Self, String> {
        if !valid_label(&request.source_label)
            || !valid_picture(request.width, request.height, &request.view)
            || request.camera.trim().is_empty()
            || request.camera.len() > 128
        {
            return Err("Choose a plain source label, saved camera, material/shaded/color view and 16×16 to 1920×1080 dimensions".into());
        }
        let options = SculptRenderOptions {
            width: request.width,
            height: request.height,
            view: request.view.clone(),
            camera: Some(request.camera.clone()),
            background: "transparent".into(),
            ..Default::default()
        };
        let (png, projection) = snapshot
            .document
            .render_mesh_png_with_projection(&options)?;
        let image = normalized_png(&png)?;
        let source = serde_json::to_vec(&snapshot.document).map_err(|error| error.to_string())?;
        let data = ProductInsert {
            source_label: request.source_label.clone(),
            source_revision: snapshot.revision,
            source_sha256: format!("{:x}", Sha256::digest(source)),
            camera: request.camera.clone(),
            projection: projection.into(),
            view: request.view.clone(),
            width: image.width,
            height: image.height,
            asset: digest(&image.png),
        };
        Ok(Self { data, image })
    }

    pub fn metadata(&self) -> &ProductInsert {
        &self.data
    }

    pub fn png(&self) -> &[u8] {
        &self.image.png
    }

    /// Identifies the reviewed render, including its exact source snapshot and saved camera.
    pub fn approval(&self) -> String {
        let bytes = serde_json::to_vec(&self.data).expect("product metadata is serializable");
        format!("{:x}", Sha256::digest(bytes))
    }
}

pub enum ProductEdit {
    Place {
        insert: PreparedProduct,
        placement: ProductPlacement,
        approval: String,
    },
    Refresh {
        insert: PreparedProduct,
        id: String,
        approval: String,
    },
}

impl super::super::Episode {
    pub(crate) fn product_images(&self) -> impl Iterator<Item = (&str, u32, u32)> {
        self.graphics
            .iter()
            .filter_map(|item| match &item.spec.content {
                GraphicContent::Product { insert } => {
                    Some((insert.asset.as_str(), insert.width, insert.height))
                }
                _ => None,
            })
    }
}

impl Document {
    pub fn inspect_product_insert(&self, id: &str) -> Result<&ProductInsert, String> {
        let item = self
            .episode_graphics()
            .iter()
            .find(|item| item.spec.id == id)
            .ok_or("Unknown product graphic ID")?;
        match &item.spec.content {
            GraphicContent::Product { insert } => Ok(insert),
            _ => Err("The selected graphic is not a Sculpt product insert".into()),
        }
    }

    pub(crate) fn edit_product_insert(&mut self, edit: ProductEdit) -> Result<(), String> {
        let program = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode before using a Sculpt insert")?;
        let mut episode = self
            .episode
            .as_deref()
            .cloned()
            .ok_or("Apply an approved episode first")?;
        let (insert, approval) = match &edit {
            ProductEdit::Place {
                insert, approval, ..
            }
            | ProductEdit::Refresh {
                insert, approval, ..
            } => (insert, approval),
        };
        if insert.approval() != *approval {
            return Err(
                "The Sculpt view differs from the reviewed insert. Preview it again".into(),
            );
        }
        match edit {
            ProductEdit::Place {
                insert, placement, ..
            } => {
                if !valid_layer_id(&placement.id)
                    || episode
                        .graphics
                        .iter()
                        .any(|item| item.spec.id == placement.id)
                {
                    return Err("Choose a new valid product graphics ID".into());
                }
                let original_range = resolve(self, &program, &placement.anchor)?;
                let spec = GraphicSpec {
                    id: placement.id,
                    anchor: placement.anchor,
                    content: GraphicContent::Product {
                        insert: insert.data.clone(),
                    },
                    placement: placement.placement,
                    style: GraphicStyle::default(),
                    brand: None,
                    keys: placement.keys,
                };
                spec.validate()?;
                self.assets.insert(insert.data.asset.clone(), insert.image);
                episode.graphics.push(EpisodeGraphic {
                    spec,
                    original_range,
                    pin: None,
                });
            }
            ProductEdit::Refresh { insert, id, .. } => {
                self.inspect_product_insert(&id)?;
                let item = episode
                    .graphics
                    .iter_mut()
                    .find(|item| item.spec.id == id)
                    .expect("checked product insert");
                item.spec.content = GraphicContent::Product {
                    insert: insert.data.clone(),
                };
                self.assets.insert(insert.data.asset.clone(), insert.image);
            }
        }
        self.episode = Some(Arc::new(episode));
        self.refresh_raster_assets()?;
        self.validate_episode_graphics()
    }
}
