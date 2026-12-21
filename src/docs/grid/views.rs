use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Sheet, filter::RangeFilter, freeze::FreezePanes};
use crate::{presentation::validate_name, valid_layer_id};

const MAX_VIEWS_PER_SHEET: usize = 16;
const MAX_VIEW_BYTES: usize = 24 * 1024;
const MAX_WORKBOOK_VIEW_BYTES: usize = 256 * 1024;
const MAX_NAME: usize = 96;
const MAX_ID: usize = 48;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    id: String,
    name: String,
    panes: FreezePanes,
    filter: Option<RangeFilter>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SheetViewEdit {
    sheet: String,

    edit: ViewAction,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum ViewAction {
    Save { id: String, name: String },
    Replace { id: String },
    Rename { id: String, name: String },
    Delete { id: String },
    Restore { id: String },
}

fn view_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    validate_name(name)?;
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(format!(
            "A sheet view needs a name of 1 to {MAX_NAME} UTF-8 bytes"
        ));
    }
    Ok(name.to_owned())
}

pub(super) fn validate_all(sheets: &[Sheet]) -> Result<(), String> {
    let mut total = 0;
    for sheet in sheets {
        if sheet.views.len() > MAX_VIEWS_PER_SHEET {
            return Err(format!(
                "A worksheet supports at most {MAX_VIEWS_PER_SHEET} saved views"
            ));
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for view in &sheet.views {
            if view.id.len() > MAX_ID || !valid_layer_id(&view.id) || !ids.insert(&view.id) {
                return Err(format!("Invalid or duplicate sheet view ID {:?}", view.id));
            }
            if view_name(&view.name)? != view.name || !names.insert(view.name.to_lowercase()) {
                return Err(format!(
                    "Invalid or duplicate sheet view name {:?}",
                    view.name
                ));
            }
            view.panes.validate()?;
            if let Some(filter) = &view.filter {
                let mut canonical = filter.clone();
                canonical.normalize()?;
                if &canonical != filter {
                    return Err("A saved sheet view contains a noncanonical filter".into());
                }
            }
            let size = serde_json::to_vec(view)
                .map_err(|error| error.to_string())?
                .len();
            if size > MAX_VIEW_BYTES {
                return Err("Saved view exceeds the 24 KiB definition limit".into());
            }
            total += size;
            if total > MAX_WORKBOOK_VIEW_BYTES {
                return Err("Saved views exceed the 256 KiB workbook definition limit".into());
            }
        }
    }
    Ok(())
}

impl Sheet {
    fn capture_view(&self, id: String, name: String) -> Result<View, String> {
        if self.freeze_import_warning.is_some() {
            return Err(
                "Set an ordinary pane boundary before saving a view of this imported worksheet"
                    .into(),
            );
        }
        let mut filter = self.range_filter.clone();
        if let Some(criteria) = &mut filter {
            criteria.normalize()?;
        }
        Ok(View {
            id,
            name,
            filter,
            panes: self.freeze_panes,
        })
    }

    fn view_index(&self, id: &str) -> Result<usize, String> {
        self.views
            .iter()
            .position(|view| view.id == id)
            .ok_or_else(|| format!("Unknown sheet view {id:?} on worksheet {:?}", self.id))
    }

    fn check_view(&self, view: &View) -> Result<(), String> {
        if self.freeze_import_warning.is_some() {
            return Err("Resolve the imported pane warning by setting an ordinary freeze boundary before restoring a view".into());
        }
        if let Some(filter) = &view.filter {
            filter.validate_sheet(self)?;
        }
        Ok(())
    }

    fn matches_view(&self, view: &View) -> bool {
        self.freeze_panes == view.panes && self.range_filter == view.filter
    }
}

impl Document {
    /// Lists named view definitions for one worksheet. The data itself is never saved in a view.
    pub fn sheet_views(&self, id: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let sheet = &docs.sheets[docs.sheet_index(id)?];
        Ok(json!({
            "sheet":sheet.id, "name":sheet.name,
            "views":sheet.views,
            "active":{"panes":sheet.freeze_panes,"filter":sheet.range_filter},
            "native_project_only":true,
        }))
    }

    /// Computes the expected view change against the current worksheet and its formulas.
    pub fn preview_sheet_view(&self, sheet: &str, id: &str) -> Result<Value, String> {
        let docs = self.docs.as_ref().ok_or("This project has no worksheets")?;
        let worksheet = &docs.sheets[docs.sheet_index(sheet)?];
        let view = &worksheet.views[worksheet.view_index(id)?];
        worksheet.check_view(view)?;
        let before = json!({
            "panes":self.sheet_freeze_panes(sheet)?,
            "rows":self.sheet_range_filter(sheet)?,
        });
        let changed = !worksheet.matches_view(view);
        let after = if changed {
            let mut candidate = self.clone();
            candidate.edit_sheet_view(SheetViewEdit {
                sheet: sheet.to_owned(),
                edit: ViewAction::Restore { id: id.to_owned() },
            })?;
            candidate.docs_mut()?.calculate_grid()?;
            json!({
                "panes":candidate.sheet_freeze_panes(sheet)?,
                "rows":candidate.sheet_range_filter(sheet)?,
            })
        } else {
            before.clone()
        };
        Ok(
            json!({"sheet":worksheet.id,"view":view,"changed":changed,"before":before,"after":after}),
        )
    }

    pub(crate) fn preview_sheet_view_edit(&self, edit: &SheetViewEdit) -> Result<Value, String> {
        let ViewAction::Restore { id } = &edit.edit else {
            return Err("Sheet view preview requires a restore action".into());
        };
        self.preview_sheet_view(&edit.sheet, id)
    }

    pub(crate) fn edit_sheet_view(&mut self, edit: SheetViewEdit) -> Result<(), String> {
        let docs = self.docs_mut()?;
        let index = docs.sheet_index(&edit.sheet)?;
        let sheet = &mut docs.sheets[index];
        match edit.edit {
            ViewAction::Save { id, name } => {
                let name = view_name(&name)?;
                sheet.views.push(sheet.capture_view(id, name)?);
            }
            ViewAction::Replace { id } => {
                let index = sheet.view_index(&id)?;
                let old = &sheet.views[index];
                let new = sheet.capture_view(id, old.name.clone())?;
                if new == *old {
                    return Err("This sheet view already stores the active panes and filter".into());
                }
                sheet.views[index] = new;
            }
            ViewAction::Rename { id, name } => {
                let index = sheet.view_index(&id)?;
                let name = view_name(&name)?;
                if sheet.views[index].name == name {
                    return Err("This sheet view already has that name".into());
                }
                sheet.views[index].name = name;
            }
            ViewAction::Delete { id } => {
                let index = sheet.view_index(&id)?;
                sheet.views.remove(index);
            }
            ViewAction::Restore { id } => {
                let view = &sheet.views[sheet.view_index(&id)?];
                sheet.check_view(view)?;
                if sheet.matches_view(view) {
                    return Err(
                        "This sheet view already matches the active panes and filter".into(),
                    );
                }
                docs.grid_dirty |= sheet.range_filter != view.filter;
                sheet.freeze_panes = view.panes;
                sheet.range_filter = view.filter.clone();
            }
        }
        validate_all(&docs.sheets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Document {
        let mut document = Document::new_docs().unwrap();
        document.edit(&[
            json!({"op":"add_sheet","id":"stock","name":"Stock"}),
            json!({"op":"add_sheet","id":"other","name":"Other"}),
            json!({"op":"set_range","sheet":"stock","start":"A1","values":[
                ["ID","Site","Qty"],["a","North","=Other!A1"],["b","South",4],["c","North",7]
            ]}),
            json!({"op":"set_cell","sheet":"other","cell":"A1","input":"2"}),
            json!({"op":"set_freeze_panes","sheet":"stock","anchor":"B2"}),
            json!({"op":"set_range_filter","sheet":"stock","filter":{"range":"A1:C4","criteria":[
                {"column":"B","condition":{"kind":"text","values":["North"]}},
                {"column":"C","condition":{"kind":"number","operator":"greater_than","value":3}}
            ]}}),
            edit("stock",json!({"action":"save","id":"north","name":"North stock"})),
        ]).unwrap();
        document
    }

    fn edit(sheet: &str, edit: Value) -> Value {
        json!({"op":"sheet_view","sheet":sheet,"edit":edit})
    }

    #[test]
    fn restore_uses_current_cross_sheet_formula_filter_without_touching_inputs() {
        let mut doc = fixture();
        assert_eq!(
            doc.sheet_range_filter("stock").unwrap()["visible_data_rows"],
            json!([4])
        );
        doc.edit(&[
            json!({"op":"set_freeze_panes","sheet":"stock","anchor":"A1"}),
            json!({"op":"set_range_filter","sheet":"stock","filter":null}),
            json!({"op":"set_cell","sheet":"other","cell":"A1","input":"9"}),
        ])
        .unwrap();
        let rows = doc.sheet_range("stock", "A1:C4").unwrap()["rows"].clone();
        let other = doc.sheet_range("other", "A1").unwrap();
        let prepared = doc.preview_sheet_view("stock", "north").unwrap();
        assert_eq!(prepared["before"]["panes"]["anchor"], "A1");
        assert_eq!(prepared["after"]["panes"]["anchor"], "B2");
        assert_eq!(
            prepared["after"]["rows"]["visible_data_rows"],
            json!([2, 4])
        );
        assert_eq!(prepared["after"]["rows"]["filtered_rows"], json!([3]));
        assert!(doc.sheet_range_filter("stock").unwrap()["filter"].is_null());
        doc.edit(&[edit("stock", json!({"action":"restore","id":"north"}))])
            .unwrap();
        assert_eq!(
            doc.sheet_range_filter("stock").unwrap(),
            prepared["after"]["rows"]
        );
        assert_eq!(doc.sheet_range("stock", "A1:C4").unwrap()["rows"], rows);
        assert_eq!(doc.sheet_range("other", "A1").unwrap(), other);
        assert_eq!(
            doc.preview_sheet_view("stock", "north").unwrap()["changed"],
            false
        );
        assert!(
            doc.edit(&[edit("stock", json!({"action":"restore","id":"north"}))])
                .is_err()
        );
        assert!(doc.preview_sheet_view("other", "north").is_err());
    }

    #[test]
    fn view_identity_stays_stable_and_refuses_duplicate_names_and_noops() {
        let mut doc = fixture();
        let baseline = doc.sheet_views("stock").unwrap();
        assert!(
            doc.edit(&[edit(
                "stock",
                json!({"action":"save","id":"other","name":" north STOCK "})
            )])
            .is_err()
        );
        assert!(
            doc.edit(&[edit("stock", json!({"action":"replace","id":"north"}))])
                .is_err()
        );
        assert_eq!(doc.sheet_views("stock").unwrap(), baseline);
        doc.edit(&[edit(
            "stock",
            json!({"action":"rename","id":"north","name":"North roster"}),
        )])
        .unwrap();
        assert_eq!(doc.sheet_views("stock").unwrap()["views"][0]["id"], "north");
        doc.edit(&[
            json!({"op":"set_freeze_panes","sheet":"stock","anchor":"C3"}),
            edit("stock", json!({"action":"replace","id":"north"})),
        ])
        .unwrap();
        assert_eq!(
            doc.sheet_views("stock").unwrap()["views"][0]["panes"]["rows"],
            2
        );
        let active = doc.sheet_views("stock").unwrap()["active"].clone();
        doc.edit(&[edit("stock", json!({"action":"delete","id":"north"}))])
            .unwrap();
        assert_eq!(doc.sheet_views("stock").unwrap()["views"], json!([]));
        assert_eq!(doc.sheet_views("stock").unwrap()["active"], active);
    }

    #[test]
    fn dormant_view_survives_a_table_and_restore_refuses_the_intersection() {
        let mut doc = fixture();
        doc.edit(&[
            json!({"op":"set_range_filter","sheet":"stock","filter":null}),
            json!({"op":"add_table","sheet":"stock","id":"table","name":"StockTable","range":"A1:C4"}),
        ]).unwrap();
        assert!(
            doc.preview_sheet_view("stock", "north")
                .unwrap_err()
                .contains("table")
        );
        assert!(
            doc.edit(&[edit("stock", json!({"action":"restore","id":"north"}))])
                .is_err()
        );
        assert!(doc.sheet_range_filter("stock").unwrap()["filter"].is_null());
    }
}
