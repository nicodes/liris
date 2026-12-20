//! Held source text for timed editable point type.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Document, FontPool, Layer, Layout, LayoutValidation, Typography};
use crate::timeline::Timeline;

const MAX_TITLE_KEYS: usize = 64;
pub(super) const MAX_TITLE_OUTLINE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TitleKey {
    pub(super) frame: u32,
    text: String,
}

#[derive(Clone, Debug)]
pub(super) struct ShapedTitle {
    layout: Arc<Layout>,
    work: usize,
}

impl Typography {
    fn key_index(&self, frame: u32) -> Option<usize> {
        self.title_keys
            .partition_point(|key| key.frame <= frame)
            .checked_sub(1)
    }

    fn shape_with_text(
        &self,
        text: &str,
        fonts: &FontPool,
        work: &mut usize,
    ) -> Result<ShapedTitle, String> {
        let mut sample = self.clone();
        sample.title_keys.clear();
        sample.title_layouts.clear();
        text.clone_into(&mut sample.text);
        let before = *work;
        let layout = Arc::new(Layout::held_value(&sample, fonts, work)?);
        Ok(ShapedTitle {
            layout,
            work: *work - before,
        })
    }

    pub(super) fn refresh_titles(
        &mut self,
        fonts: &FontPool,
        work: &mut usize,
    ) -> Result<(), String> {
        self.title_layouts = self
            .title_keys
            .iter()
            .map(|key| self.shape_with_text(&key.text, fonts, work))
            .collect::<Result<_, _>>()?;
        Ok(())
    }

    pub(super) fn title_layout_work(&self) -> usize {
        self.title_layouts.iter().map(|title| title.work).sum()
    }

    pub(super) fn title_outline_bytes(&self) -> usize {
        self.title_layouts
            .iter()
            .map(|title| title.layout.path.as_str().len())
            .sum()
    }

    pub(super) fn without_title_keys(&self) -> Option<Self> {
        if self.title_keys.is_empty() {
            return None;
        }
        let mut style = self.clone();
        style.title_keys.clear();
        style.title_layouts.clear();
        Some(style)
    }
}

impl LayoutValidation {
    pub(super) fn read_title_layouts(
        &mut self,
        text: &mut Typography,
        fonts: &FontPool,
    ) -> Result<(), String> {
        if text.title_keys.is_empty() {
            return Ok(());
        }
        if text.title_keys.len() > MAX_TITLE_KEYS || text.baseline.is_some() {
            return Err("held titles require point text and support up to 64 keys".into());
        }
        let mut style = text.without_title_keys().expect("held title");
        text.title_layouts.clear();
        for key in &text.title_keys {
            style.text.clone_from(&key.text);
            let hash =
                Sha256::digest(serde_json::to_vec(&style).map_err(|error| error.to_string())?)
                    .into();
            let shaped = if let Some(shaped) = self.title_layouts.get(&hash) {
                shaped.clone()
            } else {
                let before = self.work;
                let layout = Arc::new(Layout::held_value(&style, fonts, &mut self.work)?);
                let shaped = ShapedTitle {
                    layout,
                    work: self.work - before,
                };
                self.title_layouts.insert(hash, shaped.clone());
                shaped
            };
            text.title_layouts.push(shaped);
        }
        Ok(())
    }
}

impl Layer {
    pub(crate) fn has_title_keys(&self) -> bool {
        self.typography
            .as_ref()
            .is_some_and(|text| !text.title_keys.is_empty())
    }

    pub(crate) fn title_key_extent(&self) -> Option<(u32, u32)> {
        let keys = &self.typography.as_ref()?.title_keys;
        Some((keys.first()?.frame, keys.last()?.frame))
    }

    pub(crate) fn shift_title_keys(&mut self, delta: i64) {
        if let Some(text) = &mut self.typography {
            for key in &mut text.title_keys {
                key.frame = (i64::from(key.frame) + delta) as u32;
            }
        }
    }

