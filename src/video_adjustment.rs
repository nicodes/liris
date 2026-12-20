use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{Document, Layer, Shape, groups::Hierarchy};

pub const MAX_VIDEO_ADJUSTMENTS: usize = 8;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Adjustment {
    Tint {
        black: [u8; 3],
        white: [u8; 3],
        amount: f64,
    },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AdjustmentPatch {
    #[serde(default, deserialize_with = "crate::present")]
    black: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "crate::present")]
    white: Option<[u8; 3]>,
    #[serde(default, deserialize_with = "crate::present")]
    amount: Option<f64>,
}

#[derive(Clone, Copy)]
pub(super) struct ActiveTint {
    black: [u8; 3],
    white: [u8; 3],
    amount: f64,
}

impl Adjustment {
    fn validate(self) -> Result<(), String> {
        match self {
            Self::Tint { amount, .. } if !(0.0..=1.0).contains(&amount) => {
                Err("Video tint amount must be between 0 and 1".into())
            }
            _ => Ok(()),
        }
    }
}

impl ActiveTint {
    pub(super) fn apply(self, pixels: &mut [u8]) {
        for pixel in pixels.chunks_exact_mut(4) {
            let [red, green, blue, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
            if alpha == 0 {
                continue;
            }
            let light =
                (299.0 * f64::from(red) + 587.0 * f64::from(green) + 114.0 * f64::from(blue))
                    / 1000.0;
            let alpha = f64::from(alpha);
            for ((channel, black), white) in pixel[..3].iter_mut().zip(self.black).zip(self.white) {
                let shadow = f64::from(black);
                let tinted = (shadow * alpha + (f64::from(white) - shadow) * light) / 255.0;
                let original = f64::from(*channel);
                *channel = (original + self.amount * (tinted - original))
                    .round()
                    .clamp(0.0, alpha) as u8;
            }
        }
    }
}

impl Layer {
    pub(super) fn active_video_tint(&self, frame: u32) -> Option<ActiveTint> {
        let Adjustment::Tint {
            black,
            white,
            amount,
        } = self.adjustment?;
        let amount = amount * self.opacity;
        (self.visible && amount > 0.0 && self.span.is_some_and(|span| span.contains(frame)))
            .then_some(ActiveTint {
                black,
                white,
                amount,
            })
    }
}

impl Document {
    pub(super) fn active_video_tints(&self) -> HashMap<&str, ActiveTint> {
        let frame = self.symbol_frame.unwrap_or(0);
        self.layers
            .iter()
            .filter_map(|layer| {
                layer
                    .active_video_tint(frame)
                    .map(|tint| (layer.id.as_str(), tint))
            })
            .collect()
    }

    pub(super) fn set_video_adjustment(
        &mut self,
        id: &str,
        patch: AdjustmentPatch,
    ) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        let layer = &mut self.layers[index];
        let Some(Adjustment::Tint {
            black,
            white,
            amount,
        }) = layer.adjustment
        else {
            return Err(format!("Layer {id:?} is not a Video adjustment"));
        };
        let adjustment = Adjustment::Tint {
            black: patch.black.unwrap_or(black),
            white: patch.white.unwrap_or(white),
            amount: patch.amount.unwrap_or(amount),
        };
        adjustment.validate()?;
        layer.adjustment = Some(adjustment);
        Ok(())
    }

    pub(super) fn validate_video_adjustments(&self) -> Result<(), String> {
        let count = self
            .layers
            .iter()
            .filter(|layer| layer.adjustment.is_some())
            .count();
        if count == 0 {
            return Ok(());
        }
        if count > MAX_VIDEO_ADJUSTMENTS {
            return Err(format!(
                "Video supports at most {MAX_VIDEO_ADJUSTMENTS} adjustment layers"
            ));
        }
        let timeline = self.require_timeline()?;
        let hierarchy = Hierarchy::new(self)?;
        for layer in &self.layers {
            let Some(adjustment) = layer.adjustment else {
                continue;
            };
            adjustment.validate()?;
            if hierarchy.parents.contains_key(layer.id.as_str()) {
                return Err(
                    "Video adjustments must remain at the top level, outside groups and masks"
                        .into(),
                );
            }
            layer
                .span
                .ok_or("Video adjustment requires a timed span")?
                .validate(timeline)?;
            if !matches!(layer.kind, Shape::Rectangle)
                || layer.fill != "none"
                || layer.stroke != "none"
                || layer.fill_token.is_some()
                || layer.stroke_token.is_some()
                || layer.gradient.is_some()
                || layer.pattern.is_some()
                || !layer.effects.is_empty()
                || layer.transform.is_some()
                || !layer.keyframes.is_empty()
                || !layer.blend.is_normal()
                || layer.guide
                || layer.envelope.is_some()
                || layer.instance.is_some()
                || self.expressions.contains_key(&layer.id)
                || [layer.x, layer.y, layer.width, layer.height] != [0.0, 0.0, 1.0, 1.0]
            {
                return Err(format!(
                    "Video adjustment {:?} must remain a full-artboard effect without its own painted geometry, transforms or keys",
                    layer.id
                ));
            }
        }
        Ok(())
    }

