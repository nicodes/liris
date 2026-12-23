use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{PreparedSmart, SlotEdit, SmartInput, SmartRef, slot::Slot};
use crate::{Document, EditBatch, ProjectEdit, ProjectError, ProjectFile, Snapshot};

pub const ASSET_VARIANT_MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum ImageKind {
    Png,
    Jpeg,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkOrigin {
    source_id: String,
    name: String,
    sha256: String,
    kind: ImageKind,
}

impl LinkOrigin {
    pub(super) fn source_id(&self) -> &str {
        &self.source_id
    }
    pub(super) fn validate(&self) -> Result<(), String> {
        check_source_id(&self.source_id)?;
        check_name(&self.name)?;
        if !crate::raster::valid_digest(&self.sha256) {
            return Err("invalid linked asset fingerprint".into());
        }
        Ok(())
    }
}

fn check_source_id(id: &str) -> Result<(), String> {
    if id.len() > 64 || !crate::valid_layer_id(id) {
        return Err("asset source IDs require a layer-style identifier of at most 64 bytes".into());
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.trim() != name
        || name.chars().count() > 160
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
    {
        return Err("linked source name must be a basename of at most 160 characters".into());
    }
    Ok(())
}

/// A bounded, explicitly selected still image and its portable provenance.
pub struct PreparedLinkedAsset {
    origin: LinkOrigin,
    source: PreparedSmart,
}

impl PreparedLinkedAsset {
    pub fn read(bytes: &[u8], source_id: &str, name: &str) -> Result<Self, String> {
        check_source_id(source_id)?;
        check_name(name)?;
        let (format, kind) = match SmartInput::detect(bytes)? {
            SmartInput::Png => (SmartInput::Png, ImageKind::Png),
            SmartInput::Jpeg => (SmartInput::Jpeg, ImageKind::Jpeg),
            _ => return Err("linked assets accept PNG or JPEG sources".into()),
        };
        let source = PreparedSmart::read(bytes, format)?;
        let origin = LinkOrigin {
            source_id: source_id.to_owned(),
            name: name.to_owned(),
            sha256: crate::raster::digest(bytes),
            kind,
        };
        Ok(Self { origin, source })
    }
}

pub enum AssetLinkEdit {
    Place {
        source: PreparedLinkedAsset,
        layer: String,
        x: f64,
        y: f64,
        slot: SlotEdit,
    },
    Relink {
        source: PreparedLinkedAsset,
        layer: String,
    },
    Refresh {
        source: PreparedLinkedAsset,
        layer: String,
        /// The fingerprint of a reviewed file. Without it the selected file is used as it is.
        expected_source: Option<String>,
        slot: SlotEdit,
    },
    Embed {
        layer: String,
    },
}

#[derive(Serialize)]
pub struct LinkedAsset {
    pub layer: String,
    pub link: String,
    origin: LinkOrigin,
    pub copies: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub preview: String,
    pub status: &'static str,
}

#[derive(Serialize)]
pub struct AssetLinkReview {
    pub revision: u64,
    pub link: LinkedAsset,
    pub status: &'static str,
    candidate: Option<LinkOrigin>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub pixels_match: Option<bool>,
    pub preserves_placement: bool,
}

impl Document {
    fn linked_instance(&self, layer: &str) -> Result<&SmartRef, String> {
        let instance = self.smart_layer(layer)?;
        if instance.origin.is_none() {
            return Err(format!("layer {layer:?} has no portable asset link"));
        }
        Ok(instance)
    }

    fn update_origin(&mut self, layer: &str, origin: Option<LinkOrigin>) -> Result<(), String> {
        let link = self.smart_layer(layer)?.link.clone();
        self.require_unlocked_instances(&link)?;
        for instance in self
            .layers
            .iter_mut()
            .filter_map(|item| item.raster.as_mut()?.smart.as_mut())
        {
            if instance.link == link {
                instance.origin.clone_from(&origin);
            }
        }
        Ok(())
    }

    pub(crate) fn edit_asset_link(&mut self, edit: AssetLinkEdit) -> Result<(), String> {
        match edit {
            AssetLinkEdit::Place {
                source,
                layer,
                x,
                y,
                slot,
            } => {
                if self
                    .layers
                    .iter()
                    .filter_map(|layer| layer.raster.as_ref()?.smart.as_ref()?.origin.as_ref())
                    .any(|origin| origin.source_id == source.origin.source_id)
                {
                    return Err("this source ID already belongs to a link; duplicate its layer to reuse it in the project".into());
                }
                let size = [source.source.image.width, source.source.image.height];
                self.place_smart_object(source.source, layer.clone(), x, y)?;
                let index = self.layer_index(&layer)?;
                let placed = &mut self.layers[index];
                let mut box_of = Slot::of(placed, None, size);
                box_of.edit(slot)?;
                [placed.x, placed.y, placed.width, placed.height] = box_of.place(size);
                if let Some(instance) = placed
                    .raster
                    .as_mut()
                    .and_then(|raster| raster.smart.as_mut())
                {
                    instance.slot = Some(box_of);
                }
                self.update_origin(&layer, Some(source.origin))
            }
            AssetLinkEdit::Embed { layer } => {
                self.linked_instance(&layer)?;
                self.update_origin(&layer, None)
            }
            AssetLinkEdit::Relink { source, layer } => {
                let old = self
                    .linked_instance(&layer)?
                    .origin
                    .as_ref()
                    .expect("linked origin");
                if old.source_id != source.origin.source_id {
                    return Err("the selected source ID does not match this link".into());
                }
                if old.sha256 != source.origin.sha256 {
                    return Err("the selected file differs from the last linked source; review it before refreshing".into());
                }
                self.update_origin(&layer, Some(source.origin))
            }
            AssetLinkEdit::Refresh {
                source,
                layer,
                expected_source,
                slot,
            } => {
                let old = self
                    .linked_instance(&layer)?
                    .origin
                    .as_ref()
                    .expect("linked origin");
                if old.source_id != source.origin.source_id {
                    return Err("the selected source ID does not match this link".into());
                }
                if expected_source.is_some_and(|expected| expected != source.origin.sha256) {
                    return Err("the selected source changed after preview; review it again".into());
                }
                self.replace_smart_source(&layer, source.source, slot)?;
                self.update_origin(&layer, Some(source.origin))
            }
        }
    }

    pub fn asset_source_id(&self, layer: &str) -> Result<&str, String> {
        Ok(self
            .linked_instance(layer)?
            .origin
            .as_ref()
            .expect("linked origin")
            .source_id())
    }

    pub fn linked_assets(&self) -> Vec<LinkedAsset> {
        let mut links = BTreeMap::new();
        for layer in &self.layers {
            let Some(raster) = &layer.raster else {
                continue;
            };
            let Some(smart) = &raster.smart else {
                continue;
            };
            let Some(origin) = &smart.origin else {
                continue;
            };
            links
                .entry(&smart.link)
                .or_insert_with(|| LinkedAsset {
                    layer: layer.id.clone(),
                    link: smart.link.clone(),
                    origin: origin.clone(),
                    copies: Vec::new(),
                    width: raster.width,
                    height: raster.height,
                    preview: raster.asset.clone(),
                    status: "unchecked",
                })
                .copies
                .push(layer.id.clone());
        }
        links.into_values().collect()
    }

    pub fn review_asset_link(
        &self,
        revision: u64,
        layer: &str,
        candidate: Option<&PreparedLinkedAsset>,
        missing: bool,
    ) -> Result<AssetLinkReview, String> {
        let mut link = self
            .linked_assets()
            .into_iter()
            .find(|item| item.copies.iter().any(|id| id == layer))
            .ok_or_else(|| format!("layer {layer:?} has no portable asset link"))?;
        if candidate.is_some_and(|file| file.origin.source_id != link.origin.source_id) {
            return Err("the selected source ID does not match this link".into());
        }
        link.layer = layer.to_owned();
        let status = if let Some(candidate) = candidate {
            if candidate.origin.sha256 == link.origin.sha256 {
                "same"
            } else {
                "different"
            }
        } else if missing {
            "missing"
        } else {
            "unchecked"
        };
        Ok(AssetLinkReview {
            revision,
            status,
            pixels_match: candidate.map(|asset| asset.source.source.preview == link.preview),
            width: candidate.map(|asset| asset.source.image.width),
            height: candidate.map(|asset| asset.source.image.height),
            candidate: candidate.map(|asset| asset.origin.clone()),
            preserves_placement: true,
            link,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetVariant {
    version: u32,
    name: String,
    visibility: BTreeMap<String, bool>,
}

#[derive(Serialize)]
pub struct VariantPreview {
    pub revision: u64,
    pub name: String,
    pub layers: Vec<VariantLayer>,
}

#[derive(Serialize)]
pub struct VariantLayer {
    pub layer: String,
    pub source_id: String,
    pub before: bool,
    pub after: bool,
}

impl AssetVariant {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > ASSET_VARIANT_MAX_BYTES {
            return Err("asset variants accept up to 32 KiB".into());
        }
        let result: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if result.version != 1
            || result.name.trim() != result.name
            || result.name.is_empty()
            || result.name.chars().count() > 100
            || result.name.chars().any(char::is_control)
            || !(1..=64).contains(&result.visibility.len())
        {
            return Err("expected a version 1 variant with a name and 1 to 64 source IDs".into());
        }
        for id in result.visibility.keys() {
            check_source_id(id)?;
        }
        Ok(result)
    }

    fn prepare(&self, snapshot: &Snapshot) -> Result<(VariantPreview, Vec<Value>), ProjectError> {
        let mut matched = BTreeSet::new();
        let mut layers = Vec::new();
        for layer in &snapshot.document.layers {
            let Some(origin) = layer
                .raster
                .as_ref()
                .and_then(|raster| raster.smart.as_ref())
                .and_then(|smart| smart.origin.as_ref())
            else {
                continue;
            };
            let Some(&visible) = self.visibility.get(&origin.source_id) else {
                continue;
            };
            matched.insert(origin.source_id.as_str());
            layers.push(VariantLayer {
                layer: layer.id.clone(),
                source_id: origin.source_id.clone(),
                before: layer.visible,
                after: visible,
            });
        }
        if let Some(missing) = self
            .visibility
            .keys()
            .find(|id| !matched.contains(id.as_str()))
        {
            return Err(ProjectError::InvalidEdit(format!(
                "no linked layer uses source ID {missing:?}"
            )));
        }
        let changes = layers
            .iter()
            .filter(|layer| layer.before != layer.after)
            .map(|layer| json!({"op":"set","id":layer.layer,"visible":layer.after}))
            .collect::<Vec<_>>();
        let mut preview = snapshot.document.clone();
        preview.edit(&changes).map_err(ProjectError::InvalidEdit)?;
        Ok((
            VariantPreview {
                revision: snapshot.revision,
                name: self.name.clone(),
                layers,
            },
            changes,
        ))
    }
}

impl ProjectFile {
    pub fn linked_asset_snapshot(&self, revision: u64) -> Result<Snapshot, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        Ok(snapshot)
    }

    pub fn apply_asset_variant(
        &self,
        revision: u64,
        variant: &AssetVariant,
        preview: bool,
    ) -> Result<VariantPreview, ProjectError> {
        let snapshot = self.linked_asset_snapshot(revision)?;
        let (mut report, changes) = variant.prepare(&snapshot)?;
        if !preview && !changes.is_empty() {
            report.revision = self
                .update(
                    Some(revision),
                    ProjectEdit::Batch(EditBatch::try_from(changes)?),
                )?
                .revision;
        }
        Ok(report)
    }
}
