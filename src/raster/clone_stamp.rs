mod heal;

use serde::Deserialize;

use super::{
    Document, Raster,
    brush::{BrushPoint, DabSettings, HealMask, source_over},
    decode_rgba, encode_image,
};
use crate::present;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CloneStroke {
    pub(crate) id: String,
    points: Vec<BrushPoint>,
    #[serde(default, deserialize_with = "present")]
    source: Option<[f64; 2]>,
    #[serde(default, deserialize_with = "present")]
    offset: Option<[f64; 2]>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) source_layer: Option<String>,
    #[serde(default)]
    stroke_smoothing: f64,
    #[serde(flatten)]
    settings: DabSettings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SampleMode {
    Clone,
    Heal,
}

enum Mask {
    Clone(Vec<f32>),
    Heal(HealMask),
}

impl SampleMode {
    fn name(self) -> &'static str {
        match self {
            Self::Clone => "clone",
            Self::Heal => "heal",
        }
    }
}

impl CloneStroke {
    fn sample_offset(&self, mode: SampleMode) -> Result<[i64; 2], String> {
        let name = mode.name();
        let delta = match (self.source, self.offset) {
            (Some([x, y]), None) => {
                let [left, top, _] = self
                    .points
                    .first()
                    .ok_or_else(|| format!("{name} requires at least one brush point"))?
                    .coordinates();
                [x - left, y - top]
            }
            (None, Some(delta)) => delta,
            _ => return Err(format!("{name} requires exactly one of source or offset")),
        };
        let rounded = delta.map(f64::round);
        const I64_EXCLUSIVE_MAX: f64 = 9_223_372_036_854_775_808.0;
        if !rounded
            .into_iter()
            .all(|value| (-I64_EXCLUSIVE_MAX..I64_EXCLUSIVE_MAX).contains(&value))
        {
            return Err(format!(
                "{name} sample offset exceeds the supported coordinate range"
            ));
        }
        Ok(rounded.map(|value| value as i64))
    }
}

struct Overlap {
    destination: [usize; 2],
    source: [usize; 2],
    size: [usize; 2],
}

impl Overlap {
    fn new(destination: &Raster, source: &Raster, [dx, dy]: [i64; 2]) -> Option<Self> {
        fn intersect(target: u32, source: u32, offset: i64) -> Option<(usize, usize, usize)> {
            let (target, source) = (i64::from(target), i64::from(source));
            if offset >= source || offset <= -target {
                return None;
            }
            // Offset now lies within the dimensions of the two images.
            let dst = 0.max(-offset);
            let src = dst + offset;
            let count = (target - dst).min(source - src);
            Some((dst as usize, src as usize, count as usize))
        }
        let (dx, sx, width) = intersect(destination.width, source.width, dx)?;
        let (dy, sy, height) = intersect(destination.height, source.height, dy)?;
        Some(Self {
            destination: [dx, dy],
            source: [sx, sy],
            size: [width, height],
        })
    }

    fn composite(
        &self,
        destination: &mut [u8],
        source: &[u8],
        strides: [usize; 2],
        mask: &[f32],
        opacity: f64,
    ) -> bool {
        let mut changed = false;
        let [dst_width, src_width] = strides;
        for y in 0..self.size[1] {
            let dst = (self.destination[1] + y) * dst_width + self.destination[0];
            let src = (self.source[1] + y) * src_width + self.source[0];
            for x in 0..self.size[0] {
                let coverage = f64::from(mask[dst + x]);
                let source = &source[(src + x) * 4..][..4];
                if coverage == 0.0 || source[3] == 0 {
                    continue;
                }
                let pixel = &mut destination[(dst + x) * 4..][..4];
                let before = [pixel[0], pixel[1], pixel[2], pixel[3]];
                source_over(
                    pixel,
                    source,
                    opacity * coverage * (f64::from(source[3]) / 255.0),
                );
                changed |= pixel != before;
            }
        }
        changed
    }
}

