use serde::Deserialize;

use super::{Document, decode_rgba, digest, encode_image};

const MAX_ADJUSTMENT_PIXELS: u64 = 36_000_000;

#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Adjustment {
    Exposure { stops: f64 },
    Posterize { levels: u16 },
    Threshold { level: u8 },
    Desaturate {},
    Invert {},
    Reset {},
}

impl Adjustment {
    fn validate(self) -> Result<(), String> {
        match self {
            Self::Exposure { stops } if !(-20.0..=20.0).contains(&stops) => {
                Err("exposure stops must be finite and between -20 and 20".into())
            }
            Self::Posterize { levels } if !(2..=255).contains(&levels) => {
                Err("posterize levels must be between 2 and 255".into())
            }
            Self::Threshold { level: 0 } => Err("threshold level must be between 1 and 255".into()),
            _ => Ok(()),
        }
    }

    fn apply(self, rgba: &mut [u8]) {
        match self {
            Self::Exposure { stops } => {
                let factor = (stops / 2.2).exp2();
                map_channels(rgba, |channel| {
                    (f64::from(channel) * factor).round().min(255.0) as u8
                });
            }
            Self::Posterize { levels } => {
                map_channels(rgba, |channel| {
                    let bin = u16::from(channel) * levels / 256;
                    (bin * 255 / (levels - 1)) as u8
                });
            }
            Self::Threshold { level } => {
                for pixel in rgba.chunks_exact_mut(4) {
                    let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u16::from);
                    let value = (30 * r + 59 * g + 11 * b + 49) / 100;
                    pixel[..3].fill(if value >= u16::from(level) { 255 } else { 0 });
                }
            }
            Self::Desaturate {} => {
                for pixel in rgba.chunks_exact_mut(4) {
                    let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u16::from);
                    let gray = (r.min(g).min(b) + r.max(g).max(b)).div_ceil(2);
                    pixel[..3].fill(gray as u8);
                }
            }
            Self::Invert {} => map_channels(rgba, |channel| 255 - channel),
            Self::Reset {} => unreachable!("reset reuses the original bytes"),
        }
    }
}

fn map_channels(rgba: &mut [u8], convert: impl Fn(u8) -> u8) {
    let table: [u8; 256] = std::array::from_fn(|channel| convert(channel as u8));
    for pixel in rgba.chunks_exact_mut(4) {
        for channel in &mut pixel[..3] {
            *channel = table[usize::from(*channel)];
        }
    }
}

