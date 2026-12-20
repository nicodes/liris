use std::{borrow::Cow, collections::HashSet};

use serde::{Deserialize, Serialize};

use super::{Document, serialize_dimension, valid_dimension, valid_layer_id};

const MAX_ID_BYTES: usize = 128;

/// A named viewport into the document's shared artwork coordinates.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artboard {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    #[serde(serialize_with = "serialize_dimension")]
    pub width: f64,
    #[serde(serialize_with = "serialize_dimension")]
    pub height: f64,
    #[serde(default)]
    pub locked: bool,
}

pub(super) struct BoardPatch {
    pub(super) name: Option<String>,
    pub(super) x: Option<f64>,
    pub(super) y: Option<f64>,
    pub(super) width: Option<f64>,
    pub(super) height: Option<f64>,
    pub(super) locked: Option<bool>,
}

impl Artboard {
    /// Checks the bounded ASCII identifier used for artboard lookup and export names.
    pub fn is_valid_id(id: &str) -> bool {
        id.len() <= MAX_ID_BYTES && valid_layer_id(id)
    }

    fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.name.trim().is_empty()
            || self.name.chars().any(|character| {
                character.is_control()
                    || matches!(
                        character,
                        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                    )
            })
        {
            return Err(format!(
                "artboard {:?} requires a nonempty name without control characters",
                self.id
            ));
        }
        if !self.x.is_finite() || !self.y.is_finite() {
            return Err(format!("artboard {:?} origin must be finite", self.id));
        }
        if !valid_dimension(self.width) || !valid_dimension(self.height) {
            return Err(format!(
                "artboard {:?} dimensions must be between 1 and {}",
                self.id,
                u32::MAX
            ));
        }
        for (origin, extent) in [(self.x, self.width), (self.y, self.height)] {
            let end = origin + extent;
            if !end.is_finite() || end <= origin {
                return Err(format!(
                    "artboard {:?} requires finite, distinct viewport edges",
                    self.id
                ));
            }
        }
        Ok(())
    }

    fn require_unlocked(&self) -> Result<(), String> {
        if self.locked {
            return Err(format!("artboard {:?} is locked", self.id));
        }
        Ok(())
    }

    fn patch(&mut self, fields: BoardPatch) -> Result<(), String> {
        if fields.locked != Some(false)
            || fields.name.is_some()
            || fields.x.is_some()
            || fields.y.is_some()
            || fields.width.is_some()
            || fields.height.is_some()
        {
            self.require_unlocked()?;
        }
        if let Some(name) = fields.name {
            self.name = name;
        }
        if let Some(x) = fields.x {
            self.x = x;
        }
        if let Some(y) = fields.y {
            self.y = y;
        }
        if let Some(width) = fields.width {
            self.width = width;
        }
        if let Some(height) = fields.height {
            self.height = height;
        }
        if let Some(locked) = fields.locked {
            self.locked = locked;
        }
        self.validate()
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if Artboard::is_valid_id(id) {
        Ok(())
    } else {
        Err(format!("invalid artboard ID {id:?}"))
    }
}

fn board_index(boards: &[Artboard], id: &str) -> Result<usize, String> {
    validate_id(id)?;
    boards
        .iter()
        .position(|board| board.id == id)
        .ok_or_else(|| format!("unknown artboard {id:?}"))
}

