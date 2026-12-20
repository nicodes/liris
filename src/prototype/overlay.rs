use serde::{Deserialize, Serialize};

use super::Hotspot;
use crate::Artboard;

pub const PROTOTYPE_MAX_OVERLAYS: usize = 8;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Anchor {
    #[default]
    Screen,
    TriggerInside,
    TriggerOutside,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Position {
    #[default]
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct OverlayOptions {
    anchor: Anchor,
    position: Position,
    dismiss_outside: bool,
}

impl Default for OverlayOptions {
    fn default() -> Self {
        Self {
            anchor: Anchor::Screen,
            position: Position::Center,
            dismiss_outside: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayDismiss {
    Outside,
    Escape,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Overlay<'a> {
    pub(super) board: &'a str,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) dismiss_outside: bool,
    scale: f64,
}

impl<'a> Overlay<'a> {
    pub(super) fn open(
        stage: &Artboard,
        board: &'a Artboard,
        options: OverlayOptions,
        trigger: &Hotspot<'_>,
        current: Option<&Self>,
    ) -> Self {
        let mut overlay = Self::sized(stage, board, options.dismiss_outside);
        let [x, y, w, h] = if matches!(options.anchor, Anchor::Screen) {
            [0.0, 0.0, stage.width, stage.height]
        } else {
            let (origin, scale) = current.map_or(([0.0, 0.0], 1.0), |current| {
                ([current.x, current.y], current.scale)
            });
            [
                origin[0] + trigger.x * scale,
                origin[1] + trigger.y * scale,
                trigger.width * scale,
                trigger.height * scale,
            ]
        };
        let outside = matches!(options.anchor, Anchor::TriggerOutside);
        let right = x + w - overlay.width;
        let top = if outside { y - overlay.height } else { y };
        let bottom = if outside {
            y + h
        } else {
            y + h - overlay.height
        };
        let (left, top) = match options.position {
            Position::Center => (
                x + (w - overlay.width) / 2.0,
                if outside {
                    y + h
                } else {
                    y + (h - overlay.height) / 2.0
                },
            ),
            Position::TopLeft => (x, top),
            Position::TopRight => (right, top),
            Position::BottomLeft => (x, bottom),
            Position::BottomRight => (right, bottom),
        };
        overlay.place(stage, left, top);
        overlay
    }

    pub(super) fn swap(self, stage: &Artboard, board: &'a Artboard) -> Self {
        let mut next = Self::sized(stage, board, self.dismiss_outside);
        next.place(stage, self.x, self.y);
        next
    }

    fn sized(stage: &Artboard, board: &'a Artboard, dismiss_outside: bool) -> Self {
        let scale = 1.0_f64
            .min(stage.width / board.width)
            .min(stage.height / board.height);
        Self {
            board: &board.id,
            x: 0.0,
            y: 0.0,
            width: board.width * scale,
            height: board.height * scale,
            dismiss_outside,
            scale,
        }
    }

    fn place(&mut self, stage: &Artboard, x: f64, y: f64) {
        self.x = x.clamp(0.0, (stage.width - self.width).max(0.0));
        self.y = y.clamp(0.0, (stage.height - self.height).max(0.0));
    }
}
