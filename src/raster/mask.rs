use std::fmt::Write;

use serde::{Deserialize, Serialize};

use super::{Document, Image, MAX_RASTER_EDIT_PIXELS, decode_rgba, digest, encode_image};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RasterMask {
    pub(crate) asset: String,
    pub(crate) enabled: bool,
    pub(crate) density: f64,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MaskOrigin {
    #[default]
    Reveal,
    Hide,
    Alpha,
}

impl RasterMask {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.density) {
            return Err("raster mask density must be from 0 to 1".into());
        }
        Ok(())
    }

    pub(crate) fn active(&self) -> bool {
        self.enabled && self.density > 0.0
    }

    pub(super) fn write_svg(
        &self,
        output: &mut String,
        id: &str,
        asset_id: &str,
        width: u32,
        height: u32,
    ) {
        writeln!(output,"  <mask id=\"{id}\" x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" mask-type=\"alpha\">").unwrap();
        if self.density < 1.0 {
            // An opaque-white image texel over this translucent-white base
            // results in alpha = 1 - density + density * texel alpha.
            writeln!(
                output,
                "    <rect width=\"{width}\" height=\"{height}\" fill=\"white\" opacity=\"{}\"/>",
                1.0 - self.density
            )
            .unwrap();
        }
        writeln!(output, "    <use href=\"#{asset_id}\"/>\n  </mask>").unwrap();
    }
}

impl Document {
    fn mask_index(&self, id: &str) -> Result<usize, String> {
        let index = self.unlocked_index(id)?;
        let raster = self.layers[index]
            .raster
            .as_ref()
            .ok_or_else(|| format!("layer {id:?} is not a raster"))?;
        raster.require_editable_pixels()?;
        Ok(index)
    }

    pub(crate) fn add_raster_mask(
        &mut self,
        id: &str,
        origin: MaskOrigin,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.mask_index(id)?;
        let raster = self.layers[index].raster.as_ref().expect("checked raster");
        if raster.mask.is_some() {
            return Err("raster layer already has a mask".into());
        }
        let (width, height) = (raster.width, raster.height);
        let pixels = raster.pixels();
        charge(
            work,
            pixels
                * if matches!(origin, MaskOrigin::Alpha) {
                    3
                } else {
                    1
                },
        )?;
        let mut mask = vec![255; pixels as usize * 4];
        if matches!(origin, MaskOrigin::Alpha) {
            let mut rgba = self.read_mask_pixels(&raster.asset)?;
            for (pixel, masked) in rgba.chunks_exact_mut(4).zip(mask.chunks_exact_mut(4)) {
                masked[3] = pixel[3];
                pixel[3] = 255;
            }
            self.replace_mask_baseline(index, encode_image(width, height, rgba)?);
        } else if matches!(origin, MaskOrigin::Hide) {
            for pixel in mask.chunks_exact_mut(4) {
                pixel[3] = 0;
            }
        }
        let image = encode_image(width, height, mask)?;
        let asset = digest(&image.png);
        self.assets.0.entry(asset.clone()).or_insert(image);
        self.layers[index]
            .raster
            .as_mut()
            .expect("checked raster")
            .mask = Some(RasterMask {
            asset,
            enabled: true,
            density: 1.0,
        });
        Ok(())
    }

    pub(crate) fn set_raster_mask(
        &mut self,
        id: &str,
        enabled: Option<bool>,
        density: Option<f64>,
    ) -> Result<(), String> {
        let index = self.mask_index(id)?;
        let mask = self.layers[index]
            .raster
            .as_mut()
            .expect("checked raster")
            .mask
            .as_mut()
            .ok_or("raster layer has no mask")?;
        if enabled.is_none() && density.is_none() {
            return Err("mask edit requires enabled or density".into());
        }
        if let Some(enabled) = enabled {
            mask.enabled = enabled;
        }
        if let Some(density) = density {
            mask.density = density;
        }
        mask.validate()
    }