    pub(crate) fn validate_title_keys(&self, timeline: Timeline) -> Result<(), String> {
        let Some(text) = self
            .typography
            .as_ref()
            .filter(|text| !text.title_keys.is_empty())
        else {
            return Ok(());
        };
        if self.span.is_none() || text.baseline.is_some() {
            return Err(format!(
                "held title {:?} requires timed editable point text",
                self.id
            ));
        }
        if text.title_keys.len() > MAX_TITLE_KEYS
            || text.title_layouts.len() != text.title_keys.len()
        {
            return Err(format!(
                "invalid held title layout state on layer {:?}",
                self.id
            ));
        }
        if text
            .title_keys
            .windows(2)
            .any(|pair| pair[0].frame >= pair[1].frame)
        {
            return Err(format!(
                "title keys on layer {:?} must have strictly increasing frames",
                self.id
            ));
        }
        for (key, shaped) in text.title_keys.iter().zip(&text.title_layouts) {
            timeline.require_frame(key.frame)?;
            let (width, height) = self.title_dimensions(&shaped.layout)?;
            if !width.is_finite()
                || !height.is_finite()
                || width <= 0.0
                || height <= 0.0
                || !(self.x + width).is_finite()
                || !(self.y + height).is_finite()
            {
                return Err(format!(
                    "title key {} exceeds layer dimensions on {:?}",
                    key.frame, self.id
                ));
            }
        }
        Ok(())
    }

    fn title_dimensions(&self, layout: &Layout) -> Result<(f64, f64), String> {
        let base_width = self.view_width.ok_or("title has no view width")?;
        let base_height = self.view_height.ok_or("title has no view height")?;
        Ok((
            layout.width * (self.width / base_width),
            layout.height * (self.height / base_height),
        ))
    }

    pub(crate) fn apply_title_hold(&mut self, frame: u32) -> Result<(), String> {
        let Some(text) = &self.typography else {
            return Ok(());
        };
        if let Some(index) = text.key_index(frame) {
            let key = &text.title_keys[index];
            let shaped = &text.title_layouts[index];
            let layout = &shaped.layout;
            let (width, height) = self.title_dimensions(layout)?;
            let mut text = text.clone();
            text.text.clone_from(&key.text);
            self.width = width;
            self.height = height;
            self.view_width = Some(layout.width);
            self.view_height = Some(layout.height);
            self.d = Some(layout.path.clone());
            self.typography = Some(text);
        }
        Ok(())
    }

    pub(crate) fn title_key_geometry(&self) -> Option<Value> {
        let text = self
            .typography
            .as_ref()
            .filter(|text| !text.title_keys.is_empty())?;
        Some(json!(text.title_layouts.iter().map(|sample| {
            let layout = &sample.layout;
            json!({"d":layout.path.as_str(),"view_width":layout.width,"view_height":layout.height,
                "empty":layout.path.as_str() == super::EMPTY_TEXT_PATH})
        }).collect::<Vec<_>>()))
    }
}

impl Document {
    pub fn read_title_keys(&self, id: &str, frame: Option<u32>) -> Result<Value, String> {
        let timeline = self.require_timeline()?;
        let layer = &self.layers[self.layer_index(self.resolve_selection(id)?)?];
        let (span, text) = title(layer)?;
        let keys: Vec<_> = text.title_keys.iter().map(|key| {
            json!({"frame":key.frame,"text":key.text,"within_span":span.contains(key.frame)})
        }).collect();
        let mut report = json!({"id":layer.id,"span":span,"base_text":text.text,"keys":keys,"limit":MAX_TITLE_KEYS});
        if let Some(frame) = frame {
            timeline.require_frame(frame)?;
            let key = text.key_index(frame).map(|index| &text.title_keys[index]);
            report["sample"] = json!({"frame":frame,"within_span":span.contains(frame),
                "text":key.map_or(&text.text, |key| &key.text),"key_frame":key.map(|key| key.frame)});
        }
        Ok(report)
    }

