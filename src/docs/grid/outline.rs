use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{GRID_MAX_CELLS, GRID_MAX_ROWS};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct OutlineRow {
    pub(super) level: u8,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) collapsed: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Outline {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) rows: BTreeMap<u32, OutlineRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) summary_below: Option<bool>,
}

impl Outline {
    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.summary_below.is_none()
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if self.rows.len() > GRID_MAX_CELLS
            || self.rows.iter().any(|(row, outline)| {
                !(1..=GRID_MAX_ROWS).contains(row)
                    || outline.level > 7
                    || outline.level == 0 && !outline.collapsed
            })
        {
            return Err("Invalid or excessive worksheet row outline".into());
        }
        Ok(())
    }
}