    pub(crate) fn remove_raster_mask(&mut self, id: &str) -> Result<(), String> {
        let index = self.mask_index(id)?;
        self.drop_raster_mask(index)
    }

    pub(crate) fn apply_raster_mask(&mut self, id: &str, work: &mut u64) -> Result<(), String> {
        let index = self.mask_index(id)?;
        let raster = self.layers[index].raster.as_ref().expect("checked raster");
        let mask = raster.mask.as_ref().ok_or("raster layer has no mask")?;
        if mask.enabled {
            charge(work, 3 * raster.pixels())?;
            let mut rgba = self.read_mask_pixels(&raster.asset)?;
            let source = self.read_mask_pixels(&mask.asset)?;
            let density = mask.density;
            for (pixel, masked) in rgba.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
                let weight = density.mul_add(f64::from(masked[3]) / 255.0, 1.0 - density);
                pixel[3] = (f64::from(pixel[3]) * weight).round() as u8;
            }
            drop(source);
            self.replace_mask_baseline(index, encode_image(raster.width, raster.height, rgba)?);
        }
        self.drop_raster_mask(index)
    }

    fn read_mask_pixels(&self, asset: &str) -> Result<Vec<u8>, String> {
        let png = self
            .asset_png(asset)
            .ok_or_else(|| format!("missing raster or mask asset {asset:?}"))?;
        decode_rgba(png, true).map(|(_, _, rgba)| rgba)
    }

    pub(super) fn install_mask_image(&mut self, index: usize, image: Image) {
        let asset = digest(&image.png);
        self.assets.0.entry(asset.clone()).or_insert(image);
        let raster = self.layers[index].raster.as_mut().expect("checked raster");
        let mask = raster.mask.as_mut().expect("checked raster mask");
        let previous = std::mem::replace(&mut mask.asset, asset);
        self.prune_raster_asset(&previous);
    }

    fn drop_raster_mask(&mut self, index: usize) -> Result<(), String> {
        let mask = self.layers[index]
            .raster
            .as_mut()
            .expect("checked raster")
            .mask
            .take()
            .ok_or("raster layer has no mask")?;
        self.prune_raster_asset(&mask.asset);
        Ok(())
    }

    fn replace_mask_baseline(&mut self, index: usize, image: Image) {
        let asset = digest(&image.png);
        self.assets.0.entry(asset.clone()).or_insert(image);
        let raster = self.layers[index].raster.as_mut().expect("checked raster");
        let previous = std::mem::replace(&mut raster.asset, asset);
        let original = raster.original.take();
        self.prune_raster_asset(&previous);
        if let Some(original) = original {
            self.prune_raster_asset(&original);
        }
    }
}

