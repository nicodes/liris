//! Text that takes the largest size that fits a box, also after its words change.

use serde::{Deserialize, Serialize};

use super::{Align, Layout, Typography};
use crate::{Change, Document, typography::pool::FontPool};

const MAX_SIZE: f64 = 1296.0;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Vertical {
    Top,
    #[default]
    Middle,
    Bottom,
}

/// The box of a text and the last place that it gave to the layer.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TextFit {
    x: f64,
    y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_size: Option<f64>,
    vertical: Vertical,
    placed: [f64; 2],
}

/// The fields of an edit that describe a box.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FitEdit {
    pub(super) width: Option<f64>,
    pub(super) height: Option<f64>,
    pub(super) max_size: Option<f64>,
    pub(super) vertical: Option<Vertical>,
}

impl FitEdit {
    pub(super) fn is_empty(&self) -> bool {
        self.width.is_none()
            && self.height.is_none()
            && self.max_size.is_none()
            && self.vertical.is_none()
    }

    /// Changes the saved box, or makes the first one at the position of the layer.
    pub(super) fn apply(
        self,
        saved: Option<TextFit>,
        position: [f64; 2],
    ) -> Result<TextFit, String> {
        let mut fit = saved.unwrap_or(TextFit {
            x: position[0],
            y: position[1],
            width: None,
            height: None,
            max_size: None,
            vertical: Vertical::default(),
            placed: position,
        });
        fit.width = self.width.or(fit.width);
        fit.height = self.height.or(fit.height);
        fit.max_size = self.max_size.or(fit.max_size);
        fit.vertical = self.vertical.unwrap_or(fit.vertical);
        fit.validate()?;
        Ok(fit)
    }
}

impl TextFit {
    pub(super) fn validate(&self) -> Result<(), String> {
        let sizes = [self.width, self.height, self.max_size];
        if self.width.is_none() && self.height.is_none() {
            return Err("text that fits a box needs fit_width, fit_height or both".into());
        }
        if ![self.x, self.y, self.placed[0], self.placed[1]]
            .iter()
            .all(|value| value.is_finite())
            || sizes
                .iter()
                .flatten()
                .any(|size| !size.is_finite() || *size <= 0.0)
        {
            return Err("fit_width, fit_height and max_size must be positive numbers".into());
        }
        Ok(())
    }

    /// Follows a layer that somebody moved after the last fit.
    pub(super) fn follow(&mut self, position: [f64; 2]) {
        self.x += position[0] - self.placed[0];
        self.y += position[1] - self.placed[1];
        self.placed = position;
    }

    /// Sets the size of the text and returns its layout and the position of the layer. The drawn
    /// letters fill the box, not the invisible space above and below a line.
    pub(super) fn solve(
        &mut self,
        text: &mut Typography,
        fonts: &FontPool,
        work: &mut usize,
    ) -> Result<(Layout, [f64; 2]), String> {
        if text.baseline.is_some() || !text.title_keys.is_empty() {
            return Err("text on a path and timed titles do not fit a box".into());
        }
        // Every length of a layout is a multiple of the size.
        text.size = 100.0;
        let sample = Layout::new(text, fonts, work)?.ink();
        let limit = |space: Option<f64>, ink: f64| match space {
            Some(space) if ink > 0.0 => 100.0 * space / ink,
            _ => MAX_SIZE,
        };
        let size = limit(self.width, sample.width())
            .min(limit(self.height, sample.height()))
            .min(self.max_size.unwrap_or(MAX_SIZE))
            .min(MAX_SIZE);
        text.size = (size * 100.0).floor() / 100.0;
        if text.size < 0.1 {
            return Err(
                "the text is too long for its box at the smallest size of 0.1 pixels".into(),
            );
        }
        let layout = Layout::new(text, fonts, work)?;
        let ink = layout.ink();
        let across = match text.align {
            Align::Left => 0.0,
            Align::Center => 0.5,
            Align::Right => 1.0,
        };
        let down = match self.vertical {
            Vertical::Top => 0.0,
            Vertical::Middle => 0.5,
            Vertical::Bottom => 1.0,
        };
        let height = self.height.unwrap_or_else(|| ink.height());
        self.placed = [
            self.x + (self.width.unwrap_or(0.0) - ink.width()) * across - ink.x0,
            self.y + (height - ink.height()) * down - ink.y0,
        ];
        Ok((layout, self.placed))
    }
}

