//! Coverage-only morphology for an existing native raster mask.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use super::{Document, Image, charge, digest, encode_image};

pub const MASK_REFINE_MAX_RADIUS: u16 = 256;
pub const MASK_REFINE_MAX_ROUND_RADIUS: u16 = 8;
pub const MASK_REFINE_MAX_PIXELS: u64 = 4_000_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskRefinementFootprint {
    #[default]
    Square,
    Round,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MaskRefinement {
    Expand {
        radius: u16,
        #[serde(default)]
        footprint: MaskRefinementFootprint,
    },
    Contract {
        radius: u16,
        #[serde(default)]
        footprint: MaskRefinementFootprint,
    },
    Border {
        radius: u16,
        #[serde(default)]
        footprint: MaskRefinementFootprint,
    },
    Invert {},
}

#[derive(Serialize)]
pub struct MaskRefinementReport {
    id: String,
    operation: MaskRefinement,
    size: [u32; 2],
    before_asset: String,
    after_asset: String,
    enabled: bool,
    density: f64,
    feather: f64,
    changed_pixels: usize,
}

impl MaskRefinementReport {
    pub fn changed(&self) -> bool {
        self.changed_pixels != 0
    }
}

pub struct MaskRefinementPreview {
    pub report: MaskRefinementReport,
    pub proof: Option<[Vec<u8>; 2]>,
}

struct Prepared {
    index: usize,
    report: MaskRefinementReport,
    image: Image,
    proof: Option<[Vec<u8>; 2]>,
}

/// Applies a moving maximum or minimum over one axis with transparent padding.
fn filter(
    input: &[u8],
    output: &mut [u8],
    [width, height]: [usize; 2],
    radius: usize,
    grow: bool,
    columns: bool,
) {
    let (lines, len, advance, stride) = if columns {
        (width, height, 1, width)
    } else {
        (height, width, width, 1)
    };
    let mut queue: VecDeque<(usize, u8)> = VecDeque::with_capacity((2 * radius + 1).min(len));
    for line in 0..lines {
        let offset = line * advance;
        let mut read = 0;
        for position in 0..len {
            let left = position.saturating_sub(radius);
            while queue.front().is_some_and(|&(index, _)| index < left) {
                queue.pop_front();
            }
            let right = (position + radius).min(len - 1);
            while read <= right {
                let value = input[offset + read * stride];
                while queue
                    .back()
                    .is_some_and(|&(_, last)| if grow { last <= value } else { last >= value })
                {
                    queue.pop_back();
                }
                queue.push_back((read, value));
                read += 1;
            }
            output[offset + position * stride] =
                if !grow && (position < radius || position + radius >= len) {
                    0
                } else {
                    queue.front().expect("window has a sample").1
                };
        }
        queue.clear();
    }
}

fn square(
    input: &[u8],
    intermediate: &mut [u8],
    size: [usize; 2],
    radius: usize,
    grow: bool,
) -> Vec<u8> {
    let mut output = vec![0; input.len()];
    filter(input, intermediate, size, radius, grow, false);
    filter(intermediate, &mut output, size, radius, grow, true);
    output
}

fn coverage(input: &[u8], size: [usize; 2], edit: MaskRefinement, radius: usize) -> Vec<u8> {
    if matches!(edit, MaskRefinement::Invert {}) {
        return input.iter().map(|sample| 255 - sample).collect();
    }
    let mut intermediate = vec![0; input.len()];
    match edit {
        MaskRefinement::Expand { .. } => square(input, &mut intermediate, size, radius, true),
        MaskRefinement::Contract { .. } => square(input, &mut intermediate, size, radius, false),
        MaskRefinement::Border { .. } => {
            let mut grown = square(input, &mut intermediate, size, radius, true);
            for (outside, inside) in
                grown
                    .iter_mut()
                    .zip(square(input, &mut intermediate, size, radius, false))
            {
                *outside -= inside;
            }
            grown
        }
        MaskRefinement::Invert {} => unreachable!(),
    }
}

fn round_kernel(radius: usize) -> Vec<(isize, isize, u16)> {
    let r = radius as isize;
    (-r..=r)
        .flat_map(|y| {
            (-r..=r).filter_map(move |x| {
                let weight = ((radius as f64 + 1.0 - (x as f64).hypot(y as f64)).clamp(0.0, 1.0)
                    * 255.0)
                    .round() as u16;
                (weight != 0).then_some((x, y, weight))
            })
        })
        .collect()
}

fn round_coverage(
    input: &[u8],
    [width, height]: [usize; 2],
    edit: MaskRefinement,
    kernel: &[(isize, isize, u16)],
) -> Vec<u8> {
    let grow = !matches!(edit, MaskRefinement::Contract { .. });
    let shrink = !matches!(edit, MaskRefinement::Expand { .. });
    let mut output = Vec::with_capacity(input.len());
    for y in 0..height {
        for x in 0..width {
            let (mut maximum, mut minimum) = (0, 255);
            for &(dx, dy, weight) in kernel {
                let sample = match (x.checked_add_signed(dx), y.checked_add_signed(dy)) {
                    (Some(xx), Some(yy)) if xx < width && yy < height => {
                        u16::from(input[yy * width + xx])
                    }
                    _ => 0,
                };
                if grow {
                    maximum = maximum.max(((sample * weight + 127) / 255) as u8);
                }
                if shrink {
                    minimum = minimum.min(255 - (((255 - sample) * weight + 127) / 255) as u8);
                }
            }
            output.push(match edit {
                MaskRefinement::Expand { .. } => maximum,
                MaskRefinement::Contract { .. } => minimum,
                MaskRefinement::Border { .. } => maximum - minimum,
                MaskRefinement::Invert {} => unreachable!(),
            });
        }
    }
    output
}

impl Document {
    fn prepare_mask_refinement(
        &self,
        id: &str,
        operation: MaskRefinement,
        proof: bool,
        work: &mut u64,
    ) -> Result<Prepared, String> {
        if self.components.clipboard_member(id) {
            return Err("Mask refinement requires independent artwork. Detach the component instance or use a raster outside its component definition.".into());
        }
        let index = self.mask_index(id)?;
        let raster = self.layers[index].raster.as_ref().expect("checked raster");
        let mask = raster.mask.as_ref().ok_or("raster layer has no mask")?;
        let (radius, footprint) = match operation {
            MaskRefinement::Invert {} => (0, MaskRefinementFootprint::Square),
            MaskRefinement::Expand { radius, footprint }
            | MaskRefinement::Contract { radius, footprint }
            | MaskRefinement::Border { radius, footprint } => {
                let max = match footprint {
                    MaskRefinementFootprint::Square => MASK_REFINE_MAX_RADIUS,
                    MaskRefinementFootprint::Round => MASK_REFINE_MAX_ROUND_RADIUS,
                };
                if !(1..=max).contains(&radius) {
                    return Err(format!(
                        "Mask refinement radius must be 1 to {max} native pixels for this footprint"
                    ));
                }
                (radius as usize, footprint)
            }
        };
        let pixels = raster.pixels();
        if pixels > MASK_REFINE_MAX_PIXELS {
            return Err(format!(
                "Mask refinement supports up to {MASK_REFINE_MAX_PIXELS} native pixels"
            ));
        }
        let kernel =
            matches!(footprint, MaskRefinementFootprint::Round).then(|| round_kernel(radius));
        let passes = match (&kernel, operation) {
            (Some(kernel), MaskRefinement::Border { .. }) => 3 + 2 * kernel.len() as u64,
            (Some(kernel), _) => 3 + kernel.len() as u64,
            (None, MaskRefinement::Invert {}) => 3,
            (None, MaskRefinement::Border { .. }) => 7,
            (None, _) => 5,
        };
        charge(work, pixels * passes)?;
        let [width, height] = [raster.width, raster.height];
        let original = self.read_mask_pixels(&mask.asset)?;
        let input: Vec<_> = original.chunks_exact(4).map(|sample| sample[3]).collect();
        drop(original);
        let size = [width as usize, height as usize];
        let result = match kernel {
            Some(kernel) => round_coverage(&input, size, operation, &kernel),
            None => coverage(&input, size, operation, radius),
        };
        let changed_pixels = input.iter().zip(&result).filter(|(a, b)| a != b).count();
        let image = encode_image(
            width,
            height,
            result
                .iter()
                .flat_map(|&coverage| [255, 255, 255, coverage])
                .collect(),
        )?;
        let proof = if proof {
            let gray = |alpha: &[u8]| {
                crate::png_render::encode_png(
                    width,
                    height,
                    alpha
                        .iter()
                        .flat_map(|&coverage| [coverage, coverage, coverage, 255])
                        .collect(),
                )
            };
            Some([gray(&input)?, gray(&result)?])
        } else {
            None
        };
        Ok(Prepared {
            index,
            report: MaskRefinementReport {
                id: id.into(),
                operation,
                size: [width, height],
                before_asset: mask.asset.clone(),
                after_asset: if changed_pixels == 0 {
                    mask.asset.clone()
                } else {
                    digest(&image.png)
                },
                enabled: mask.enabled,
                density: mask.density,
                feather: mask.feather,
                changed_pixels,
            },
            image,
            proof,
        })
    }

    /// Reviews the stored coverage before feathering, density, or layer compositing.
    pub fn preview_mask_refinement(
        &self,
        id: &str,
        operation: MaskRefinement,
        proof: bool,
    ) -> Result<MaskRefinementPreview, String> {
        let Prepared {
            index,
            report,
            image,
            proof,
        } = self.prepare_mask_refinement(id, operation, proof, &mut 0)?;
        if report.changed() {
            let mut candidate = self.clone();
            candidate.install_mask_image(index, image);
            candidate.validate()?;
        }
        Ok(MaskRefinementPreview { report, proof })
    }

    pub(crate) fn refine_mask(
        &mut self,
        id: &str,
        operation: MaskRefinement,
        work: &mut u64,
    ) -> Result<(), String> {
        let prepared = self.prepare_mask_refinement(id, operation, false, work)?;
        if !prepared.report.changed() {
            return Err("The stored mask coverage already matches this refinement".into());
        }
        self.install_mask_image(prepared.index, prepared.image);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn square_passes_match_direct_fractional_neighborhoods() {
        let size = [7, 5];
        let input: Vec<_> = (0..35).map(|i| ((i * 73 + 19) % 256) as u8).collect();
        for radius in [1, 2, 5, 12] {
            for grow in [true, false] {
                let actual = square(&input, &mut vec![0; input.len()], size, radius, grow);
                let mut expected = Vec::new();
                for y in 0..size[1] {
                    for x in 0..size[0] {
                        let mut next = if grow { 0 } else { 255 };
                        for yy in y as isize - radius as isize..=y as isize + radius as isize {
                            for xx in x as isize - radius as isize..=x as isize + radius as isize {
                                let value = if xx >= 0
                                    && yy >= 0
                                    && (xx as usize) < size[0]
                                    && (yy as usize) < size[1]
                                {
                                    input[yy as usize * size[0] + xx as usize]
                                } else {
                                    0
                                };
                                next = if grow {
                                    next.max(value)
                                } else {
                                    next.min(value)
                                };
                            }
                        }
                        expected.push(next);
                    }
                }
                assert_eq!(actual, expected);
            }
        }
        let square = MaskRefinementFootprint::Square;
        assert_eq!(
            coverage(
                &[0, 64, 128, 255, 0],
                [5, 1],
                MaskRefinement::Border {
                    radius: 1,
                    footprint: square
                },
                1
            ),
            [64, 128, 255, 255, 255]
        );
        assert_eq!(
            coverage(&[0, 64, 128, 255], [4, 1], MaskRefinement::Invert {}, 0),
            [255, 191, 127, 0]
        );
    }

    #[test]
    fn round_corners_are_soft_and_contract_uses_transparent_outside() {
        let size = [11, 11];
        let mut source = vec![0; 121];
        source[5 * size[0] + 5] = 255;
        let round = MaskRefinementFootprint::Round;
        let checked = [
            (1, 1, 1, 149),
            (2, 2, 2, 44),
            (2, 2, 1, 195),
            (3, 3, 1, 214),
            (5, 5, 2, 157),
        ];
        for (radius, x, y, expected) in checked {
            let result = round_coverage(
                &source,
                size,
                MaskRefinement::Expand {
                    radius,
                    footprint: round,
                },
                &round_kernel(radius as usize),
            );
            assert_eq!(result[(5 + y) * size[0] + 5 + x], expected);
        }
        source[5 * size[0] + 5] = 128;
        let result = round_coverage(
            &source,
            size,
            MaskRefinement::Expand {
                radius: 1,
                footprint: round,
            },
            &round_kernel(1),
        );
        assert_eq!(result[6 * size[0] + 6], 75);
        let result = round_coverage(
            &[255; 9],
            [3, 3],
            MaskRefinement::Contract {
                radius: 1,
                footprint: round,
            },
            &round_kernel(1),
        );
        assert_eq!(result, [0, 0, 0, 0, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn refining_a_mask_keeps_its_previous_asset_when_the_catalog_also_uses_it() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let image = encode_image(2, 1, vec![31, 62, 93, 0, 31, 62, 93, 255]).unwrap();
        let mut doc = Document::from_png(&image.png, "art").unwrap();
        doc.edit(&[json!({"op":"add_mask","id":"art","from":"alpha"})])
            .unwrap();
        let original = doc.inspect()["layers"][0]["raster"]["mask"]["asset"]
            .as_str()
            .unwrap()
            .to_owned();
        let data = STANDARD.encode(doc.asset_png(&original).unwrap());
        doc.edit(&[
            json!({"op":"add_photo","id":"library","name":"Mask reference","image_data":data}),
        ])
        .unwrap();
        assert_eq!(
            doc.inspect()["photo_library"]["photos"][0]["asset"],
            original
        );
        let report = doc
            .preview_mask_refinement("art", MaskRefinement::Invert {}, false)
            .unwrap()
            .report;
        assert!(report.changed());
        doc.edit(&[json!({"op":"refine_mask","id":"art","operation":{"kind":"invert"}})])
            .unwrap();
        let state = doc.inspect();
        assert_eq!(
            state["layers"][0]["raster"]["mask"]["asset"],
            report.after_asset
        );
        assert_eq!(state["photo_library"]["photos"][0]["asset"], original);
        assert_eq!(STANDARD.encode(doc.asset_png(&original).unwrap()), data);
    }

    #[test]
    fn masks_on_component_sources_and_replicas_require_independent_artwork() {
        let image = encode_image(2, 1, vec![31, 62, 93, 0, 31, 62, 93, 255]).unwrap();
        let mut doc = Document::from_png(&image.png, "art").unwrap();
        doc.edit(&[
            json!({"op":"add_mask","id":"art","from":"alpha"}),
            json!({"op":"component","edit":{"action":"create","id":"badge","name":"Badge","root":"art","variant":"default"}}),
            json!({"op":"component","edit":{"action":"place","id":"instance","component":"badge","x":4,"y":0}}),
        ]).unwrap();
        let components = doc.canvas_components().unwrap();
        let replica = components["instances"][0]["roles"][0]["node"]
            .as_str()
            .unwrap()
            .to_owned();
        let before = doc.inspect();
        for id in ["art", &replica] {
            let err = doc
                .preview_mask_refinement(id, MaskRefinement::Invert {}, true)
                .err()
                .unwrap();
            assert!(err.contains("independent artwork"));
            assert!(
                doc.edit(&[json!({"op":"refine_mask","id":id,"operation":{"kind":"invert"}})])
                    .unwrap_err()
                    .contains("independent artwork")
            );
        }
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn exact_stored_coverage_proof_preserves_source_and_mask_settings() {
        let image = encode_image(
            3,
            1,
            vec![35, 70, 100, 0, 35, 70, 100, 64, 35, 70, 100, 255],
        )
        .unwrap();
        let mut doc = Document::from_png(&image.png, "art").unwrap();
        doc.edit(&[
            json!({"op":"add_mask","id":"art","from":"alpha"}),
            json!({"op":"set_mask","id":"art","density":0.5,"feather":2.0,"enabled":false}),
        ])
        .unwrap();
        let before = doc.inspect()["layers"][0]["raster"].clone();
        let preview = doc
            .preview_mask_refinement("art", MaskRefinement::Invert {}, true)
            .unwrap();
        let [unmodified, refined] = preview.proof.unwrap();
        assert_eq!(
            crate::raster::decode_rgba(&unmodified, false).unwrap().2,
            [0, 0, 0, 255, 64, 64, 64, 255, 255, 255, 255, 255]
        );
        assert_eq!(
            crate::raster::decode_rgba(&refined, false).unwrap().2,
            [255, 255, 255, 255, 191, 191, 191, 255, 0, 0, 0, 255]
        );
        assert_eq!(doc.inspect()["layers"][0]["raster"], before);
        doc.edit(&[json!({"op":"refine_mask","id":"art","operation":{"kind":"invert"}})])
            .unwrap();
        let after = doc.inspect()["layers"][0]["raster"].clone();
        assert_eq!(after["asset"], before["asset"]);
        assert_eq!(after["mask"]["asset"], preview.report.after_asset);
        for field in ["density", "feather", "enabled"] {
            assert_eq!(after["mask"][field], before["mask"][field]);
        }
        doc.edit(&[json!({"op":"set","id":"art","locked":true})])
            .unwrap();
        assert!(
            doc.preview_mask_refinement("art", MaskRefinement::Invert {}, false)
                .err()
                .unwrap()
                .contains("locked")
        );
    }
}