    pub(crate) fn set_title_key(
        &mut self,
        id: &str,
        frame: u32,
        content: String,
        work: &mut usize,
    ) -> Result<(), String> {
        self.require_timeline()?.require_frame(frame)?;
        let index = self.unlocked_index(id)?;
        let (span, text) = title(&self.layers[index])?;
        if !span.contains(frame) {
            return Err("new or replaced title keys must be inside the visible title span".into());
        }
        let at = text
            .title_keys
            .binary_search_by_key(&frame, |key| key.frame);
        if at.is_err() && text.title_keys.len() == MAX_TITLE_KEYS {
            return Err(format!(
                "title supports up to {MAX_TITLE_KEYS} held text keys"
            ));
        }
        let layout = text.shape_with_text(&content, &self.font_assets, work)?;
        let text = self.layers[index]
            .typography
            .as_mut()
            .expect("checked editable title");
        let key = TitleKey {
            frame,
            text: content,
        };
        match at {
            Ok(at) => {
                text.title_keys[at] = key;
                text.title_layouts[at] = layout;
            }
            Err(at) => {
                text.title_keys.insert(at, key);
                text.title_layouts.insert(at, layout);
            }
        }
        Ok(())
    }

    pub(crate) fn remove_title_key(&mut self, id: &str, frame: u32) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let (_, text) = title(&self.layers[index])?;
        let at = text
            .title_keys
            .binary_search_by_key(&frame, |key| key.frame)
            .map_err(|_| format!("title has no key at frame {frame}"))?;
        let text = self.layers[index]
            .typography
            .as_mut()
            .expect("checked editable title");
        text.title_keys.remove(at);
        text.title_layouts.remove(at);
        Ok(())
    }
}