impl Change {
    pub(crate) fn written_text(&self) -> Option<String> {
        match self {
            Self::AddText(edit) => Some(edit.id.clone()),
            Self::SetText(edit) => Some(edit.id.clone()),
            Self::TextOnPath(edit) => Some(edit.id.clone()),
            _ => None,
        }
    }
}

/// What an author must know about a written text without a render.
#[derive(Debug, Serialize)]
pub struct TextReport {
    pub id: String,
    pub size: f64,
    /// Left, top, width and height of the drawn letters.
    pub bounds: [f64; 4],
    /// The artboard that contains all letters.
    pub inside: Option<String>,
    /// Letters that do not fit on their path are not drawn.
    pub cut: bool,
}

impl Document {
    /// Describes written text layers. Unknown IDs have no report.
    pub fn text_reports(&self, ids: &[String]) -> Vec<TextReport> {
        let boards = self.artboards();
        ids.iter()
            .filter_map(|id| {
                let id = self.resolve_selection(id).ok()?;
                let layer = &self.layers[self.layer_index(id).ok()?];
                let text = layer.typography.as_ref()?;
                let ink = self.bounds(id).ok()?;
                let inside = boards.iter().find(|board| {
                    ink.x >= board.x
                        && ink.y >= board.y
                        && ink.x + ink.width <= board.x + board.width
                        && ink.y + ink.height <= board.y + board.height
                });
                Some(TextReport {
                    id: id.to_owned(),
                    size: text.size,
                    bounds: [ink.x, ink.y, ink.width, ink.height],
                    inside: inside.map(|board| board.id.clone()),
                    cut: text.overflow.unwrap_or(false),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;

    use crate::{Document, typography::font_fixture::synthetic_ttf};

    fn near(left: f64, right: f64) {
        assert!((left - right).abs() < 0.1, "{left} is not {right}");
    }

    #[test]
    fn new_words_keep_the_box_and_a_moved_text_takes_its_box_along() {
        let mut document = Document::new(400, 200).unwrap();
        document
            .edit(&[
                json!({"op":"add_text","id":"head","text":"AB","x":20,"y":30,"fit_width":200,
                "fit_height":60,"align":"center","font_data":STANDARD.encode(synthetic_ttf())}),
            ])
            .unwrap();
        let check = |document: &Document, x: f64, y: f64| {
            let ink = document.bounds("head").unwrap();
            near(ink.x + ink.width / 2.0, x);
            near(ink.y + ink.height / 2.0, y);
            assert!(ink.width < 200.1 && ink.height < 60.1);
            assert!(
                ink.width > 199.0 || ink.height > 59.5,
                "the text fills its box"
            );
        };
        check(&document, 120.0, 60.0);
        document
            .edit(&[json!({"op":"set_text","id":"head","text":"ABABABABABAB"})])
            .unwrap();
        check(&document, 120.0, 60.0);
        near(document.bounds("head").unwrap().width, 200.0);
        let layer = document.inspect()["layers"][0].clone();
        let (x, y) = (layer["x"].as_f64().unwrap(), layer["y"].as_f64().unwrap());
        document
            .edit(&[
                json!({"op":"move","id":"head","x":x+50.0,"y":y+10.0}),
                json!({"op":"set_text","id":"head","text":"BA"}),
            ])
            .unwrap();
        check(&document, 170.0, 70.0);
        document
            .edit(&[json!({"op":"set_text","id":"head","max_size":12})])
            .unwrap();
        assert_eq!(document.inspect()["layers"][0]["typography"]["size"], 12.0);
        // An exact size ends the rule.
        document
            .edit(&[json!({"op":"set_text","id":"head","size":90})])
            .unwrap();
        let text = &document.inspect()["layers"][0]["typography"];
        assert_eq!((&text["size"], text.get("fit")), (&json!(90.0), None));
        for bad in [
            json!({"op":"set_text","id":"head","max_size":12}),
            json!({"op":"set_text","id":"head","fit_width":-4}),
            json!({"op":"set_text","id":"head","fit_width":40,"size":10}),
        ] {
            assert!(document.edit(&[bad]).is_err());
        }
    }
}