impl Document {
    pub(crate) fn sample_raster(
        &mut self,
        stroke: CloneStroke,
        mode: SampleMode,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        let index = self.unlocked_index(&stroke.id)?;
        let destination = self.layers[index]
            .raster
            .as_ref()
            .ok_or_else(|| format!("layer {:?} is not a raster", stroke.id))?;
        destination.require_editable_pixels()?;
        let source = if let Some(id) = &stroke.source_layer {
            self.layers[self.layer_index(id)?]
                .raster
                .as_ref()
                .ok_or_else(|| format!("{} source layer {id:?} is not a raster", mode.name()))?
        } else {
            destination
        };
        stroke.settings.validate()?;
        let offset = stroke.sample_offset(mode)?;
        let dabs = stroke
            .settings
            .dabs(&stroke.points, stroke.stroke_smoothing)?;
        if mode == SampleMode::Heal && offset == [0; 2] && destination.asset == source.asset {
            return Ok(());
        }
        let Some(overlap) = Overlap::new(destination, source, offset) else {
            return Ok(());
        };
        let (width, height) = (destination.width as usize, destination.height as usize);
        let mask = match mode {
            SampleMode::Clone => {
                let Some(mask) =
                    stroke
                        .settings
                        .mask(dabs, width, height, source.pixels(), processed_pixels)?
                else {
                    return Ok(());
                };
                Mask::Clone(mask)
            }
            SampleMode::Heal => {
                let Some(mask) = stroke.settings.sampled_mask(
                    dabs,
                    [width, height],
                    [source.width as usize, source.height as usize],
                    offset,
                    processed_pixels,
                    "healing",
                )?
                else {
                    return Ok(());
                };
                Mask::Heal(mask)
            }
        };
        let get_pixels = |raster: &Raster| {
            let image = self
                .assets
                .0
                .get(&raster.asset)
                .ok_or_else(|| format!("missing raster asset {:?}", raster.asset))?;
            decode_rgba(&image.png, true).map(|(_, _, rgba)| rgba)
        };
        let mut rgba = get_pixels(destination)?;
        let samples = if destination.asset == source.asset {
            // The destination may overlap the sampled rectangle in source space.
            rgba.clone()
        } else {
            get_pixels(source)?
        };
        let strides = [width, source.width as usize];
        let changed = match mask {
            Mask::Clone(mask) => {
                overlap.composite(&mut rgba, &samples, strides, &mask, stroke.settings.opacity)
            }
            Mask::Heal(mask) => heal::composite(
                &mut rgba,
                &samples,
                strides,
                offset,
                mask,
                stroke.settings.opacity,
                processed_pixels,
            )?,
        };
        drop(samples);
        if changed {
            let image = encode_image(destination.width, destination.height, rgba)?;
            let previous = self.install_raster_image(index, image);
            self.prune_raster_asset(&previous);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::raster::Placement;

    fn strips() -> (Document, Vec<u8>) {
        let row: Vec<_> = (0..12)
            .flat_map(|x| [x * 20, 255 - x * 16, x * 8, 255])
            .collect();
        let data = row.repeat(3);
        let png = encode_image(12, 3, data.clone()).unwrap().png;
        (Document::from_png(&png, "tile").unwrap(), data)
    }

    fn result(doc: &Document, index: usize) -> Vec<u8> {
        let status = doc.inspect();
        let digest = status["layers"][index]["raster"]["asset"].as_str().unwrap();
        decode_rgba(doc.asset_png(digest).unwrap(), true).unwrap().2
    }

    #[test]
    fn sample_anchor_reads_the_pre_stroke_pixels_through_overlapping_dabs() {
        let (mut doc, before) = strips();
        let original = doc.inspect()["layers"][0]["raster"]["asset"].clone();
        doc.edit(&[json!({
            "op":"clone","id":"@selection","source":[0.5,1.5],
            "points":[[2.5,1.5],[8.5,1.5]],"size":4,"spacing":0.5
        })])
        .unwrap();
        let pixels = result(&doc, 0);
        for x in [2, 4, 6] {
            assert_eq!(
                &pixels[(12 + x) * 4..][..4],
                &before[(12 + x - 2) * 4..][..4]
            );
        }
        assert_eq!(doc.inspect()["layers"][0]["raster"]["original"], original);
        assert_eq!(doc.inspect()["selection"], "tile");
        doc.edit(&[json!({"op":"adjust","id":"tile","adjustment":{"kind":"reset"}})])
            .unwrap();
        assert_eq!(result(&doc, 0), before);
    }

    #[test]
    fn rounds_the_signed_offset_once_instead_of_rounding_absolute_samples() {
        for (offset, sampled) in [(-0.5, 3), (-0.49, 4), (0.49, 4), (0.5, 5)] {
            let (mut doc, before) = strips();
            doc.edit(&[json!({
                "op":"clone","id":"tile","offset":[offset,0],
                "points":[[4.5,1.5]],"size":4
            })])
            .unwrap();
            assert_eq!(
                &result(&doc, 0)[(12 + 4) * 4..][..4],
                &before[(12 + sampled) * 4..][..4]
            );
        }
    }

    #[test]
    fn locked_transformed_sources_are_sampled_locally_and_keep_straight_alpha() {
        let mut doc = Document::new_photo(8.0, 8.0, "transparent", "target").unwrap();
        let source_data = [201, 100, 60, 128, 255, 19, 201, 0].repeat(8);
        let png = encode_image(2, 8, source_data.clone()).unwrap().png;
        doc.apply_raster(Placement::new(&png, "source", 30.0, -40.0).unwrap())
            .unwrap();
        doc.edit(&[
            json!({"op":"transform","id":"source","matrix":[0,1,-2,0,75,80]}),
            json!({"op":"set","id":"source","locked":true,"visible":false}),
            json!({"op":"clone","id":"target","source_layer":"@selection","offset":[-2,0],
                "points":[[2.5,4.5]],"size":4,"opacity":0.5}),
        ])
        .unwrap();
        let rgba = result(&doc, 0);
        assert_eq!(&rgba[(4 * 8 + 2) * 4..][..4], &[201, 100, 60, 64]);
        assert_eq!(&rgba[(4 * 8 + 3) * 4..][..4], &[0; 4]);
        assert_eq!(&rgba[(4 * 8 + 1) * 4..][..4], &[0; 4]);
        assert_eq!(result(&doc, 1), source_data);
        assert_eq!(doc.inspect()["selection"], "source");
    }

    #[test]
    fn invalid_clone_requests_roll_back_and_ineffective_strokes_do_not_install_assets() {
        let (mut doc, _) = strips();
        let initial = doc.inspect();
        let valid = json!({"op":"clone","id":"tile","points":[[4.5,1.5]],"offset":[-2,0],"size":4});
        let invalid: [Value; 9] = [
            json!({"op":"clone","id":"tile","points":[[4,1]]}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0],"source":[4,1]}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0,0]}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0],"source_layer":null}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0],"source_layer":"missing"}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0],"mode":"erase"}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0],"color":"#ffffff"}),
            json!({"op":"clone","id":"tile","points":[[-1e300,1]],"source":[1e300,1]}),
            json!({"op":"clone","id":"tile","points":[[4,1],[1e70,2]],"offset":[0,0]}),
        ];
        for invalid in invalid {
            assert!(
                doc.edit(&[valid.clone(), invalid.clone()]).is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), initial);
        }
        doc.edit(&[
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[0,0]}),
            json!({"op":"clone","id":"tile","points":[[4,1]],"offset":[1e9,0]}),
            json!({"op":"clone","id":"tile","points":[[4,1,0]],"offset":[3,0],"pressure":"both"}),
        ])
        .unwrap();
        assert_eq!(doc.inspect(), initial);
        doc.edit(&[json!({"op":"set","id":"tile","locked":true})])
            .unwrap();
        let locked = doc.inspect();
        assert!(doc.edit(&[valid]).is_err());
        assert_eq!(doc.inspect(), locked);
    }
}