fn charge(work: &mut u64, pixels: u64) -> Result<(), String> {
    let total = *work + pixels;
    if total > MAX_RASTER_EDIT_PIXELS {
        return Err("raster mask exceeds the raster pixel work limit".into());
    }
    *work = total;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::raster::{Placement, open_png};

    fn rgba(doc: &Document, layer: usize, mask: bool) -> Vec<u8> {
        let state = doc.inspect();
        let mut raster = &state["layers"][layer]["raster"];
        if mask {
            raster = &raster["mask"];
        }
        let asset = raster["asset"].as_str().unwrap();
        decode_rgba(doc.asset_png(asset).unwrap(), true).unwrap().2
    }

    fn rendered(doc: &Document) -> Vec<u8> {
        let bytes = doc.render_png(None, 1, None).unwrap();
        let mut reader = open_png(&bytes, false).unwrap();
        let mut output = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut output).unwrap();
        output
    }

    #[test]
    fn alpha_extract_preserves_hidden_rgb_and_density_can_be_baked() {
        let source = [
            112, 42, 80, 0, 180, 200, 110, 64, 250, 82, 140, 128, 26, 35, 58, 255,
        ];
        let image = encode_image(4, 1, source.to_vec()).unwrap();
        let mut doc = Document::from_png(&image.png, "art").unwrap();
        let unmasked = rendered(&doc);
        doc.edit(&[json!({"op":"add_mask","id":"@selection","from":"alpha"})])
            .unwrap();
        assert_eq!(rendered(&doc), unmasked);
        let underlying = rgba(&doc, 0, false);
        for (before, after) in source.chunks_exact(4).zip(underlying.chunks_exact(4)) {
            assert_eq!(&before[..3], &after[..3]);
            assert_eq!(after[3], 255);
        }
        assert_eq!(
            rgba(&doc, 0, true),
            [
                255, 255, 255, 0, 255, 255, 255, 64, 255, 255, 255, 128, 255, 255, 255, 255
            ]
        );

        doc.edit(&[json!({"op":"set_mask","id":"art","density":0.5})])
            .unwrap();
        let rendered_density = rendered(&doc);
        assert_eq!(
            rendered_density
                .chunks_exact(4)
                .map(|p| p[3])
                .collect::<Vec<_>>(),
            [128, 160, 192, 255]
        );
        let restored: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(rendered(&restored), rendered_density);
        doc.edit(&[json!({"op":"apply_mask","id":"art"})]).unwrap();
        assert_eq!(rendered(&doc), rendered_density);
        assert!(doc.inspect()["layers"][0]["raster"]["mask"].is_null());
        assert!(doc.inspect()["layers"][0]["raster"]["original"].is_null());
    }

    #[test]
    fn mask_paint_changes_only_white_alpha_with_luminance_and_erase() {
        let mut doc = Document::new_photo(12.0, 10.0, "#468fb1", "art").unwrap();
        let original = rgba(&doc, 0, false);
        doc.edit(&[
            json!({"op":"add_mask","id":"art"}),
            json!({"op":"paint","id":"art","target":"mask","points":[[5.5,4.5]],"size":8,"color":"#a02353"}),
        ]).unwrap();
        let center = (4 * 12 + 5) * 4;
        assert_eq!(&rgba(&doc, 0, true)[center..][..4], &[255, 255, 255, 78]);
        assert_eq!(rgba(&doc, 0, false), original);
        doc.edit(&[json!({"op":"paint","id":"art","target":"mask","points":[[5.5,4.5]],"size":8,"mode":"erase","opacity":0.5})]).unwrap();
        assert_eq!(rgba(&doc, 0, true)[center + 3], 167);
        doc.edit(&[
            json!({"op":"paint","id":"art","points":[[5.5,4.5]],"size":8,"color":"#101010"}),
        ])
        .unwrap();
        assert_eq!(&rgba(&doc, 0, false)[center..][..4], &[16, 16, 16, 255]);
        assert_eq!(rgba(&doc, 0, true)[center + 3], 167);
        doc.edit(&[json!({"op":"adjust","id":"art","adjustment":{"kind":"reset"}})])
            .unwrap();
        assert_eq!(rgba(&doc, 0, false), original);
        assert_eq!(rgba(&doc, 0, true)[center + 3], 167);
    }

    #[test]
    fn shared_image_instances_keep_distinct_transformed_masks() {
        let image = encode_image(2, 1, vec![30, 70, 100, 255, 90, 130, 200, 255]).unwrap();
        let mut doc = Document::new(10, 4).unwrap();
        doc.apply_raster(Placement::new(&image.png, "a", 1.0, 0.0).unwrap())
            .unwrap();
        doc.apply_raster(Placement::new(&image.png, "b", 3.0, 0.0).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"add_mask","id":"a","from":"hide"}),
            json!({"op":"set_mask","id":"a","density":0.25}),
            json!({"op":"add_mask","id":"b","from":"hide"}),
            json!({"op":"set_mask","id":"b","density":0.5}),
            json!({"op":"transform","id":"b","matrix":[0,1,-1,0,7,-2]}),
        ])
        .unwrap();
        // The first and second masks have independent SVG definitions. The
        // rotated raster's mask still follows its original horizontal samples.
        let bytes = rendered(&doc);
        let alpha = |x: usize, y: usize| bytes[(y * 10 + x) * 4 + 3];
        assert_eq!(alpha(1, 0), 191);
        assert_eq!(alpha(6, 1), 128);
        assert_eq!(alpha(6, 2), 128);
        let state = doc.inspect();
        assert_eq!(
            state["layers"][0]["raster"]["asset"],
            state["layers"][1]["raster"]["asset"]
        );
        let svg = doc.svg().unwrap();
        assert_eq!(svg.matches("<mask ").count(), 2);
        assert!(svg.contains("maskUnits=\"userSpaceOnUse\""));
    }

    #[test]
    fn mask_metadata_is_strict_and_disabled_bake_keeps_baseline() {
        let mut doc = Document::new_photo(2.0, 2.0, "#468fb1", "art").unwrap();
        doc.edit(&[
            json!({"op":"adjust","id":"art","adjustment":{"kind":"invert"}}),
            json!({"op":"add_mask","id":"art","from":"hide"}),
            json!({"op":"set_mask","id":"art","enabled":false}),
        ])
        .unwrap();
        assert!(doc.export_ora().unwrap_err().contains("mask"));
        let snapshot = doc.inspect();
        let stored = serde_json::to_value(&doc).unwrap();
        let mut wrong = stored.clone();
        wrong["layers"][0]["raster"]["mask"]["asset"] =
            snapshot["layers"][0]["raster"]["asset"].clone();
        assert!(
            serde_json::from_value::<Document>(wrong)
                .unwrap_err()
                .to_string()
                .contains("white RGB")
        );
        for invalid in [
            json!({"op":"set_mask","id":"art"}),
            json!({"op":"set_mask","id":"art","density":1.01}),
            json!({"op":"set_mask","id":"art","enabled":null}),
            json!({"op":"add_mask","id":"art"}),
            json!({"op":"paint","id":"art","target":"other","points":[[1,1]]}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set_mask","id":"art","enabled":true}), invalid])
                    .is_err()
            );
            assert_eq!(doc.inspect(), snapshot);
        }
        doc.edit(&[json!({"op":"apply_mask","id":"@selection"})])
            .unwrap();
        assert_eq!(
            doc.inspect()["layers"][0]["raster"]["original"],
            snapshot["layers"][0]["raster"]["original"]
        );
        assert!(doc.inspect()["layers"][0]["raster"]["mask"].is_null());
    }

    #[test]
    fn structural_mask_edits_clear_adjustment_baseline_and_locked_layers_refuse_edits() {
        let mut doc = Document::new_photo(2.0, 2.0, "#468fb1", "art").unwrap();
        for from in ["alpha", "hide"] {
            doc.edit(&[json!({"op":"adjust","id":"art","adjustment":{"kind":"invert"}})])
                .unwrap();
            assert_ne!(
                doc.inspect()["layers"][0]["raster"]["original"],
                Value::Null
            );
            doc.edit(&[json!({"op":"add_mask","id":"art","from":from})])
                .unwrap();
            if from == "alpha" {
                assert!(doc.inspect()["layers"][0]["raster"]["original"].is_null());
            }
            doc.edit(&[json!({"op":"apply_mask","id":"art"})]).unwrap();
            assert!(doc.inspect()["layers"][0]["raster"]["original"].is_null());
        }
        doc.edit(&[
            json!({"op":"add_mask","id":"art"}),
            json!({"op":"set","id":"art","locked":true}),
        ])
        .unwrap();
        let before = doc.inspect();
        for change in [
            json!({"op":"set_mask","id":"art","enabled":false}),
            json!({"op":"apply_mask","id":"art"}),
            json!({"op":"remove_mask","id":"art"}),
            json!({"op":"paint","id":"art","target":"mask","points":[[1,1]]}),
        ] {
            assert!(doc.edit(&[change]).is_err());
            assert_eq!(doc.inspect(), before);
        }
    }
}