fn title(layer: &Layer) -> Result<(crate::timeline::LayerSpan, &Typography), String> {
    layer
        .span
        .zip(
            layer
                .typography
                .as_ref()
                .filter(|text| text.baseline.is_none()),
        )
        .ok_or_else(|| format!("layer {:?} must be timed editable point text", layer.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnimationOptions, LottieMode};

    fn titled(history: &[Value]) -> Document {
        let mut doc = Document::new(112, 64).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":20}),
            json!({"op":"add_title","id":"title","text":"EAST","start":2,"end":14,
                "x":12,"y":12,"size":18,"fill":"#97dbf0"}),
        ])
        .unwrap();
        if !history.is_empty() {
            doc.edit(history).unwrap();
        }
        doc
    }

    fn two_keys() -> [Value; 2] {
        [
            json!({"op":"set_title_key","id":"title","frame":6,"text":"WEST"}),
            json!({"op":"set_title_key","id":"title","frame":10,"text":"NORTH"}),
        ]
    }

    fn pixels(document: &Document, frame: u32) -> Vec<u8> {
        document
            .at_frame(frame)
            .unwrap()
            .render_png(None, 1, None)
            .unwrap()
    }

    #[test]
    fn text_changes_at_each_key_and_renders_like_standalone_titles() {
        let authored = titled(&two_keys());
        let reopened: Document =
            serde_json::from_slice(&serde_json::to_vec(&authored).unwrap()).unwrap();
        let original = titled(&[]);
        let west = titled(&[json!({"op":"set_text","id":"title","text":"WEST"})]);
        let north = titled(&[json!({"op":"set_text","id":"title","text":"NORTH"})]);
        for (frame, label, standalone) in [
            (2, "EAST", &original),
            (5, "EAST", &original),
            (6, "WEST", &west),
            (9, "WEST", &west),
            (10, "NORTH", &north),
            (13, "NORTH", &north),
        ] {
            assert_eq!(
                reopened.sample_frame(frame).unwrap()["layers"][0]["typography"]["text"],
                label
            );
            assert_eq!(pixels(&reopened, frame), pixels(standalone, frame));
        }
        assert_eq!(pixels(&reopened, 1), pixels(&reopened, 14));
        assert_ne!(pixels(&reopened, 5), pixels(&reopened, 6));
        assert_ne!(pixels(&reopened, 9), pixels(&reopened, 10));
        assert!(
            reopened
                .render_lottie(AnimationOptions::default(), LottieMode::Vector)
                .is_err()
        );
        assert!(
            reopened
                .render_lottie(AnimationOptions::default(), LottieMode::Frames)
                .is_ok()
        );
        assert!(reopened.export_otio().is_err());
        assert!(reopened.export_fcpxml().is_err());
    }

    #[test]
    fn trimmed_keys_hold_through_left_edge_and_move_without_changing_cue_spacing() {
        let mut authored = titled(&two_keys());
        authored
            .edit(&[json!({"op":"set_span","id":"title","start":7,"end":10})])
            .unwrap();
        let trimmed = authored.read_title_keys("title", Some(7)).unwrap();
        assert_eq!(trimmed["sample"]["text"], "WEST");
        assert_eq!(trimmed["sample"]["key_frame"], 6);
        assert_eq!(trimmed["keys"][0]["within_span"], false);
        assert_eq!(trimmed["keys"][1]["within_span"], false);
        authored
            .edit(&[json!({"op":"move_span","id":"title","start":9})])
            .unwrap();
        assert_eq!(
            authored.read_title_keys("title", Some(9)).unwrap()["sample"]["key_frame"],
            8
        );
        authored
            .edit(&[json!({"op":"set_span","id":"title","start":9,"end":15})])
            .unwrap();
        assert_eq!(
            authored.read_title_keys("title", Some(12)).unwrap()["sample"]["text"],
            "NORTH"
        );
        authored
            .edit(&[json!({"op":"remove_title_key","id":"title","frame":8})])
            .unwrap();
        assert_eq!(
            authored.read_title_keys("title", Some(9)).unwrap()["sample"]["text"],
            "EAST"
        );
        assert_eq!(
            authored.read_title_keys("title", Some(12)).unwrap()["sample"]["text"],
            "NORTH"
        );
    }

    #[test]
    fn rejects_unsafe_edits_and_reflows_keys_when_the_title_style_changes() {
        let mut authored = titled(&two_keys());
        let bytes = serde_json::to_vec(&authored).unwrap();
        for change in [
            json!({"op":"set_title_key","id":"title","frame":14,"text":"Outside"}),
            json!({"op":"set_title_key","id":"title","frame":2,"text":"bad\ttext"}),
            json!({"op":"set_title_key","id":"title","frame":4,"text":"a".repeat(1025)}),
            json!({"op":"remove_title_key","id":"title","frame":4}),
            json!({"op":"clear_span","id":"title"}),
            json!({"op":"outline_text","id":"title"}),
        ] {
            assert!(authored.edit(&[change]).is_err());
            assert_eq!(serde_json::to_vec(&authored).unwrap(), bytes);
        }
        authored
            .edit(&[json!({"op":"set_text","id":"title","size":24})])
            .unwrap();
        let comparison = titled(&[json!({"op":"set_text","id":"title","size":24,"text":"NORTH"})]);
        assert_eq!(pixels(&authored, 10), pixels(&comparison, 10));
        authored
            .edit(&[json!({"op":"set_title_key","id":"title","frame":10,"text":""})])
            .unwrap();
        assert_eq!(pixels(&authored, 10), pixels(&authored, 1));
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&authored).unwrap()).unwrap();
        assert_eq!(pixels(&reopened, 10), pixels(&authored, 1));
        assert!(
            authored
                .edit(&[json!({"op":"set_text","id":"title","text":""})])
                .is_err()
        );
        authored
            .edit(&[json!({"op":"set","id":"title","locked":true})])
            .unwrap();
        assert!(
            authored
                .edit(&[json!({"op":"remove_title_key","id":"title","frame":10})])
                .is_err()
        );
    }
}
