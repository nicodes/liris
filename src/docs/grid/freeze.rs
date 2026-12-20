use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Address, Document, GRID_MAX_COLUMNS, GRID_MAX_ROWS};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct FreezePanes {
    pub(super) rows: u32,
    pub(super) columns: u32,
}

impl FreezePanes {
    pub(super) fn from_anchor(address: Address) -> Self {
        Self {
            rows: address.row(),
            columns: address.col(),
        }
    }

    pub(super) fn anchor(self) -> Address {
        Address::new(self.rows, self.columns)
    }

    pub(super) fn is_clear(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn validate(self) -> Result<(), String> {
        if self.rows >= GRID_MAX_ROWS || self.columns >= GRID_MAX_COLUMNS {
            return Err(
                "Frozen rows and columns must leave a scrollable row and column in the sheet"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FreezeImportWarning {
    UnsupportedPane,
    AmbiguousViews,
    InvalidPane,
}

impl FreezeImportWarning {
    pub(super) fn detail(self) -> &'static str {
        match self {
            Self::UnsupportedPane => {
                "The imported sheet uses a split or unsupported pane layout. Only ordinary frozen panes are carried over."
            }
            Self::AmbiguousViews => {
                "The imported sheet has multiple pane views or a nonprimary pane view. Its pane view was omitted."
            }
            Self::InvalidPane => {
                "The imported sheet has invalid frozen pane coordinates. Its pane view was omitted."
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetFreezePanes {
    sheet: String,
    anchor: Option<String>,
}

impl Document {
    /// Reads the stored freeze boundary and any pane import diagnostic for a worksheet.
    pub fn sheet_freeze_panes(&self, sheet: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let sheet = &docs.sheets[docs.sheet_index(sheet)?];
        let freeze = sheet.freeze_panes;
        Ok(json!({
            "sheet":sheet.id,"name":sheet.name,"rows":freeze.rows,"columns":freeze.columns,
            "anchor":freeze.anchor().to_string(),
            "frozen":!freeze.is_clear(),
            "import_warning":sheet.freeze_import_warning.map(|warning|json!({"code":warning,"detail":warning.detail()})),
        }))
    }

    pub(crate) fn set_freeze_panes(&mut self, edit: SetFreezePanes) -> Result<(), String> {
        let freeze = edit
            .anchor
            .as_deref()
            .map(Address::parse)
            .transpose()?
            .map(FreezePanes::from_anchor)
            .unwrap_or_default();
        freeze.validate()?;
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        let sheet = &mut docs.sheets[index];
        if sheet.freeze_panes == freeze && sheet.freeze_import_warning.is_none() {
            return Err("The requested freeze boundary is already saved".into());
        }
        sheet.freeze_panes = freeze;
        sheet.freeze_import_warning = None;
        Ok(())
    }
}