    pub(super) fn require_no_adjustment_exchange(&self, format: &str) -> Result<(), String> {
        if self.layers.iter().any(|layer| layer.adjustment.is_some()) {
            return Err(format!(
                "{format} cannot preserve timed Video adjustment layers. Render the timeline to retain the evaluated result."
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::png_render::PngPlan;

    fn scene() -> Document {
        let mut doc = Document::new(40, 24).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":6}),
            json!({"op":"create","id":"lower","kind":"rectangle","x":0,"y":0,"width":34,"height":24,"fill":"#e13732"}),
            json!({"op":"create","id":"grade","kind":"rectangle","x":0,"y":0,"width":1,"height":1,"fill":"none",
                "adjustment":{"kind":"tint","black":[0,0,0],"white":[255,255,255],"amount":1}}),
            json!({"op":"set_span","id":"grade","start":1,"end":4}),
            json!({"op":"create","id":"upper","kind":"rectangle","x":13,"y":6,"width":14,"height":12,"fill":"#31cb43"}),
            json!({"op":"transform","id":"upper","matrix":[1,0,0,1,1,1]}),
        ]).unwrap();
        doc
    }

    fn at(
        doc: &Document,
        frame: u32,
        board: Option<&str>,
        background: Option<&str>,
        x: usize,
        y: usize,
    ) -> [u8; 4] {
        let frame = doc.at_frame(frame).unwrap();
        let plan = PngPlan::new(&frame, board, 1, background).unwrap();
        let pixels = plan.render_pixels(&frame, None).unwrap();
        let byte = (y * plan.width as usize + x) * 4;
        pixels[byte..byte + 4].try_into().unwrap()
    }

    #[test]
    fn tint_is_timed_and_leaves_upper_layers_background_and_alpha_intact() {
        let mut doc = scene();
        for frame in [0, 4, 5] {
            assert_eq!(at(&doc, frame, None, None, 0, 0), [225, 55, 50, 255]);
        }
        for frame in [1, 2, 3] {
            assert_eq!(at(&doc, frame, None, None, 0, 0), [105, 105, 105, 255]);
            assert_eq!(at(&doc, frame, None, None, 20, 12), [49, 203, 67, 255]);
            assert_eq!(at(&doc, frame, None, None, 38, 3), [0, 0, 0, 0]);
            assert_eq!(
                at(&doc, frame, None, Some("#202c41"), 38, 3),
                [32, 44, 65, 255]
            );
        }
        doc.edit(&[json!({"op":"set","id":"lower","opacity":0.5})])
            .unwrap();
        let rgba = at(&doc, 2, None, None, 0, 0);
        assert_eq!(rgba[3], 128);
        assert!(rgba[..3].iter().all(|&channel| channel.abs_diff(105) <= 1));
        assert!(
            doc.bounds("grade")
                .unwrap_err()
                .contains("without its own geometry")
        );
        assert!(doc.svg().unwrap_err().contains("timed Video adjustment"));
        assert!(
            doc.export_otio()
                .unwrap_err()
                .contains("timed Video adjustment")
        );
        assert!(
            doc.export_fcpxml()
                .unwrap_err()
                .contains("timed Video adjustment")
        );
    }

    #[test]
    fn tint_uses_viewport_paint_order_and_patches_preserve_unmentioned_colors() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"add_board","id":"crop","name":"Offset view","x":12,"y":3,"width":22,"height":19}),
            json!({"op":"set_adjustment","id":"grade","patch":{"black":[0,80,0],"white":[0,80,0]}}),
            json!({"op":"set_adjustment","id":"grade","patch":{"amount":0.75}}),
        ]).unwrap();
        let output = at(&doc, 2, Some("crop"), None, 1, 1);
        assert_eq!(output, [56, 74, 13, 255]);
        assert_eq!(at(&doc, 2, Some("crop"), None, 8, 9), [49, 203, 67, 255]);
        let adjustment = doc.inspect()["layers"][1]["adjustment"].clone();
        assert_eq!(adjustment["white"], json!([0, 80, 0]));
        let before = serde_json::to_vec(&doc).unwrap();
        let error = doc
            .edit(&[json!({"op":"group","id":"nested","members":["lower","grade"]})])
            .unwrap_err();
        assert!(error.contains("outside groups"));
        assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
    }
}
