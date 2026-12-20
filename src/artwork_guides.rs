use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Artboard, Document, ProjectError, ProjectFile, Shape};

pub(crate) type ArtworkGuides = BTreeMap<String, Vec<ArtworkGuide>>;

const MAX_GUIDES: usize = 2048;
const MAX_BOARD_GUIDES: usize = 128;
const MAX_PIXEL_OFFSET: f64 = 1_000_000.0;
const MAX_SNAP_TOLERANCE: f64 = 256.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideOrientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    tag = "unit",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum GuidePosition {
    Px(f64),
    Percent(f64),
}

impl GuidePosition {
    fn offset(self, extent: f64) -> Result<f64, String> {
        match self {
            Self::Px(px) if (-MAX_PIXEL_OFFSET..=MAX_PIXEL_OFFSET).contains(&px) => Ok(px),
            Self::Percent(percent) if (0.0..=100.0).contains(&percent) => {
                Ok(extent * (percent / 100.0))
            }
            Self::Px(_) => Err("Guide pixels must be between -1000000 and 1000000".into()),
            Self::Percent(_) => Err("Guide percent must be between 0 and 100".into()),
        }
    }
}

fn visible() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArtworkGuide {
    pub id: String,
    pub orientation: GuideOrientation,
    pub position: GuidePosition,
    #[serde(default = "visible")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
}

