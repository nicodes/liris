use serde::{Deserialize, Serialize};

use super::{Document, ObjPlacement, pool::MeshPool};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    asset: String,
    name: String,
    triangles: usize,
}

impl Source {
    pub(super) fn asset(&self) -> &str {
        &self.asset
    }

    pub(super) fn validate(&self, pool: &MeshPool) -> Result<(), String> {
        validate_name(&self.name)?;
        if self.triangles != pool.get(&self.asset)?.summary.triangles {
            return Err("Sculpt detail source does not match its saved mesh".into());
        }
        Ok(())
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || name.trim() != name
        || matches!(name, "." | "..")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(
            "Sculpt detail source needs a display name of 1–128 bytes without path separators"
                .into(),
        );
    }
    Ok(())
}

pub struct SculptDetailSource {
    placement: ObjPlacement,
    name: String,
}

impl SculptDetailSource {
    pub(crate) fn new(bytes: &[u8], name: &str) -> Result<Self, String> {
        validate_name(name)?;
        Ok(Self {
            placement: ObjPlacement::new(bytes)?,
            name: name.into(),
        })
    }
}

impl Document {
    pub(crate) fn set_sculpt_detail_source(
        &mut self,
        edit: Option<SculptDetailSource>,
    ) -> Result<(), String> {
        let sculpt = self
            .sculpt
            .as_mut()
            .ok_or("A Sculpt target mesh is required")?;
        if let Some(edit) = edit {
            let ObjPlacement { asset, digest } = edit.placement;
            sculpt.bake_source = Some(Source {
                asset: digest.clone(),
                name: edit.name,
                triangles: asset.summary.triangles,
            });
            self.mesh_assets.0.insert(digest, asset);
        } else if sculpt.bake_source.take().is_none() {
            return Err("No Sculpt detail source is installed".into());
        }
        Ok(())
    }

    pub fn sculpt_detail_source(&self) -> serde_json::Value {
        serde_json::json!(
            self.sculpt
                .as_ref()
                .and_then(|sculpt| sculpt.bake_source.as_ref())
        )
    }
}