impl Document {
    pub(crate) fn adjust_raster(
        &mut self,
        id: &str,
        adjustment: Adjustment,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        let index = self.unlocked_index(id)?;
        adjustment.validate()?;
        let raster = self.layers[index]
            .raster
            .as_mut()
            .ok_or_else(|| format!("layer {id:?} is not a raster"))?;

        let previous = if matches!(adjustment, Adjustment::Reset {}) {
            let Some(original) = raster.original.take() else {
                return Ok(());
            };
            std::mem::replace(&mut raster.asset, original)
        } else {
            let next_pixels = *processed_pixels + raster.pixels();
            if next_pixels > MAX_ADJUSTMENT_PIXELS {
                return Err(format!(
                    "raster adjustments exceed the {MAX_ADJUSTMENT_PIXELS} pixel batch limit"
                ));
            }

            let source = self
                .assets
                .0
                .get(&raster.asset)
                .ok_or_else(|| format!("missing raster asset {:?}", raster.asset))?;
            let (width, height, mut rgba) = decode_rgba(&source.png, true)?;
            adjustment.apply(&mut rgba);
            let image = encode_image(width, height, rgba)?;
            let asset = digest(&image.png);
            self.assets.0.entry(asset.clone()).or_insert(image);
            let previous = std::mem::replace(&mut raster.asset, asset);
            raster.original.get_or_insert_with(|| previous.clone());
            *processed_pixels = next_pixels;
            previous
        };

        // A superseded adjustment may be neither a displayed raster nor a
        // retained original. Drop its compressed bytes before the next step.
        if !self
            .layers
            .iter()
            .filter_map(|layer| layer.raster.as_ref())
            .any(|raster| raster.references().any(|asset| asset == previous))
        {
            self.assets.0.remove(&previous);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::png_render::encode_png;

    const COLORS: [u8; 8] = [32, 92, 104, 137, 254, 130, 78, 0];

    fn swatch() -> Document {
        Document::from_png(&encode_png(2, 1, COLORS.to_vec()).unwrap(), "swatch").unwrap()
    }

    fn operation(id: &str, adjustment: Value) -> Value {
        json!({"op":"adjust","id":id,"adjustment":adjustment})
    }

    fn current_site(doc: &Document, index: usize) -> Value {
        doc.inspect()["layers"][index]["raster"].clone()
    }

    fn current_pixels(doc: &Document, index: usize) -> Vec<u8> {
        let raster = current_site(doc, index);
        let id = raster["asset"].as_str().unwrap();
        decode_rgba(doc.asset_png(id).unwrap(), true).unwrap().2
    }

    #[test]
    fn matches_the_observed_exposure_invert_and_desaturation_bytes() {
        for (adjustment, expected) in [
            (
                json!({"kind":"exposure","stops":-3}),
                [12, 36, 40, 137, 99, 51, 30, 0],
            ),
            (
                json!({"kind":"exposure","stops":-1}),
                [23, 67, 76, 137, 185, 95, 57, 0],
            ),
            (
                json!({"kind":"exposure","stops":0.5}),
                [37, 108, 122, 137, 255, 152, 91, 0],
            ),
            (
                json!({"kind":"exposure","stops":1}),
                [44, 126, 143, 137, 255, 178, 107, 0],
            ),
            (
                json!({"kind":"exposure","stops":2}),
                [60, 173, 195, 137, 255, 244, 146, 0],
            ),
            (
                json!({"kind":"exposure","stops":20}),
                [255, 255, 255, 137, 255, 255, 255, 0],
            ),
            (
                json!({"kind":"exposure","stops":-20}),
                [0, 0, 0, 137, 0, 0, 0, 0],
            ),
            (
                json!({"kind":"invert"}),
                [223, 163, 151, 137, 1, 125, 177, 0],
            ),
            (
                json!({"kind":"desaturate"}),
                [68, 68, 68, 137, 166, 166, 166, 0],
            ),
            (
                json!({"kind":"posterize","levels":3}),
                [0, 127, 127, 137, 255, 127, 0, 0],
            ),
        ] {
            let mut doc = swatch();
            doc.edit(&[operation("@selection", adjustment.clone())])
                .unwrap();
            assert_eq!(current_pixels(&doc, 0), expected, "{adjustment}");
            assert_eq!(doc.inspect()["selection"], "swatch");
        }
        let mut odd_midpoint = [5, 7, 14, 201];
        Adjustment::Desaturate {}.apply(&mut odd_midpoint);
        assert_eq!(odd_midpoint, [10, 10, 10, 201]);
    }

    #[test]
    fn threshold_rounds_half_down_then_compares_inclusively() {
        for (rgb, limit, alpha) in [
            ([255, 0, 0], 76, 10),
            ([0, 255, 0], 150, 20),
            ([0, 0, 255], 28, 30),
            ([5, 0, 0], 1, 40),
            ([15, 0, 0], 4, 46),
            ([255, 255, 255], 255, 50),
        ] {
            let [a, b, c] = rgb;
            let mut at_boundary = [a, b, c, alpha];
            Adjustment::Threshold { level: limit }.apply(&mut at_boundary);
            assert_eq!(at_boundary, [255, 255, 255, alpha]);
            if limit < 255 {
                let mut above_boundary = [a, b, c, alpha];
                Adjustment::Threshold { level: limit + 1 }.apply(&mut above_boundary);
                assert_eq!(above_boundary, [0, 0, 0, alpha]);
            }
        }
    }

    #[test]
    fn preserves_geometry_and_sibling_assets_while_pruning_intermediates() {
        let mut doc = swatch();
        let original = current_site(&doc, 0)["asset"].as_str().unwrap().to_owned();
        doc.edit(&[
            json!({"op":"move","id":"swatch","x":2.5,"y":3}),
            json!({"op":"transform","id":"swatch","matrix":[0,1,-1,0,10,0]}),
            json!({"op":"set","id":"swatch","opacity":0.25,"visible":false}),
            json!({"op":"duplicate","id":"swatch","new_id":"sibling"}),
        ])
        .unwrap();
        let before = doc.inspect();
        doc.edit(&[operation("swatch", json!({"kind":"invert"}))])
            .unwrap();
        let intermediate = current_site(&doc, 0)["asset"].as_str().unwrap().to_owned();
        doc.edit(&[
            operation("swatch", json!({"kind":"exposure","stops":0.5})),
            operation("swatch", json!({"kind":"posterize","levels":16})),
        ])
        .unwrap();
        let active = current_site(&doc, 0);
        let edited = active["asset"].as_str().unwrap();
        assert_eq!(active["original"], original);
        assert_eq!(doc.assets.0.len(), 2);
        assert!(doc.asset_png(&intermediate).is_none());
        assert_eq!(current_pixels(&doc, 1), COLORS);
        let mut current = doc.inspect();
        current["layers"][0]["raster"] = before["layers"][0]["raster"].clone();
        assert_eq!(current, before);
        let saved = serde_json::to_value(&doc).unwrap();
        let mut reopened: Document = serde_json::from_value(saved).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        reopened
            .edit(&[operation("swatch", json!({"kind":"reset"}))])
            .unwrap();
        assert!(current_site(&reopened, 0).get("original").is_none());
        assert!(reopened.asset_png(edited).is_none());
        assert_eq!(reopened.inspect(), before);
        assert_eq!(current_pixels(&reopened, 0), COLORS);
    }

    #[test]
    fn invalid_adjustments_and_locks_are_atomic() {
        let mut doc = swatch();
        let original = doc.inspect();
        for invalid in [
            json!({"kind":"exposure","stops":21}),
            json!({"kind":"exposure","stops":-21}),
            json!({"kind":"exposure"}),
            json!({"kind":"exposure","stops":1,"gain":2}),
            json!({"kind":"posterize","levels":1}),
            json!({"kind":"posterize","levels":256}),
            json!({"kind":"posterize","levels":3.5}),
            json!({"kind":"threshold","level":0}),
            json!({"kind":"threshold","level":256}),
            json!({"kind":"threshold","level":-1}),
            json!({"kind":"threshold","level":0.5}),
            json!({"kind":"invert","extra":1}),
            json!({"kind":"desaturate","extra":1}),
            json!({"kind":"reset","extra":1}),
        ] {
            assert!(
                doc.edit(&[
                    operation("swatch", json!({"kind":"invert"})),
                    operation("swatch", invalid.clone()),
                ])
                .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), original);
            assert_eq!(doc.assets.0.len(), 1);
        }
        doc.edit(&[
            json!({"op":"create","id":"vector","kind":"rectangle","x":0,"y":0,"width":1,"height":1}),
            json!({"op":"set","id":"swatch","locked":true}),
        ]).unwrap();
        let before = doc.inspect();
        for id in ["swatch", "vector"] {
            for kind in ["invert", "reset"] {
                assert!(doc.edit(&[operation(id, json!({"kind":kind}))]).is_err());
            }
        }
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn reloading_checks_retained_original_dimensions() {
        let mut doc = swatch();
        let other = encode_png(1, 1, vec![1, 5, 9, 255]).unwrap();
        doc.apply_raster(crate::raster::Placement::new(&other, "small", 0.0, 0.0).unwrap())
            .unwrap();
        doc.edit(&[operation("swatch", json!({"kind":"invert"}))])
            .unwrap();
        let mut saved = serde_json::to_value(doc).unwrap();
        saved["layers"][0]["raster"]["original"] = saved["layers"][1]["raster"]["asset"].clone();
        let error = serde_json::from_value::<Document>(saved).unwrap_err();
        assert!(error.to_string().contains("dimensions do not match"));
    }

    #[test]
    fn processing_budget_accumulates_and_reset_has_no_pixel_charge() {
        let mut doc = swatch();
        let mut budget = MAX_ADJUSTMENT_PIXELS - 2;
        doc.adjust_raster("swatch", Adjustment::Invert {}, &mut budget)
            .unwrap();
        assert_eq!(budget, MAX_ADJUSTMENT_PIXELS);
        let before = doc.inspect();
        assert!(
            doc.adjust_raster("swatch", Adjustment::Invert {}, &mut budget)
                .unwrap_err()
                .contains("batch limit")
        );
        assert_eq!(doc.inspect(), before);
        doc.adjust_raster("swatch", Adjustment::Reset {}, &mut budget)
            .unwrap();
        assert_eq!(budget, MAX_ADJUSTMENT_PIXELS);
        assert_eq!(current_pixels(&doc, 0), COLORS);
    }
}