impl ArtworkGuide {
    fn resolve(&self, board: &Artboard) -> Result<(f64, bool), String> {
        let (origin, extent) = match self.orientation {
            GuideOrientation::Horizontal => (board.y, board.height),
            GuideOrientation::Vertical => (board.x, board.width),
        };
        let offset = self.position.offset(extent)?;
        let position = origin + offset;
        if !position.is_finite() {
            return Err("Guide coordinate exceeds the artboard's numeric range".into());
        }
        Ok((position, (0.0..=extent).contains(&offset)))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ArtworkGuideEdit {
    Add {
        board: String,
        guide: ArtworkGuide,
    },
    Move {
        board: String,
        id: String,
        position: GuidePosition,
    },
    Set {
        board: String,
        id: String,
        visible: Option<bool>,
        locked: Option<bool>,
    },
    Remove {
        board: String,
        id: String,
    },
    Clear {
        board: String,
    },
    Snap {
        request: GuideSnapRequest,
    },
}

impl ArtworkGuideEdit {
    pub fn board(&self) -> &str {
        match self {
            Self::Add { board, .. }
            | Self::Move { board, .. }
            | Self::Set { board, .. }
            | Self::Remove { board, .. }
            | Self::Clear { board } => board,
            Self::Snap { request } => &request.board,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideAnchor {
    #[default]
    Start,
    Center,
    End,
}

impl GuideAnchor {
    fn gap(self, extent: f64) -> f64 {
        match self {
            Self::Start => 0.0,
            Self::Center => extent / 2.0,
            Self::End => extent,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GuideSnapRequest {
    pub board: String,
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub tolerance: f64,
    #[serde(default)]
    pub anchor_x: GuideAnchor,
    #[serde(default)]
    pub anchor_y: GuideAnchor,
}

#[derive(Clone, Debug, Serialize)]
pub struct GuideSnap {
    pub x: f64,
    pub y: f64,
    pub vertical: Option<String>,
    pub horizontal: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ResolvedArtworkGuide<'a> {
    #[serde(flatten)]
    guide: &'a ArtworkGuide,
    coordinate: f64,
    inside: bool,
}

impl ProjectFile {
    pub fn preview_artwork_guide_snap(
        &self,
        revision: u64,
        request: &GuideSnapRequest,
    ) -> Result<GuideSnap, ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .plan_artwork_guide_snap(request)
            .map(|(plan, _)| plan)
            .map_err(ProjectError::InvalidEdit)
    }
}

impl Document {
    fn guide_board(&self, id: &str) -> Result<Artboard, String> {
        if !Artboard::is_valid_id(id) {
            return Err("Expected a valid artboard ID".into());
        }
        self.artboards()
            .iter()
            .find(|board| board.id == id)
            .cloned()
            .ok_or_else(|| format!("Unknown artboard {id:?}"))
    }

    pub fn artwork_guides(&self, board: &str) -> Result<Vec<ResolvedArtworkGuide<'_>>, String> {
        let artboard = self.guide_board(board)?;
        self.artwork_guides
            .get(board)
            .into_iter()
            .flatten()
            .map(|guide| {
                let (coordinate, inside) = guide.resolve(&artboard)?;
                Ok(ResolvedArtworkGuide {
                    guide,
                    coordinate,
                    inside,
                })
            })
            .collect()
    }

    pub(crate) fn remove_artwork_guides(&mut self, board: &str) {
        if self.artwork_guides.contains_key(board) {
            Arc::make_mut(&mut self.artwork_guides).remove(board);
        }
    }

    pub(crate) fn validate_artwork_guides(&self) -> Result<(), String> {
        if self.artwork_guides.is_empty() {
            return Ok(());
        }
        if self.artwork_guides.values().map(Vec::len).sum::<usize>() > MAX_GUIDES {
            return Err(format!(
                "A project supports at most {MAX_GUIDES} layout guides"
            ));
        }
        for (board, guides) in self.artwork_guides.iter() {
            let artboard = self.guide_board(board)?;
            if guides.is_empty() || guides.len() > MAX_BOARD_GUIDES {
                return Err(format!(
                    "An artboard guide collection must contain 1 to {MAX_BOARD_GUIDES} guides"
                ));
            }
            let mut ids = std::collections::HashSet::with_capacity(guides.len());
            for guide in guides {
                if !Artboard::is_valid_id(&guide.id) || !ids.insert(&guide.id) {
                    return Err(format!("Invalid or duplicate guide ID {:?}", guide.id));
                }
                guide.resolve(&artboard)?;
            }
        }
        Ok(())
    }

    pub(crate) fn edit_artwork_guides(&mut self, edit: ArtworkGuideEdit) -> Result<(), String> {
        if let ArtworkGuideEdit::Snap { request } = &edit {
            *self = self.plan_artwork_guide_snap(request)?.1;
            return Ok(());
        }
        let board = edit.board().to_owned();
        let artboard = self.guide_board(&board)?;
        if artboard.locked {
            return Err(format!("Artboard {board:?} is locked"));
        }
        if let ArtworkGuideEdit::Add { guide, .. } = edit {
            if self.artwork_guides.values().map(Vec::len).sum::<usize>() >= MAX_GUIDES {
                return Err(format!(
                    "A project supports at most {MAX_GUIDES} layout guides"
                ));
            }
            if !Artboard::is_valid_id(&guide.id) {
                return Err("Expected a valid guide ID".into());
            }
            guide.resolve(&artboard)?;
            let guides = Arc::make_mut(&mut self.artwork_guides)
                .entry(board)
                .or_default();
            if guides.len() >= MAX_BOARD_GUIDES {
                return Err(format!(
                    "An artboard supports at most {MAX_BOARD_GUIDES} layout guides"
                ));
            }
            if guides.iter().any(|existing| existing.id == guide.id) {
                return Err(format!(
                    "Guide {:?} already exists on this artboard",
                    guide.id
                ));
            }
            guides.push(guide);
            return Ok(());
        }
        let guides = Arc::make_mut(&mut self.artwork_guides)
            .get_mut(&board)
            .ok_or("This artboard has no layout guides")?;
        match edit {
            ArtworkGuideEdit::Move { id, position, .. } => {
                let guide = find_guide(guides, &id)?;
                require_unlocked(guide)?;
                if guide.position == position {
                    return Err("The guide is already at that position".into());
                }
                let moved = ArtworkGuide {
                    position,
                    ..guide.clone()
                };
                moved.resolve(&artboard)?;
                *guide = moved;
            }
            ArtworkGuideEdit::Set {
                id,
                visible,
                locked,
                ..
            } => {
                let guide = find_guide(guides, &id)?;
                let shown = visible.unwrap_or(guide.visible);
                let lock = locked.unwrap_or(guide.locked);
                if shown == guide.visible && lock == guide.locked {
                    return Err("The guide already has those settings".into());
                }
                guide.visible = shown;
                guide.locked = lock;
            }
            ArtworkGuideEdit::Remove { id, .. } => {
                require_unlocked(find_guide(guides, &id)?)?;
                guides.retain(|guide| guide.id != id);
            }
            ArtworkGuideEdit::Clear { .. } => {
                let before = guides.len();
                guides.retain(|guide| guide.locked || !guide.visible);
                if guides.len() == before {
                    return Err("No visible unlocked guides to clear".into());
                }
            }
            ArtworkGuideEdit::Add { .. } | ArtworkGuideEdit::Snap { .. } => unreachable!(),
        }
        if guides.is_empty() {
            self.remove_artwork_guides(&board);
        }
        Ok(())
    }

    fn plan_artwork_guide_snap(
        &self,
        request: &GuideSnapRequest,
    ) -> Result<(GuideSnap, Self), String> {
        let board = self.guide_board(&request.board)?;
        if board.locked {
            return Err(format!("Artboard {:?} is locked", request.board));
        }
        if !request.x.is_finite()
            || !request.y.is_finite()
            || !(0.0..=MAX_SNAP_TOLERANCE).contains(&request.tolerance)
        {
            return Err(format!(
                "Provide finite proposed coordinates and a tolerance from 0 to {MAX_SNAP_TOLERANCE} pixels"
            ));
        }
        self.require_root_layer(&request.id, "snap")?;
        let layer = &self.layers[self.unlocked_index(&request.id)?];
        if !matches!(layer.kind, Shape::Rectangle | Shape::Ellipse | Shape::Path)
            || layer.transform.is_some()
            || layer.guide
            || !layer.visible
            || layer.span.is_some()
            || !layer.keyframes.is_empty()
        {
            return Err("Snapping supports visible untransformed root rectangles, ellipses and paths without animation".into());
        }
        let guides = self.artwork_guides(&request.board)?;
        let offset_x = request.anchor_x.gap(layer.width);
        let offset_y = request.anchor_y.gap(layer.height);
        let choose = |orientation, anchor: f64| {
            guides
                .iter()
                .filter(|entry| {
                    entry.inside && entry.guide.visible && entry.guide.orientation == orientation
                })
                .filter_map(|entry| {
                    let distance = (entry.coordinate - anchor).abs();
                    (distance <= request.tolerance).then_some((distance, entry))
                })
                .min_by(|(a, left), (b, right)| {
                    a.total_cmp(b)
                        .then_with(|| left.guide.id.cmp(&right.guide.id))
                })
                .map(|(_, entry)| entry)
        };
        let vertical = choose(GuideOrientation::Vertical, request.x + offset_x);
        let horizontal = choose(GuideOrientation::Horizontal, request.y + offset_y);
        if vertical.is_none() && horizontal.is_none() {
            return Err("No visible layout guide is within the requested tolerance".into());
        }
        let plan = GuideSnap {
            x: vertical.map_or(request.x, |entry| entry.coordinate - offset_x),
            y: horizontal.map_or(request.y, |entry| entry.coordinate - offset_y),
            vertical: vertical.map(|entry| entry.guide.id.clone()),
            horizontal: horizontal.map(|entry| entry.guide.id.clone()),
        };
        if plan.x == layer.x && plan.y == layer.y {
            return Err("The layer is already aligned to those guides".into());
        }
        let mut edited = self.clone();
        edited.edit(&[json!({"op":"move","id":request.id,"x":plan.x,"y":plan.y})])?;
        Ok((plan, edited))
    }
}

fn find_guide<'a>(
    guides: &'a mut [ArtworkGuide],
    id: &str,
) -> Result<&'a mut ArtworkGuide, String> {
    guides
        .iter_mut()
        .find(|guide| guide.id == id)
        .ok_or_else(|| format!("Unknown guide {id:?} on this artboard"))
}

fn require_unlocked(guide: &ArtworkGuide) -> Result<(), String> {
    if guide.locked {
        return Err(format!("Guide {:?} is locked", guide.id));
    }
    Ok(())
}
