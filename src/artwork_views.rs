use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, ViewBounds};

const MAX_VIEWS: usize = 25;
const MAX_COORDINATE: f64 = 1_000_000.0;
const MAX_PROOF_EDGE: f64 = 1536.0;

pub(super) fn proof_scale(width: f64, height: f64) -> f64 {
    (MAX_PROOF_EDGE / width.max(height)).min(1.0)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArtworkView {
    pub name: String,
    pub board: String,
    pub bounds: ViewBounds,
}

impl ArtworkView {
    fn proof_scale(&self) -> f64 {
        proof_scale(self.bounds.width, self.bounds.height)
    }

    pub fn inspect(&self) -> Value {
        let ViewBounds {
            x,
            y,
            width,
            height,
        } = self.bounds;
        let scale = self.proof_scale();
        json!({
            "name":self.name,
            "board":self.board,
            "bounds":self.bounds,
            "center":{"x":x + width / 2.0, "y":y + height / 2.0},
            "proof":{"width":(width * scale).round().max(1.0) as u32,
                     "height":(height * scale).round().max(1.0) as u32,
                     "scale":scale}
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArtworkViewArea {
    Rect { bounds: ViewBounds },
    Bounds { target: String },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArtworkViewEdit {
    Add {
        name: String,
        board: String,
        area: ArtworkViewArea,
    },
    Update {
        name: String,
        board: String,
        area: ArtworkViewArea,
    },
    Rename {
        name: String,
        new_name: String,
    },
    Remove {
        name: String,
    },
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > 255
        || name.chars().any(|character| {
            character.is_control()
                || matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err("Artwork view names must contain 1–255 characters without surrounding whitespace or control characters".into());
    }
    Ok(())
}

impl Document {
    pub fn inspect_artwork_views(&self) -> Vec<Value> {
        self.artwork_views
            .iter()
            .map(ArtworkView::inspect)
            .collect()
    }

    fn artwork_view(&self, name: &str) -> Result<&ArtworkView, String> {
        self.artwork_views
            .iter()
            .find(|view| view.name == name)
            .ok_or_else(|| format!("Unknown artwork view {name:?}"))
    }

    pub(super) fn validate_artwork_views(&self) -> Result<(), String> {
        if self.artwork_views.len() > MAX_VIEWS {
            return Err(format!(
                "A project can save at most {MAX_VIEWS} artwork views"
            ));
        }
        let boards = self.artboards();
        let mut names = HashSet::new();
        for view in &self.artwork_views {
            validate_name(&view.name)?;
            if !names.insert(&view.name) {
                return Err(format!("Duplicate artwork view name {:?}", view.name));
            }
            if !boards.iter().any(|board| board.id == view.board) {
                return Err(format!("Unknown artwork view artboard {:?}", view.board));
            }
            let ViewBounds {
                x,
                y,
                width,
                height,
            } = view.bounds;
            if !(1.0..=MAX_COORDINATE).contains(&width)
                || !(1.0..=MAX_COORDINATE).contains(&height)
                || [x, y, x + width, y + height]
                    .iter()
                    .any(|value| !(-MAX_COORDINATE..=MAX_COORDINATE).contains(value))
            {
                return Err("Artwork view bounds must stay within ±1000000 pixels and have dimensions of 1–1000000 pixels".into());
            }
        }
        Ok(())
    }

    fn resolve_artwork_view_area(
        &self,
        board: &str,
        area: ArtworkViewArea,
    ) -> Result<ViewBounds, String> {
        if !self.artboards().iter().any(|item| item.id == board) {
            return Err(format!("Unknown artwork view artboard {board:?}"));
        }
        if self.managed_publication_board(board) {
            return Err("Saved artwork views require an ordinary Draw or Canvas artboard. Publication pages use their own preview.".into());
        }
        match area {
            ArtworkViewArea::Rect { bounds } => Ok(bounds),
            ArtworkViewArea::Bounds { target } => {
                let mut area = self.view_bounds(Some(board), &target)?;
                let width = area.width.max(1.0);
                let height = area.height.max(1.0);
                area.x -= (width - area.width) / 2.0;
                area.y -= (height - area.height) / 2.0;
                area.width = width;
                area.height = height;
                Ok(area)
            }
        }
    }

    pub(super) fn edit_artwork_view(&mut self, edit: ArtworkViewEdit) -> Result<(), String> {
        let previous = self.artwork_views.clone();
        match edit {
            ArtworkViewEdit::Add { name, board, area } => {
                let bounds = self.resolve_artwork_view_area(&board, area)?;
                self.artwork_views.push(ArtworkView {
                    name,
                    board,
                    bounds,
                });
            }
            ArtworkViewEdit::Update { name, board, area } => {
                self.artwork_view(&name)?;
                let bounds = self.resolve_artwork_view_area(&board, area)?;
                let view = self.artwork_views.iter_mut().find(|view| view.name == name);
                if let Some(view) = view {
                    *view = ArtworkView {
                        name,
                        board,
                        bounds,
                    };
                }
            }
            ArtworkViewEdit::Rename { name, new_name } => {
                let view = self
                    .artwork_views
                    .iter_mut()
                    .find(|view| view.name == name)
                    .ok_or_else(|| format!("Unknown artwork view {name:?}"))?;
                view.name = new_name;
            }
            ArtworkViewEdit::Remove { name } => {
                self.artwork_view(&name)?;
                self.artwork_views.retain(|view| view.name != name);
            }
        }
        if self.artwork_views == previous {
            return Err("The saved artwork view is unchanged".into());
        }
        self.validate_artwork_views()
    }

    /// Renders a saved document-space crop as a bounded transparent PNG.
    pub fn render_artwork_view(&self, name: &str) -> Result<Vec<u8>, String> {
        let view = self.artwork_view(name)?;
        if self.managed_publication_board(&view.board) {
            return Err("Artwork view proof is unavailable for managed publication pages".into());
        }
        let ViewBounds {
            x,
            y,
            width,
            height,
        } = view.bounds;
        let mut cropped = self.clone();
        let mut boards = self.artboards().into_owned();
        let board = boards
            .iter_mut()
            .find(|board| board.id == view.board)
            .ok_or_else(|| format!("Unknown artwork view artboard {:?}", view.board))?;
        (board.x, board.y, board.width, board.height) = (x, y, width, height);
        cropped.artboards = Some(boards);
        cropped.render_artwork_view_png(&view.board, view.proof_scale())
    }
}