impl Document {
    /// Returns the ordered export viewports, including the implicit viewport of a legacy document.
    pub fn artboards(&self) -> Cow<'_, [Artboard]> {
        match &self.artboards {
            Some(boards) => Cow::Borrowed(boards),
            None => Cow::Owned(vec![self.implicit_artboard()]),
        }
    }

    fn implicit_artboard(&self) -> Artboard {
        Artboard {
            id: "main".into(),
            name: "Artboard 1".into(),
            x: 0.0,
            y: 0.0,
            width: self.width,
            height: self.height,
            locked: false,
        }
    }

    fn explicit_artboards(&mut self) -> &mut Vec<Artboard> {
        if self.artboards.is_none() {
            self.artboards = Some(vec![self.implicit_artboard()]);
        }
        self.artboards
            .as_mut()
            .expect("artboards have been initialized")
    }

    pub(super) fn add_board(&mut self, board: Artboard) -> Result<(), String> {
        board.validate()?;
        let boards = self.explicit_artboards();
        if boards.iter().any(|previous| previous.id == board.id) {
            return Err(format!("duplicate artboard ID {:?}", board.id));
        }
        boards.push(board);
        Ok(())
    }

    pub(super) fn set_board(&mut self, id: &str, fields: BoardPatch) -> Result<(), String> {
        if self.managed_publication_board(id) {
            return Err(
                "manage publication boards through the publication page and parent controls".into(),
            );
        }
        let boards = self.explicit_artboards();
        let index = board_index(boards, id)?;
        boards[index].patch(fields)
    }

    pub(super) fn fit_board(&mut self, id: &str, target: Option<&str>) -> Result<(), String> {
        if self.managed_publication_board(id) {
            return Err(
                "manage publication boards through the publication page and parent controls".into(),
            );
        }
        let boards = self.artboards();
        let board = &boards[board_index(&boards, id)?];
        board.require_unlocked()?;
        let bounds = self.fit_viewport(board, target)?;
        self.set_board(
            id,
            BoardPatch {
                name: None,
                x: Some(bounds.x),
                y: Some(bounds.y),
                width: Some(bounds.width),
                height: Some(bounds.height),
                locked: None,
            },
        )
    }

    pub(super) fn remove_board(&mut self, id: &str) -> Result<(), String> {
        if self.managed_publication_board(id) {
            return Err(
                "manage publication boards through the publication page and parent controls".into(),
            );
        }
        let boards = self.explicit_artboards();
        let index = board_index(boards, id)?;
        boards[index].require_unlocked()?;
        if boards.len() == 1 {
            return Err("cannot remove the last artboard".into());
        }
        boards.remove(index);
        self.board_color_modes.remove(id);
        self.remove_board_interactions(id);
        self.remove_artwork_guides(id);
        self.artwork_views.retain(|view| view.board != id);
        Ok(())
    }

    pub(super) fn reorder_board(&mut self, id: &str, index: usize) -> Result<(), String> {
        if self.managed_publication_board(id) {
            return Err(
                "manage publication boards through the publication page and parent controls".into(),
            );
        }
        let boards = self.explicit_artboards();
        let current = board_index(boards, id)?;
        boards[current].require_unlocked()?;
        if index >= boards.len() {
            return Err(format!("artboard index {index} is out of bounds"));
        }
        let board = boards.remove(current);
        boards.insert(index, board);
        Ok(())
    }

    pub(super) fn validate_artboards(&self) -> Result<(), String> {
        let Some(boards) = &self.artboards else {
            return Ok(());
        };
        if boards.is_empty() {
            return Err("document requires at least one artboard".into());
        }
        let mut ids = HashSet::new();
        for board in boards {
            board.validate()?;
            if !ids.insert(&board.id) {
                return Err(format!("duplicate artboard ID {:?}", board.id));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn board_add(id: &str) -> Value {
        json!({"op":"add_board","id":id,"name":"Detail","x":20,"y":14,"width":72,"height":64})
    }

    #[test]
    fn legacy_viewport_is_implicit_and_keeps_the_original_svg() {
        let mut doc: Document = serde_json::from_value(json!({
            "width": 192, "height": 96, "layers": [], "selection": null,
        }))
        .unwrap();
        assert_eq!(
            doc.artboards().as_ref(),
            &[Artboard {
                id: "main".into(),
                name: "Artboard 1".into(),
                x: 0.0,
                y: 0.0,
                width: 192.0,
                height: 96.0,
                locked: false,
            }]
        );
        assert_eq!(
            doc.svg().unwrap(),
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"192\" height=\"96\" viewBox=\"0 0 192 96\">\n</svg>\n",
        );
        assert_eq!(doc.svg_for_board("main").unwrap(), doc.svg().unwrap());
        doc.edit(&[
            json!({"op":"create","id":"main","kind":"rectangle","x":1,"y":1,"width":4,"height":4}),
        ])
        .unwrap();
        assert!(doc.inspect().get("artboards").is_none());
        assert!(doc.svg_for_board("@selection").is_err());
    }

    #[test]
    fn fractional_viewport_round_trips_and_keeps_whole_json_numbers() {
        let width = 31.250_000_000_000_014;
        let mut doc = Document::new_sized(width, 20.0).unwrap();
        assert_eq!(doc.inspect()["width"], json!(width));
        assert_eq!(doc.inspect()["height"], json!(20));
        assert!(doc.inspect().get("artboards").is_none());
        let implicit = doc.svg().unwrap();
        assert!(implicit.contains(&format!(r#"viewBox="0 0 {width} 20""#)));

        doc.edit(&[
            json!({"op":"add_board","id":"detail","name":"Detail","x":5.25,"y":7.9,"width":22.5,"height":23}),
            json!({"op":"set_board","id":"main","height":20.25}),
        ]).unwrap();
        let view = doc.inspect();
        assert_eq!(view["artboards"][0]["width"], json!(width));
        assert_eq!(view["artboards"][0]["height"], json!(20.25));
        assert_eq!(view["artboards"][1]["width"], json!(22.5));
        assert_eq!(view["artboards"][1]["height"], json!(23));
        let reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect(), view);
        assert_eq!(reopened.svg(), doc.svg());
        assert!(
            reopened
                .svg_for_board("detail")
                .unwrap()
                .contains(r#"viewBox="5.25 7.9 22.5 23""#)
        );
        for invalid in [f64::NAN, f64::INFINITY, 0.8, f64::from(u32::MAX) + 0.5] {
            assert!(Document::new_sized(invalid, 1.0).is_err());
            assert!(Document::new_sized(1.0, invalid).is_err());
        }
    }

    #[test]
    fn reordering_changes_default_crop_and_preserves_shared_artwork() {
        let mut doc = Document::new(192, 96).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"base","x":10,"y":15,"width":86,"height":48,"fill":"#205c68"}),
            json!({"op":"create","kind":"ellipse","id":"disk","x":53,"y":3,"width":48,"height":44,"fill":"#fe824e"}),
            json!({"op":"group","id":"pair","members":["base","disk"]}),
            json!({"op":"create","kind":"path","id":"left","x":-16,"y":8,"width":4,"height":4,"d":"M0 0 L3 2"}),
            json!({"op":"create","kind":"rectangle","id":"hidden","x":25,"y":20,"width":4,"height":4,"visible":false}),
            json!({"op":"select","id":"disk"}),
        ]).unwrap();
        let original = doc.inspect();
        let original_svg = doc.svg().unwrap();
        doc.edit(&[board_add("detail")]).unwrap();
        assert_eq!(doc.svg().unwrap(), original_svg);
        let detail = doc.svg_for_board("detail").unwrap();
        assert!(detail.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"72\" height=\"64\" viewBox=\"20 14 72 64\">\n"));
        assert_eq!(
            detail.split_once('\n').unwrap().1,
            original_svg.split_once('\n').unwrap().1
        );
        assert!(detail.contains("id=\"left\""));
        assert!(!detail.contains("id=\"hidden\""));
        doc.edit(&[json!({"op":"reorder_board","id":"detail","index":0})])
            .unwrap();
        assert_eq!(doc.svg().unwrap(), detail);
        let reopened: Document =
            serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(reopened.artboards()[0].id, "detail");
        assert_eq!(reopened.artboards()[1].id, "main");
        assert_eq!(reopened.svg_for_board("main").unwrap(), original_svg);
        let mut state = reopened.inspect();
        assert_eq!(
            state.as_object_mut().unwrap().remove("artboards").unwrap()[0]["name"],
            "Detail"
        );
        assert_eq!(state, original);
    }

    #[test]
    fn locks_board_changes_and_uses_separate_ids_and_initial_selection_rules() {
        let mut doc = Document::new(40, 32).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"detail","x":10,"y":15,"width":12,"height":8}),
            json!({"op":"select","id":"detail"}),
            board_add("detail"),
            json!({"op":"set_board","id":"detail","locked":true}),
        ]).unwrap();
        let original = doc.inspect();
        for change in [
            json!({"op":"set_board","id":"detail","locked":false,"width":11}),
            json!({"op":"set_board","id":"detail","name":"New"}),
            json!({"op":"remove_board","id":"detail"}),
            json!({"op":"reorder_board","id":"detail","index":0}),
            json!({"op":"set_board","id":"@selection","locked":false}),
            json!({"op":"remove_board","id":"@selection"}),
            json!({"op":"reorder_board","id":"@selection","index":0}),
            board_add("@selection"),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_board","id":"main","x":1}), change])
                    .is_err()
            );
            assert_eq!(doc.inspect(), original);
        }
        doc.edit(&[
            json!({"op":"set_board","id":"detail","locked":false}),
            json!({"op":"set_board","id":"detail","name":"Détail & scène 👩‍🎨","x":-1.25,"y":2.5,"width":12,"height":15}),
            json!({"op":"remove_board","id":"main"}),
        ]).unwrap();
        assert_eq!(doc.inspect()["selection"], "detail");
        assert_eq!(doc.inspect()["layers"], original["layers"]);
        assert_eq!(doc.artboards()[0].name, "Détail & scène 👩‍🎨");
        assert!(doc.svg().unwrap().contains("viewBox=\"-1.25 2.5 12 15\""));
        assert!(doc.svg_for_board("main").is_err());
        assert!(
            doc.edit(&[json!({"op":"remove_board","id":"detail"})])
                .unwrap_err()
                .contains("last artboard")
        );
    }

    #[test]
    fn rejects_invalid_board_edits_and_corrupt_persisted_board_lists() {
        let mut doc = Document::new(192, 96).unwrap();
        let original = doc.inspect();
        for change in [
            board_add("main"),
            board_add("3rd"),
            board_add(&"a".repeat(MAX_ID_BYTES + 1)),
            json!({"op":"add_board","id":"d","name":" ","x":0,"y":0,"width":72,"height":64}),
            json!({"op":"set_board","id":"main","name":"line\nbreak"}),
            json!({"op":"set_board","id":"main","name":"bad direction\u{202e}"}),
            json!({"op":"set_board","id":"main","width":0}),
            json!({"op":"set_board","id":"main","height":-1}),
            json!({"op":"set_board","id":"main","height":0.8}),
            json!({"op":"set_board","id":"main","width":4294967295.5}),
            json!({"op":"set_board","id":"main","x":1e300}),
            json!({"op":"set_board","id":"main","y":-1e300}),
            json!({"op":"set_board","id":"main","x":null}),
            json!({"op":"set_board","id":"main","other":4}),
            json!({"op":"set_board","id":"missing","locked":true}),
            json!({"op":"reorder_board","id":"main","index":1}),
            json!({"op":"remove_board","id":"main"}),
        ] {
            assert!(
                doc.edit(std::slice::from_ref(&change)).is_err(),
                "accepted {change}"
            );
            assert_eq!(doc.inspect(), original);
        }
        let first = serde_json::to_value(&doc.artboards()[0]).unwrap();
        let mut invalid_name = first.clone();
        invalid_name["name"] = json!("\t");
        let mut invalid_field = first.clone();
        invalid_field["unknown"] = json!(true);
        for boards in [
            json!([]),
            json!(null),
            json!([first, first]),
            json!([invalid_name]),
            json!([invalid_field]),
        ] {
            let mut state = original.clone();
            state["artboards"] = boards;
            assert!(
                serde_json::from_value::<Document>(state.clone()).is_err(),
                "accepted {state}"
            );
        }
    }
}
